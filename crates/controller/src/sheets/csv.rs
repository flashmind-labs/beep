//! RFC 4180 CSV and TSV: reading, writing back only the rows that changed, and the page
//! cache of a file too large to hold.

use std::collections::{BTreeMap, VecDeque};
use std::sync::Arc;

use super::cell::{Cell, CellKind, MAX_COLS, MAX_ROWS, Sheet};

/// Rows asked for at a time from a file that stays on its machine.
pub const PAGE_SIZE: u64 = 200;
const MAX_PAGES: usize = 16;
const BOM: &str = "\u{feff}";

pub fn is_csv_name(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    name.ends_with(".csv") || name.ends_with(".tsv")
}

/// What a CSV was read from: its byte order mark, fields and lines.
#[derive(Debug, Clone)]
pub(super) struct Source {
    bom: bool,
    delimiter: char,
    eol: &'static str,
    rows: Vec<Vec<String>>,
    /// Each row as the file had it, with its line end.
    lines: Vec<Arc<str>>,
    pub(super) lossy: bool,
}

pub(super) fn read(name: &str, bytes: Vec<u8>) -> (Sheet, Source) {
    let (text, lossy) = match String::from_utf8(bytes) {
        Ok(text) => (text, false),
        Err(error) => (String::from_utf8_lossy(error.as_bytes()).into_owned(), true),
    };
    let bom = text.starts_with(BOM);
    let body = text.strip_prefix(BOM).unwrap_or(&text);
    let eol = if body.contains("\r\n") {
        "\r\n"
    } else if body.contains('\r') && !body.contains('\n') {
        "\r"
    } else {
        "\n"
    };
    let delimiter = if name.to_ascii_lowercase().ends_with(".tsv") {
        '\t'
    } else {
        detect_delimiter(body)
    };
    let (rows, lines) = parse(body, delimiter);

    let mut cells = BTreeMap::new();
    for (row, fields) in rows.iter().enumerate().take(MAX_ROWS) {
        for (col, raw) in fields.iter().enumerate().take(MAX_COLS) {
            if !raw.is_empty() {
                let mut cell = Cell::from_raw(raw, None);
                cell.raw.clone_from(raw);
                cells.insert((row, col), cell);
            }
        }
    }

    let width = rows.iter().map(Vec::len).max().unwrap_or(0);
    let mut sheet = Sheet::new(name.to_owned(), String::new(), cells);
    sheet.rows = (rows.len() + 5).clamp(20, MAX_ROWS);
    sheet.cols = (width + 2).clamp(10, MAX_COLS);

    let source = Source {
        bom,
        delimiter,
        eol,
        rows,
        lines,
        lossy,
    };
    (sheet, source)
}

/// The likeliest of comma, tab and semicolon, by the first lines.
fn detect_delimiter(text: &str) -> char {
    let mut best = (',', 0);

    for candidate in [',', '\t', ';'] {
        let mut counts = Vec::new();
        let (mut quoted, mut current) = (false, 0_usize);
        let mut chars = text.chars().take(16_384).peekable();

        while counts.len() < 20
            && let Some(c) = chars.next()
        {
            if quoted {
                if c == '"' && chars.next_if_eq(&'"').is_none() {
                    quoted = false;
                }
            } else if c == '"' {
                quoted = true;
            } else if c == candidate {
                current += 1;
            } else if c == '\n' || c == '\r' {
                if c == '\r' {
                    chars.next_if_eq(&'\n');
                }
                counts.push(current);
                current = 0;
            }
        }
        counts.push(current);
        counts.retain(|&count| count > 0);

        let Some(&first) = counts.first() else {
            continue;
        };
        let consistent = counts.iter().filter(|&&count| count == first).count();
        let score = counts.iter().sum::<usize>() + consistent * 10;
        if score > best.1 {
            best = (candidate, score);
        }
    }
    best.0
}

