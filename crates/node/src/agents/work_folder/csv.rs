//! Streaming disk-backed CSV/TSV reader and grep-style searcher.
//! Never loads the full file into memory: builds a sparse byte-offset index
//! (1 checkpoint per `STRIDE` rows) in 64 KB streaming chunks, then seeks
//! directly on disk to serve row windows or streaming search hits.

use super::WorkRoot;
use crate::fs::fsat::Dir;
use anyhow::{Context, Result, bail};
use beep_proto::node::agent::{CsvHit, CsvOp, CsvReply, RelPath};
use std::{
    collections::VecDeque,
    ffi::OsStr,
    fs::File,
    io::{BufRead, BufReader, Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    sync::{Arc, LazyLock, Mutex},
    time::UNIX_EPOCH,
};

/// One byte-offset checkpoint per this many rows (~8 KB per 1M rows).
const STRIDE: u64 = 1024;
/// Streaming read buffer size (64 KB).
const BUF_CAP: usize = 64 * 1024;
/// Hard cap on rows returned by a single RPC.
const MAX_ROWS_PER_CALL: u32 = 500;
/// Hard cap on search hits returned by a single RPC.
const MAX_HITS_PER_CALL: u32 = 500;
/// Maximum bytes kept per cell so a malformed huge field cannot exhaust RAM.
const MAX_FIELD_BYTES: usize = 16 * 1024;
/// Maximum raw bytes buffered per record during streaming search.
const MAX_RECORD_BYTES: usize = 256 * 1024;
/// Maximum characters returned in a `CsvHit::value` preview.
const MAX_HIT_PREVIEW_CHARS: usize = 200;
/// Maximum file size eligible for inline editing (matches `MAX_WRITE_BYTES`).
const MAX_EDIT_BYTES: u64 = 3 * 1024 * 1024;
/// Number of recently opened CSV indices kept in memory.
const MAX_CACHE_ENTRIES: usize = 8;

#[derive(Clone, PartialEq, Eq)]
struct CacheKey {
    path: PathBuf,
    size: u64,
    mtime_nanos: u128,
    delimiter: u8,
}

struct CsvIndex {
    key: CacheKey,
    total_rows: u64,
    cols: u32,
    checkpoints: Vec<u64>,
}

static INDEX_CACHE: LazyLock<Mutex<VecDeque<Arc<CsvIndex>>>> =
    LazyLock::new(|| Mutex::new(VecDeque::with_capacity(MAX_CACHE_ENTRIES)));

/// Executes a `CsvOp` against `path` inside `root` without loading the whole file.
pub(in crate::agents) fn run(root: &WorkRoot, path: &RelPath, op: &CsvOp) -> Result<CsvReply> {
    let rel = checked(path)?;
    let (mut file, full_path) = open_regular(root, &rel)?;
    let meta = file.metadata().context("Could not inspect file")?;
    if !meta.is_file() {
        bail!("Only regular files can be opened here");
    }

    let size = meta.len();
    let mtime_nanos = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_nanos());

    let explicit_delim = match op {
        CsvOp::Meta { delimiter, .. }
        | CsvOp::Rows { delimiter, .. }
        | CsvOp::Search { delimiter, .. } => *delimiter,
    };
    let delimiter = match explicit_delim {
        Some(d) => d,
        None => detect_delimiter(&mut file, &rel)?,
    };

    let key = CacheKey {
        path: full_path,
        size,
        mtime_nanos,
        delimiter,
    };
    let index = get_or_build_index(&mut file, key)?;

    match op {
        CsvOp::Meta { preview_rows, .. } => {
            let want = (*preview_rows).min(MAX_ROWS_PER_CALL);
            let rows = if want > 0 && index.total_rows > 0 {
                read_window(&mut file, &index, 0, want)?
            } else {
                Vec::new()
            };
            Ok(CsvReply::Meta {
                size,
                total_rows: index.total_rows,
                cols: index.cols,
                delimiter,
                editable: size <= MAX_EDIT_BYTES,
                rows,
            })
        }
        CsvOp::Rows { start, count, .. } => {
            let want = (*count).min(MAX_ROWS_PER_CALL);
            let rows = if want > 0 && *start < index.total_rows {
                read_window(&mut file, &index, *start, want)?
            } else {
                Vec::new()
            };
            Ok(CsvReply::Rows {
                start: *start,
                total_rows: index.total_rows,
                rows,
            })
        }
        CsvOp::Search {
            query,
            start_row,
            limit,
            case_sensitive,
            ..
        } => {
            let cap = (*limit).clamp(1, MAX_HITS_PER_CALL);
            search_file(&mut file, &index, query, *start_row, cap, *case_sensitive)
        }
    }
}

