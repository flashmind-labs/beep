//! A cell, a sheet of them and how they are named: what both file formats read into.

use std::{collections::BTreeMap, ops::RangeInclusive};

pub const MAX_ROWS: usize = 1_048_576;
pub const MAX_COLS: usize = 16_384;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CellKind {
    Empty,
    Text,
    Number,
    Boolean,
    Error,
    Formula,
    Date,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cell {
    /// What the formula bar and the editor show. A formula starts with `=`.
    pub raw: String,
    /// What the grid shows.
    pub display: String,
    pub kind: CellKind,
    /// The xlsx style index, kept when the cell is edited.
    pub style: Option<String>,
}

impl Cell {
    /// The cell that typing `raw` makes.
    pub fn from_raw(raw: &str, style: Option<String>) -> Self {
        let trimmed = raw.trim();
        let (raw, kind) = if raw.is_empty() {
            (String::new(), CellKind::Empty)
        } else if raw.starts_with('=') {
            (raw.to_owned(), CellKind::Formula)
        } else if is_boolean(trimmed) {
            (trimmed.to_ascii_uppercase(), CellKind::Boolean)
        } else if is_number(trimmed) {
            (trimmed.to_owned(), CellKind::Number)
        } else {
            (raw.to_owned(), CellKind::Text)
        };
        Self {
            display: raw.clone(),
            raw,
            kind,
            style,
        }
    }
}

pub(super) fn is_boolean(text: &str) -> bool {
    text.eq_ignore_ascii_case("true") || text.eq_ignore_ascii_case("false")
}

/// A plain decimal number: `inf`, `nan` and hexadecimal are words.
pub(super) fn is_number(text: &str) -> bool {
    text.bytes()
        .all(|b| b.is_ascii_digit() || b"+-.eE".contains(&b))
        && text.parse::<f64>().is_ok_and(f64::is_finite)
}

/// A cell's place, 0-based: row, then column.
pub type Pos = (usize, usize);

#[derive(Debug, Clone)]
pub struct Sheet {
    pub name: String,
    /// The archive path of the sheet's XML. Empty for a CSV.
    pub(super) target: String,
    /// The grid shown, with blank rows and columns past the data.
    pub rows: usize,
    pub cols: usize,
    pub cells: BTreeMap<Pos, Cell>,
    /// Column widths the file asks for, in pixels.
    pub col_widths: BTreeMap<usize, f32>,
    /// What was typed since the file was read. Empty text clears the cell.
    pub dirty: BTreeMap<Pos, String>,
    pub(super) formulas_changed: bool,
    /// The header rows of the sheet's tables. A table names its columns by them, so they are
    /// not edited here.
    pub(super) headers: Vec<(usize, RangeInclusive<usize>)>,
}

impl Sheet {
    pub(super) fn new(name: String, target: String, cells: BTreeMap<Pos, Cell>) -> Self {
        let used = cells
            .iter()
            .filter(|(_, cell)| cell.kind != CellKind::Empty);
        let (rows, cols) = used.fold((0, 0), |(rows, cols), (&(row, col), _)| {
            (rows.max(row + 1), cols.max(col + 1))
        });
        Self {
            name,
            target,
            rows: (rows + 5).clamp(20, MAX_ROWS),
            cols: (cols + 2).clamp(10, MAX_COLS),
            cells,
            col_widths: BTreeMap::new(),
            dirty: BTreeMap::new(),
            formulas_changed: false,
            headers: Vec::new(),
        }
    }

    /// Whether `pos` is the header of a table's column.
    pub fn is_table_header(&self, pos: Pos) -> bool {
        self.headers
            .iter()
            .any(|(row, cols)| *row == pos.0 && cols.contains(&pos.1))
    }
}

pub fn col_letters(col: usize) -> String {
    let mut n = col + 1;
    let mut out = Vec::new();
    while n > 0 {
        out.push(b'A' + ((n - 1) % 26) as u8);
        n = (n - 1) / 26;
    }
    out.iter().rev().map(|&b| char::from(b)).collect()
}

pub fn cell_ref((row, col): Pos) -> String {
    format!("{}{}", col_letters(col), row + 1)
}
