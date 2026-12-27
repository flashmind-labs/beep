//! Spreadsheets as the grid shows them: `.xlsx`, `.csv` and `.tsv` files read into cells,
//! edited with undo, and written back with everything nobody edited kept as it was.

mod cell;
pub mod csv;
pub mod xlsx;

use std::sync::Arc;

use anyhow::Result;

pub use cell::{Cell, CellKind, MAX_COLS, MAX_ROWS, Pos, Sheet, cell_ref, col_letters};

/// A workbook over this size is shown but not edited, and a CSV over it is read page by page.
pub const MAX_EDITABLE_BYTES: u64 = 3 * 1024 * 1024;
/// A workbook over this size is not opened.
pub const MAX_VIEWABLE_BYTES: u64 = 20 * 1024 * 1024;
pub const SEARCH_LIMIT: usize = 200;
const MAX_UNDO: usize = 100;

struct Delta {
    pos: Pos,
    before: Option<Cell>,
    before_dirty: Option<String>,
    after: Option<Cell>,
    after_dirty: String,
}

struct Step {
    sheet: usize,
    deltas: Vec<Delta>,
}

#[derive(Debug, Clone)]
enum Format {
    Xlsx(Arc<[u8]>),
    Csv(csv::Source),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hit {
    pub sheet: usize,
    pub pos: Pos,
}

pub struct Workbook {
    pub sheets: Vec<Sheet>,
    format: Format,
    undo: Vec<Step>,
    redo: Vec<Step>,
}

impl Workbook {
    /// Reads `bytes` as the kind of spreadsheet `name` says it is.
    pub fn open(name: &str, bytes: Vec<u8>) -> Result<Self> {
        let (sheets, format) = if csv::is_csv_name(name) {
            let (sheet, source) = csv::read(name, bytes);
            (vec![sheet], Format::Csv(source))
        } else {
            let bytes: Arc<[u8]> = bytes.into();
            (xlsx::read(&bytes)?, Format::Xlsx(bytes))
        };
        Ok(Self {
            sheets,
            format,
            undo: Vec::new(),
            redo: Vec::new(),
        })
    }

    pub fn is_csv(&self) -> bool {
        matches!(self.format, Format::Csv(_))
    }

    /// True for a CSV that is not UTF-8: writing it back would spoil what could not be read.
    pub fn is_lossy(&self) -> bool {
        matches!(&self.format, Format::Csv(source) if source.lossy)
    }

    pub fn is_dirty(&self) -> bool {
        self.sheets.iter().any(|sheet| !sheet.dirty.is_empty())
    }

    /// Types each text into its cell, as one step to undo. True when anything changed.
    pub fn apply(
        &mut self,
        index: usize,
        updates: impl IntoIterator<Item = (Pos, String)>,
    ) -> bool {
        let Some(sheet) = self.sheets.get_mut(index) else {
            return false;
        };
        let mut deltas = Vec::new();

        for (pos, raw) in updates {
            let before = sheet.cells.get(&pos);
            if pos.0 >= MAX_ROWS
                || pos.1 >= MAX_COLS
                || sheet.is_table_header(pos)
                || raw == before.map_or("", |cell| cell.raw.as_str())
            {
                continue;
            }
            let before = before.cloned();
            let style = before.as_ref().and_then(|cell| cell.style.clone());
            let cell = Cell::from_raw(&raw, style);
            let formula = cell.kind == CellKind::Formula
                || before.as_ref().is_some_and(|c| c.kind == CellKind::Formula);
            let after = (cell.kind != CellKind::Empty || cell.style.is_some()).then_some(cell);

            match &after {
                Some(cell) => sheet.cells.insert(pos, cell.clone()),
                None => sheet.cells.remove(&pos),
            };
            let before_dirty = sheet.dirty.insert(pos, raw.clone());
            sheet.formulas_changed |= formula;
            sheet.rows = sheet.rows.max(pos.0 + 1);
            sheet.cols = sheet.cols.max(pos.1 + 1);
            deltas.push(Delta {
                pos,
                before,
                before_dirty,
                after,
                after_dirty: raw,
            });
        }

        if deltas.is_empty() {
            return false;
        }
        self.undo.push(Step {
            sheet: index,
            deltas,
        });
        if self.undo.len() > MAX_UNDO {
            self.undo.remove(0);
        }
        self.redo.clear();
        true
    }