fn checked(path: &RelPath) -> Result<PathBuf> {
    if path.is_root() || path.parts().any(|p| p.eq_ignore_ascii_case(".git")) {
        bail!("The working folder and Git metadata cannot be opened here");
    }
    Ok(path.into())
}

fn open_regular(root: &WorkRoot, rel: &Path) -> Result<(File, PathBuf)> {
    let mut dir = Dir::open(&root.root)?;
    let parent = rel.parent().unwrap_or_else(|| Path::new(""));
    for part in parent.components() {
        dir = dir.open_dir(part.as_os_str())?;
    }
    let name: &OsStr = rel.file_name().context("A file name is required")?;
    let meta = dir
        .metadata(name)
        .context("Links cannot be opened here")?
        .filter(|m| m.is_file())
        .context("The file is no longer there")?;
    let _ = meta;
    let file = dir.read_file(name)?;
    Ok((file, root.root.join(rel)))
}

fn detect_delimiter(file: &mut File, rel: &Path) -> Result<u8> {
    if rel
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("tsv"))
    {
        return Ok(b'\t');
    }

    file.seek(SeekFrom::Start(0))?;
    let mut sample = vec![0u8; 16 * 1024];
    let n = file.read(&mut sample)?;
    sample.truncate(n);
    let slice = sample.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(&sample);

    let candidates = *b",\t;";
    let mut best = b',';
    let mut best_score = 0u64;

    for &cand in &candidates {
        let mut counts = Vec::new();
        let mut in_quotes = false;
        let mut cur = 0u64;
        let mut i = 0;

        while i < slice.len() && counts.len() < 20 {
            let b = slice[i];
            if in_quotes {
                if b == b'"' {
                    if i + 1 < slice.len() && slice[i + 1] == b'"' {
                        i += 1;
                    } else {
                        in_quotes = false;
                    }
                }
            } else if b == b'"' {
                in_quotes = true;
            } else if b == cand {
                cur += 1;
            } else if b == b'\n' || b == b'\r' {
                if b == b'\r' && i + 1 < slice.len() && slice[i + 1] == b'\n' {
                    i += 1;
                }
                counts.push(cur);
                cur = 0;
            }
            i += 1;
        }
        if cur > 0 || !counts.is_empty() {
            counts.push(cur);
        }

        let non_zero: Vec<u64> = counts.into_iter().filter(|&c| c > 0).collect();
        if non_zero.is_empty() {
            continue;
        }
        let total: u64 = non_zero.iter().sum();
        let first = non_zero[0];
        let consistent = non_zero.iter().filter(|&&c| c == first).count() as u64;
        let score = total + consistent * 10;
        if score > best_score {
            best_score = score;
            best = cand;
        }
    }

    Ok(best)
}

fn get_or_build_index(file: &mut File, key: CacheKey) -> Result<Arc<CsvIndex>> {
    {
        let mut cache = INDEX_CACHE.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(pos) = cache.iter().position(|entry| entry.key == key)
            && let Some(found) = cache.remove(pos)
        {
            cache.push_front(found.clone());
            return Ok(found);
        }
    }

    let built = Arc::new(build_index(file, key)?);
    let mut cache = INDEX_CACHE.lock().unwrap_or_else(|e| e.into_inner());
    if cache.len() >= MAX_CACHE_ENTRIES {
        cache.pop_back();
    }
    cache.push_front(built.clone());
    Ok(built)
}