fn parse(text: &str, delimiter: char) -> (Vec<Vec<String>>, Vec<Arc<str>>) {
    let (mut rows, mut lines) = (Vec::new(), Vec::new());
    let (mut row, mut field) = (Vec::new(), String::new());
    let (mut quoted, mut field_start, mut line_start) = (false, true, 0);
    let mut chars = text.char_indices().peekable();

    while let Some((at, c)) = chars.next() {
        if quoted {
            if c != '"' {
                field.push(c);
            } else if chars.next_if(|&(_, next)| next == '"').is_some() {
                field.push('"');
            } else {
                quoted = false;
            }
        } else if field_start && c == '"' {
            quoted = true;
            field_start = false;
        } else if c == delimiter {
            row.push(std::mem::take(&mut field));
            field_start = true;
        } else if c == '\n' || c == '\r' {
            let mut end = at + 1;
            if c == '\r' && chars.next_if(|&(_, next)| next == '\n').is_some() {
                end += 1;
            }
            row.push(std::mem::take(&mut field));
            rows.push(std::mem::take(&mut row));
            lines.push(Arc::from(&text[line_start..end]));
            line_start = end;
            field_start = true;
        } else {
            field.push(c);
            field_start = false;
        }
    }

    // A file that ends with a line end has no row after it.
    if !field_start || !row.is_empty() {
        row.push(field);
        rows.push(row);
        lines.push(Arc::from(&text[line_start..]));
    }
    (rows, lines)
}

/// A row nobody edited goes back as the file had it, and an edited one keeps its number of
/// fields.
pub(super) fn write(source: &Source, sheet: &Sheet) -> Vec<u8> {
    let mut edited: BTreeMap<usize, BTreeMap<usize, &str>> = BTreeMap::new();
    let mut count = source.rows.len();

    for (&pos, cell) in &sheet.cells {
        if cell.kind == CellKind::Empty && cell.raw.is_empty() {
            continue;
        }
        // What was typed, not the cell it was read as: `true` stays `true`.
        let text = sheet.dirty.get(&pos).unwrap_or(&cell.raw);
        edited.entry(pos.0).or_default().insert(pos.1, text);
        count = count.max(pos.0 + 1);
    }

    let mut out = String::new();
    if source.bom {
        out.push_str(BOM);
    }
    for row in 0..count {
        let was = source.rows.get(row).map_or(&[][..], Vec::as_slice);
        let now = edited.get(&row);
        let now_width = now
            .and_then(|fields| fields.last_key_value())
            .map_or(0, |(&col, _)| col + 1);
        // Rows and columns past those read are kept in the file but not in the grid.
        let fields: Vec<&str> = (0..was.len().max(now_width))
            .map(|col| {
                if col >= MAX_COLS {
                    was.get(col).map_or("", String::as_str)
                } else {
                    now.and_then(|fields| fields.get(&col))
                        .copied()
                        .unwrap_or("")
                }
            })
            .collect();
        let same = row >= MAX_ROWS
            || row < source.rows.len()
                && fields
                    .iter()
                    .enumerate()
                    .all(|(col, &field)| field == was.get(col).map_or("", String::as_str));

        if same {
            let line = &source.lines[row];
            out.push_str(line);
            // Only the last line of a file can lack its end.
            if row + 1 < count && !line.ends_with(['\r', '\n']) {
                out.push_str(source.eol);
            }
        } else {
            for (col, field) in fields.iter().enumerate() {
                if col > 0 {
                    out.push(source.delimiter);
                }
                push_field(&mut out, field, source.delimiter);
            }
            out.push_str(source.eol);
        }
    }
    out.into_bytes()
}

fn push_field(out: &mut String, value: &str, delimiter: char) {
    if value.contains([delimiter, '"', '\n', '\r']) {
        out.push('"');
        out.push_str(&value.replace('"', "\"\""));
        out.push('"');
    } else {
        out.push_str(value);
    }
}

/// The pages of a large file last looked at, so memory stays flat while scrolling.
#[derive(Default)]
pub struct PageCache {
    /// Least recently used first.
    pages: VecDeque<(u64, Vec<Vec<String>>)>,
}

impl PageCache {
    pub fn has(&self, page: u64) -> bool {
        self.pages.iter().any(|(index, _)| *index == page)
    }

    pub fn insert(&mut self, page: u64, rows: Vec<Vec<String>>) {
        self.pages.retain(|(index, _)| *index != page);
        self.pages.push_back((page, rows));
        if self.pages.len() > MAX_PAGES {
            self.pages.pop_front();
        }
    }

    /// Marks the page holding `row` as used, so it outlasts those scrolled away from.
    pub fn touch(&mut self, row: u64) {
        if let Some(at) = self.pages.iter().position(|(i, _)| *i == row / PAGE_SIZE)
            && let Some(page) = self.pages.remove(at)
        {
            self.pages.push_back(page);
        }
    }

    /// The fields of `row`, or `None` while its page is not here.
    pub fn row(&self, row: u64) -> Option<&[String]> {
        let (_, rows) = self
            .pages
            .iter()
            .find(|(index, _)| *index == row / PAGE_SIZE)?;
        let at = usize::try_from(row % PAGE_SIZE).ok()?;
        Some(rows.get(at).map_or(&[][..], Vec::as_slice))
    }
}