    /// Takes the last step back, and says which sheet and cell it was at.
    pub fn undo(&mut self) -> Option<Hit> {
        let step = self.undo.pop()?;
        let sheet = self.sheets.get_mut(step.sheet)?;
        for delta in step.deltas.iter().rev() {
            match &delta.before {
                Some(cell) => sheet.cells.insert(delta.pos, cell.clone()),
                None => sheet.cells.remove(&delta.pos),
            };
            match &delta.before_dirty {
                Some(raw) => sheet.dirty.insert(delta.pos, raw.clone()),
                None => sheet.dirty.remove(&delta.pos),
            };
        }
        let at = step.deltas.first().map(|delta| Hit {
            sheet: step.sheet,
            pos: delta.pos,
        });
        self.redo.push(step);
        at
    }

    pub fn redo(&mut self) -> Option<Hit> {
        let step = self.redo.pop()?;
        let sheet = self.sheets.get_mut(step.sheet)?;
        for delta in &step.deltas {
            match &delta.after {
                Some(cell) => sheet.cells.insert(delta.pos, cell.clone()),
                None => sheet.cells.remove(&delta.pos),
            };
            sheet.dirty.insert(delta.pos, delta.after_dirty.clone());
        }
        let at = step.deltas.first().map(|delta| Hit {
            sheet: step.sheet,
            pos: delta.pos,
        });
        self.undo.push(step);
        at
    }

    /// The file with the edits in it.
    pub fn save(&self) -> Result<Vec<u8>> {
        match &self.format {
            Format::Xlsx(bytes) => xlsx::write(bytes, &self.sheets),
            Format::Csv(source) => Ok(csv::write(source, &self.sheets[0])),
        }
    }

    /// The cells holding `query`, sheet by sheet and row by row, and whether there are more.
    pub fn search(&self, query: &str, case_sensitive: bool) -> (Vec<Hit>, bool) {
        let mut hits = Vec::new();
        if query.is_empty() {
            return (hits, false);
        }
        let fold = |text: &str| {
            if case_sensitive {
                text.to_owned()
            } else {
                text.to_lowercase()
            }
        };
        let needle = fold(query);

        for (sheet, data) in self.sheets.iter().enumerate() {
            for (&pos, cell) in &data.cells {
                if fold(&cell.display).contains(&needle) || fold(&cell.raw).contains(&needle) {
                    if hits.len() == SEARCH_LIMIT {
                        return (hits, true);
                    }
                    hits.push(Hit { sheet, pos });
                }
            }
        }
        (hits, false)
    }
}

/// The text of a block of cells for the clipboard: tabs between columns, a line per row. A
/// value that holds either is quoted, as Excel does.
pub fn to_tsv(rows: &[Vec<&str>]) -> String {
    let field = |value: &str| {
        if value.contains(['\t', '\r', '\n']) || value.starts_with('"') {
            format!("\"{}\"", value.replace('"', "\"\""))
        } else {
            value.to_owned()
        }
    };

    rows.iter()
        .map(|row| {
            row.iter()
                .map(|value| field(value))
                .collect::<Vec<_>>()
                .join("\t")
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Splits clipboard text into rows of fields.
pub fn parse_tsv(text: &str) -> Vec<Vec<String>> {
    let (mut rows, mut row) = (Vec::new(), Vec::new());
    let mut rest = text;

    loop {
        let (field, after) = quoted(rest).unwrap_or_else(|| {
            let end = rest.find(['\t', '\r', '\n']).unwrap_or(rest.len());
            (rest[..end].to_owned(), &rest[end..])
        });
        row.push(field);
        if let Some(next) = after.strip_prefix('\t') {
            rest = next;
            continue;
        }

        rows.push(std::mem::take(&mut row));
        let next = after
            .strip_prefix("\r\n")
            .or_else(|| after.strip_prefix(['\r', '\n']));
        match next {
            Some(next) if !next.is_empty() => rest = next,
            _ => return rows,
        }
    }
}

/// A quoted field at the start of `text`, and what follows it. `None` when the quote is only
/// part of the words.
fn quoted(text: &str) -> Option<(String, &str)> {
    let mut rest = text.strip_prefix('"')?;
    let mut field = String::new();

    loop {
        let end = rest.find('"')?;
        field.push_str(&rest[..end]);
        rest = &rest[end + 1..];
        match rest.strip_prefix('"') {
            Some(next) => {
                field.push('"');
                rest = next;
            }
            None => break,
        }
    }

    (rest.is_empty() || rest.starts_with(['\t', '\r', '\n'])).then_some((field, rest))
}

#[cfg(test)]
#[path = "../tests/sheets.rs"]
mod tests;