/// Streams the entire file in 64 KB chunks once to count rows, detect column count,
/// and capture byte offsets every `STRIDE` rows.
fn build_index(file: &mut File, key: CacheKey) -> Result<CsvIndex> {
    let delimiter = key.delimiter;
    let start_offset = skip_bom(file)?;
    file.seek(SeekFrom::Start(start_offset))?;

    let mut reader = BufReader::with_capacity(BUF_CAP, file);
    let mut checkpoints = Vec::new();
    let mut total_rows = 0u64;
    let mut max_cols = 0u32;

    let mut offset = start_offset;
    let mut in_record = false;
    let mut in_quotes = false;
    let mut pending_quote = false;
    let mut pending_cr = false;
    let mut field_start = true;
    let mut cur_cols = 0u32;

    loop {
        let buf = reader.fill_buf()?;
        if buf.is_empty() {
            break;
        }
        let len = buf.len();

        for (idx, &b) in buf.iter().enumerate() {
            let byte_pos = offset + idx as u64;

            if pending_cr {
                pending_cr = false;
                if b == b'\n' {
                    continue;
                }
            }

            if pending_quote {
                pending_quote = false;
                if b == b'"' {
                    // Escaped quote `""` inside quoted field.
                    continue;
                }
                in_quotes = false;
                field_start = false;
            }

            if !in_record {
                if total_rows.is_multiple_of(STRIDE) {
                    checkpoints.push(byte_pos);
                }
                in_record = true;
                field_start = true;
                cur_cols = 1;
            }

            if in_quotes {
                if b == b'"' {
                    pending_quote = true;
                }
            } else if field_start && b == b'"' {
                in_quotes = true;
                field_start = false;
            } else if b == delimiter {
                field_start = true;
                if total_rows < 200 {
                    cur_cols = cur_cols.saturating_add(1);
                }
            } else if b == b'\n' || b == b'\r' {
                if total_rows < 200 {
                    max_cols = max_cols.max(cur_cols);
                }
                total_rows += 1;
                in_record = false;
                field_start = true;
                if b == b'\r' {
                    pending_cr = true;
                }
            } else {
                field_start = false;
            }
        }

        offset += len as u64;
        reader.consume(len);
    }

    if in_record {
        if total_rows < 200 {
            max_cols = max_cols.max(cur_cols);
        }
        total_rows += 1;
    }

    Ok(CsvIndex {
        key,
        total_rows,
        cols: max_cols,
        checkpoints,
    })
}

fn skip_bom(file: &mut File) -> Result<u64> {
    file.seek(SeekFrom::Start(0))?;
    let mut bom = [0u8; 3];
    let n = file.read(&mut bom)?;
    Ok(if n == 3 && bom == [0xEF, 0xBB, 0xBF] {
        3
    } else {
        0
    })
}

/// Seeks to the checkpoint at or before `start`, skips `start % STRIDE` records,
/// and parses `count` records into owned fields.
fn read_window(
    file: &mut File,
    index: &CsvIndex,
    start: u64,
    count: u32,
) -> Result<Vec<Vec<String>>> {
    let cp_idx = (start / STRIDE) as usize;
    let Some(&byte_offset) = index.checkpoints.get(cp_idx) else {
        return Ok(Vec::new());
    };
    file.seek(SeekFrom::Start(byte_offset))?;
    let mut reader = BufReader::with_capacity(BUF_CAP, file);
    let mut raw = Vec::with_capacity(256);

    let delimiter = index.key.delimiter;
    let skip = start % STRIDE;
    for _ in 0..skip {
        if !read_next_record(&mut reader, &mut raw, delimiter, false)? {
            return Ok(Vec::new());
        }
    }

    let mut out = Vec::with_capacity(count as usize);
    for _ in 0..count {
        if !read_next_record(&mut reader, &mut raw, delimiter, true)? {
            break;
        }
        out.push(parse_record(&raw, delimiter));
    }
    Ok(out)
}

/// Streams records from `start_row` onward, using raw-byte prefiltering (grep style)
/// so non-matching rows never allocate field strings.
fn search_file(
    file: &mut File,
    index: &CsvIndex,
    query: &str,
    start_row: u64,
    limit: u32,
    case_sensitive: bool,
) -> Result<CsvReply> {
    if query.is_empty() || start_row >= index.total_rows {
        return Ok(CsvReply::Search {
            hits: Vec::new(),
            has_more: false,
            next_row: index.total_rows,
        });
    }

    let cp_idx = (start_row / STRIDE) as usize;
    let Some(&byte_offset) = index.checkpoints.get(cp_idx) else {
        return Ok(CsvReply::Search {
            hits: Vec::new(),
            has_more: false,
            next_row: index.total_rows,
        });
    };

    file.seek(SeekFrom::Start(byte_offset))?;
    let mut reader = BufReader::with_capacity(BUF_CAP, file);
    let mut raw = Vec::with_capacity(512);

    let delimiter = index.key.delimiter;
    let skip = start_row % STRIDE;
    for _ in 0..skip {
        if !read_next_record(&mut reader, &mut raw, delimiter, false)? {
            return Ok(CsvReply::Search {
                hits: Vec::new(),
                has_more: false,
                next_row: index.total_rows,
            });
        }
    }

    // Raw prefilter works whenever the query doesn't contain quotes (which double as `""` in CSV).
    let can_prefilter = !query.contains('"');
    let ascii_ci = !case_sensitive && query.is_ascii();
    let needle_bytes: Vec<u8> = if ascii_ci {
        query
            .as_bytes()
            .iter()
            .map(u8::to_ascii_lowercase)
            .collect()
    } else {
        query.as_bytes().to_vec()
    };
    let needle_lower = if !case_sensitive && !ascii_ci {
        query.to_lowercase()
    } else {
        String::new()
    };

    let mut hits = Vec::new();
    let mut row = start_row;
    let mut has_more = false;
    let mut next_row = index.total_rows;

    while read_next_record(&mut reader, &mut raw, delimiter, true)? {
        let maybe_match = if !can_prefilter {
            true
        } else if case_sensitive {
            find_subslice(&raw, &needle_bytes)
        } else if ascii_ci {
            find_subslice_ascii_ci(&raw, &needle_bytes)
        } else {
            String::from_utf8_lossy(&raw)
                .to_lowercase()
                .contains(&needle_lower)
        };

        if maybe_match {
            let fields = parse_record(&raw, index.key.delimiter);
            for (col_idx, field) in fields.into_iter().enumerate() {
                let matched = if case_sensitive {
                    field.contains(query)
                } else if ascii_ci {
                    find_subslice_ascii_ci(field.as_bytes(), &needle_bytes)
                } else {
                    field.to_lowercase().contains(&needle_lower)
                };

                if matched {
                    if hits.len() >= limit as usize {
                        has_more = true;
                        next_row = row;
                        return Ok(CsvReply::Search {
                            hits,
                            has_more,
                            next_row,
                        });
                    }
                    let preview = if field.chars().count() > MAX_HIT_PREVIEW_CHARS {
                        let cut: String = field.chars().take(MAX_HIT_PREVIEW_CHARS).collect();
                        format!("{cut}…")
                    } else {
                        field
                    };
                    hits.push(CsvHit {
                        row,
                        col: u32::try_from(col_idx).unwrap_or(u32::MAX),
                        value: preview,
                    });
                }
            }
        }

        row += 1;
    }

    Ok(CsvReply::Search {
        hits,
        has_more,
        next_row,
    })
}

/// Reads the next RFC-4180 record from `reader` into `out` (without its trailing newline).
/// Returns `Ok(false)` at EOF. When `capture` is false, skips the record without copying bytes.
fn read_next_record<R: BufRead>(
    reader: &mut R,
    out: &mut Vec<u8>,
    delimiter: u8,
    capture: bool,
) -> Result<bool> {
    out.clear();
    let mut any = false;
    let mut in_quotes = false;
    let mut pending_quote = false;
    let mut field_start = true;

    loop {
        let buf = reader.fill_buf()?;
        if buf.is_empty() {
            return Ok(any);
        }

        let mut consumed = 0;
        let mut done = false;
        let mut saw_cr = false;

        for (i, &b) in buf.iter().enumerate() {
            consumed = i + 1;
            any = true;

            if pending_quote {
                pending_quote = false;
                if b == b'"' {
                    if capture && out.len() < MAX_RECORD_BYTES {
                        out.push(b);
                    }
                    continue;
                }
                in_quotes = false;
                field_start = false;
            }

            if in_quotes {
                if b == b'"' {
                    pending_quote = true;
                }
                if capture && out.len() < MAX_RECORD_BYTES {
                    out.push(b);
                }
            } else if field_start && b == b'"' {
                in_quotes = true;
                field_start = false;
                if capture && out.len() < MAX_RECORD_BYTES {
                    out.push(b);
                }
            } else if b == delimiter {
                field_start = true;
                if capture && out.len() < MAX_RECORD_BYTES {
                    out.push(b);
                }
            } else if b == b'\n' {
                done = true;
                break;
            } else if b == b'\r' {
                done = true;
                saw_cr = true;
                break;
            } else {
                field_start = false;
                if capture && out.len() < MAX_RECORD_BYTES {
                    out.push(b);
                }
            }
        }

        reader.consume(consumed);

        if done {
            if saw_cr {
                let next = reader.fill_buf()?;
                if next.first() == Some(&b'\n') {
                    reader.consume(1);
                }
            }
            return Ok(true);
        }
    }
}

/// Parses one raw RFC-4180 record slice into owned cell strings.
fn parse_record(raw: &[u8], delimiter: u8) -> Vec<String> {
    let mut fields = Vec::new();
    let mut field = Vec::new();
    let mut i = 0;
    let len = raw.len();

    loop {
        field.clear();
        if i < len && raw[i] == b'"' {
            i += 1;
            while i < len {
                let b = raw[i];
                if b == b'"' {
                    if i + 1 < len && raw[i + 1] == b'"' {
                        if field.len() < MAX_FIELD_BYTES {
                            field.push(b'"');
                        }
                        i += 2;
                    } else {
                        i += 1;
                        break;
                    }
                } else {
                    if field.len() < MAX_FIELD_BYTES {
                        field.push(b);
                    }
                    i += 1;
                }
            }
            // Skip any trailing characters up to the next delimiter.
            while i < len && raw[i] != delimiter {
                i += 1;
            }
        } else {
            let start = i;
            while i < len && raw[i] != delimiter {
                i += 1;
            }
            let take = (i - start).min(MAX_FIELD_BYTES);
            field.extend_from_slice(&raw[start..start + take]);
        }

        fields.push(String::from_utf8_lossy(&field).into_owned());

        if i < len && raw[i] == delimiter {
            i += 1;
        } else {
            break;
        }
    }

    fields
}

fn find_subslice(haystack: &[u8], needle: &[u8]) -> bool {
    if needle.is_empty() {
        return true;
    }
    if needle.len() > haystack.len() {
        return false;
    }
    let first = needle[0];
    let mut pos = 0;
    let end = haystack.len() - needle.len();
    while pos <= end {
        if let Some(rel) = haystack[pos..=end].iter().position(|&b| b == first) {
            let at = pos + rel;
            if &haystack[at..at + needle.len()] == needle {
                return true;
            }
            pos = at + 1;
        } else {
            break;
        }
    }
    false
}

fn find_subslice_ascii_ci(haystack: &[u8], lower_needle: &[u8]) -> bool {
    if lower_needle.is_empty() {
        return true;
    }
    if lower_needle.len() > haystack.len() {
        return false;
    }
    let first = lower_needle[0];
    let end = haystack.len() - lower_needle.len();
    for i in 0..=end {
        if haystack[i].to_ascii_lowercase() == first
            && haystack[i + 1..i + lower_needle.len()]
                .iter()
                .zip(&lower_needle[1..])
                .all(|(&h, &n)| h.to_ascii_lowercase() == n)
        {
            return true;
        }
    }
    false
}

#[cfg(test)]
#[path = "../../tests/agents_work_folder_csv.rs"]
mod tests;
