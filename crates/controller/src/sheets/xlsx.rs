//! Excel workbooks. Saving splices the edited cells into the sheet's XML as the file has it,
//! and copies every other part of the archive without unpacking it.

use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap};
use std::io::{Cursor, Read as _, Write as _};
use std::ops::{Range, RangeInclusive};

use anyhow::{Context as _, Result, bail};
use chrono::{Days, NaiveDate, NaiveTime, Timelike as _};
use roxmltree::{Document, Node};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

use super::cell::{
    Cell, CellKind, MAX_COLS, MAX_ROWS, Pos, Sheet, cell_ref, col_letters, is_boolean, is_number,
};

/// The most a single part may unpack to.
const MAX_PART_BYTES: u64 = 256 * 1024 * 1024;
const CALC_CHAIN: &str = "xl/calcChain.xml";
const BOM: &str = "\u{feff}";

type Archive<'a> = ZipArchive<Cursor<&'a [u8]>>;

fn open(bytes: &[u8]) -> Result<Archive<'_>> {
    ZipArchive::new(Cursor::new(bytes))
        .context("Could not unpack this Excel file. It may be corrupted or encrypted.")
}

/// The archive's own spelling of `path`.
fn entry_name(archive: &Archive<'_>, path: &str) -> Option<String> {
    let path = path.trim_start_matches('/');
    let names = || archive.file_names().filter_map(Result::ok);
    names()
        .find(|name| name == path)
        .or_else(|| names().find(|name| name.eq_ignore_ascii_case(path)))
        .map(|name| name.into_owned())
}

fn part(archive: &mut Archive<'_>, path: &str) -> Result<Option<String>> {
    let Some(name) = entry_name(archive, path) else {
        return Ok(None);
    };
    let file = archive.by_name(&name)?;
    let mut text = String::new();
    file.take(MAX_PART_BYTES + 1)
        .read_to_string(&mut text)
        .with_context(|| format!("Could not read {name}"))?;
    if text.len() as u64 > MAX_PART_BYTES {
        bail!("{name} is too large to open");
    }
    Ok(Some(text))
}

fn xml(text: &str) -> Result<Document<'_>> {
    Document::parse(text.strip_prefix(BOM).unwrap_or(text)).context("Could not read the workbook")
}

fn children<'a, 'i>(node: Node<'a, 'i>, name: &'static str) -> impl Iterator<Item = Node<'a, 'i>> {
    node.children()
        .filter(move |child| child.is_element() && child.tag_name().name() == name)
}

fn child<'a, 'i>(node: Node<'a, 'i>, name: &'static str) -> Option<Node<'a, 'i>> {
    children(node, name).next()
}

fn text_of(node: Node<'_, '_>) -> String {
    node.descendants()
        .filter(Node::is_text)
        .filter_map(|text| text.text())
        .collect()
}

/// The words of a shared or inline string, without their phonetic guides.
fn rich_text(node: Node<'_, '_>) -> String {
    node.descendants()
        .filter(|n| n.tag_name().name() == "t")
        .filter(|n| !n.ancestors().any(|a| a.tag_name().name() == "rPh"))
        .map(text_of)
        .collect()
}

fn parse_ref(text: &str) -> Option<Pos> {
    let digits = text.find(|c: char| c.is_ascii_digit())?;
    let col = col_index(&text[..digits])?;
    let row = text[digits..].parse::<usize>().ok()?;
    (1..=MAX_ROWS).contains(&row).then(|| (row - 1, col))
}

fn col_index(letters: &str) -> Option<usize> {
    if letters.is_empty() || letters.len() > 3 {
        return None;
    }
    let col = letters.chars().try_fold(0, |col, c| {
        c.is_ascii_alphabetic()
            .then(|| col * 26 + usize::from(c.to_ascii_uppercase() as u8 - b'A') + 1)
    })?;
    (col <= MAX_COLS).then(|| col - 1)
}

/// The rows of a sheet's data and their cells, placed as a file that leaves out the
/// references means them.
fn placed<'a, 'i>(data: Node<'a, 'i>) -> impl Iterator<Item = (usize, Node<'a, 'i>)> {
    let mut next = 0;
    children(data, "row").map(move |row| {
        let index = row
            .attribute("r")
            .and_then(|r| r.parse::<usize>().ok())
            .filter(|r| (1..=MAX_ROWS).contains(r))
            .map_or(next, |r| r - 1);
        next = index + 1;
        (index, row)
    })
}

fn placed_cells<'a, 'i>(
    row: usize,
    node: Node<'a, 'i>,
) -> impl Iterator<Item = (Pos, Node<'a, 'i>)> {
    let mut next = 0;
    children(node, "c").map(move |cell| {
        let pos = cell
            .attribute("r")
            .and_then(parse_ref)
            .unwrap_or((row, next));
        next = pos.1 + 1;
        (pos, cell)
    })
}

/// The number format Excel calls Text.
const TEXT_FORMAT: u32 = 49;

#[derive(Default)]
struct Styles {
    /// Whether each cell style index shows a date.
    dates: Vec<bool>,
    /// Whether each cell style index takes what is typed as text.
    texts: Vec<bool>,
    /// The workbook counts days from 1904.
    date1904: bool,
}

impl Styles {
    fn read(text: Option<String>, date1904: bool) -> Result<Self> {
        let Some(text) = text else {
            return Ok(Self {
                date1904,
                ..Self::default()
            });
        };
        let doc = xml(&text)?;
        let root = doc.root_element();
        let custom: Vec<u32> = child(root, "numFmts")
            .into_iter()
            .flat_map(|formats| children(formats, "numFmt"))
            .filter(|format| format.attribute("formatCode").is_some_and(is_date_format))
            .filter_map(|format| format.attribute("numFmtId")?.parse().ok())
            .collect();
        let formats: Vec<Option<u32>> = child(root, "cellXfs")
            .into_iter()
            .flat_map(|styles| children(styles, "xf"))
            .map(|style| style.attribute("numFmtId")?.parse().ok())
            .collect();
        let is_date = |id: u32| matches!(id, 14..=22 | 45..=47) || custom.contains(&id);

        Ok(Self {
            dates: formats.iter().map(|id| id.is_some_and(is_date)).collect(),
            texts: formats.iter().map(|id| *id == Some(TEXT_FORMAT)).collect(),
            date1904,
        })
    }

    fn has(list: &[bool], style: Option<&str>) -> bool {
        style
            .and_then(|s| s.parse::<usize>().ok())
            .and_then(|s| list.get(s).copied())
            .unwrap_or(false)
    }

    fn is_date(&self, style: Option<&str>) -> bool {
        Self::has(&self.dates, style)
    }

    /// What `raw` means in a cell of `style` that held `was`: a date stays a day number, and a
    /// number that is a name, such as `00123`, stays text.
    fn value<'r>(&self, raw: &'r str, style: Option<&str>, was: Option<&Cell>) -> Value<'r> {
        let trimmed = raw.trim();
        let named = || {
            let digits = trimmed.trim_start_matches(['+', '-']);
            let zero =
                digits.starts_with('0') && digits[1..].starts_with(|c: char| c.is_ascii_digit());
            let long = digits.bytes().all(|b| b.is_ascii_digit()) && digits.len() > 15;
            zero || long
                || was.is_some_and(|was| was.kind == CellKind::Text && is_number(was.raw.trim()))
        };

        if raw.is_empty() {
            Value::Empty
        } else if Self::has(&self.texts, style) {
            Value::Text(raw)
        } else if self.is_date(style)
            && let Some(serial) = parse_date(trimmed, self.date1904)
        {
            Value::Number(serial.to_string().into())
        } else if is_number(trimmed) && named() {
            Value::Text(raw)
        } else {
            Value::plain(raw)
        }
    }
}

/// What a cell is written as.
enum Value<'r> {
    Empty,
    Formula(&'r str),
    Boolean(bool),
    Number(Cow<'r, str>),
    Text(&'r str),
}

impl<'r> Value<'r> {
    /// What typing `raw` in a plain cell makes.
    fn plain(raw: &'r str) -> Self {
        let trimmed = raw.trim();
        if raw.is_empty() {
            Self::Empty
        } else if let Some(formula) = raw.strip_prefix('=') {
            Self::Formula(formula)
        } else if is_boolean(trimmed) {
            Self::Boolean(trimmed.eq_ignore_ascii_case("true"))
        } else if is_number(trimmed) {
            Self::Number(trimmed.into())
        } else {
            Self::Text(raw)
        }
    }
}

/// The Excel serial day of a date as `format_date` shows it.
fn parse_date(text: &str, date1904: bool) -> Option<f64> {
    let (date, time) = match text.split_once(' ') {
        Some((date, time)) => (date, Some(time.trim())),
        None => (text, None),
    };
    let date = NaiveDate::parse_from_str(date, "%Y-%m-%d").ok()?;
    let fraction = match time {
        Some(time) => {
            let time = NaiveTime::parse_from_str(time, "%H:%M:%S")
                .or_else(|_| NaiveTime::parse_from_str(time, "%H:%M"))
                .ok()?;
            f64::from(time.num_seconds_from_midnight()) / 86_400.0
        }
        None => 0.0,
    };

    let days = if date1904 {
        date - NaiveDate::from_ymd_opt(1904, 1, 1)?
    } else {
        date - NaiveDate::from_ymd_opt(1899, 12, 31)?
    }
    .num_days();
    // The 1900 system counts a 29 February 1900 that never was.
    let days = if !date1904 && days >= 60 {
        days + 1
    } else {
        days
    };
    (0..=2_958_465)
        .contains(&days)
        .then_some(days as f64 + fraction)
}

/// A format with day or time letters and no digit places, outside its quoted words.
fn is_date_format(code: &str) -> bool {
    let mut chars = code.chars();
    let (mut letters, mut digits) = (false, false);
    while let Some(c) = chars.next() {
        match c {
            '"' => _ = chars.by_ref().find(|&c| c == '"'),
            '[' => _ = chars.by_ref().find(|&c| c == ']'),
            '\\' => _ = chars.next(),
            '#' | '0' | '?' => digits = true,
            _ => letters |= "ymdhYMDH".contains(c),
        }
    }
    letters && !digits
}

/// An Excel serial day as a date, with its time when it has one.
pub fn format_date(serial: f64, date1904: bool) -> String {
    let whole = serial.floor();
    let date = (0.0..=2_958_465.0).contains(&whole).then(|| {
        let days = whole as u64;
        // The 1900 system counts a 29 February 1900 that never was.
        let (epoch, days) = if date1904 {
            (NaiveDate::from_ymd_opt(1904, 1, 1), days)
        } else {
            let days = if days >= 60 { days - 1 } else { days };
            (NaiveDate::from_ymd_opt(1899, 12, 31), days)
        };
        epoch?.checked_add_days(Days::new(days))
    });
    let Some(Some(date)) = date else {
        return serial.to_string();
    };
    let fraction = serial - whole;
    if fraction <= 1e-6 {
        return date.format("%Y-%m-%d").to_string();
    }
    let minutes = (fraction * 86_400_000.0).round() as u64 / 60_000;
    format!(
        "{} {:02}:{:02}",
        date.format("%Y-%m-%d"),
        minutes / 60 % 24,
        minutes % 60
    )
}

fn decode(node: Node<'_, '_>, shared: &[String], styles: &Styles) -> Cell {
    let kind = node.attribute("t").unwrap_or("");
    let style = node.attribute("s").map(str::to_owned);
    let value = child(node, "v").map(text_of).unwrap_or_default();
    let date = || {
        value
            .parse::<f64>()
            .ok()
            .filter(|_| styles.is_date(style.as_deref()))
            .map(|serial| format_date(serial, styles.date1904))
    };
    let boolean = || {
        let yes = value == "1" || value.eq_ignore_ascii_case("true");
        if yes { "TRUE" } else { "FALSE" }.to_owned()
    };

    let (raw, display, kind) = if let Some(formula) = child(node, "f") {
        let formula = text_of(formula);
        let formula = formula.trim();
        let raw = if formula.is_empty() {
            value.clone()
        } else {
            format!("={formula}")
        };
        let display = match kind {
            "b" => boolean(),
            _ if value.is_empty() => raw.clone(),
            "" => date().unwrap_or_else(|| value.clone()),
            _ => value.clone(),
        };
        (raw, display, CellKind::Formula)
    } else {
        let text = match kind {
            "s" => Some(
                value
                    .parse::<usize>()
                    .ok()
                    .and_then(|at| shared.get(at).cloned())
                    .unwrap_or_default(),
            ),
            "inlineStr" => Some(child(node, "is").map(rich_text).unwrap_or_default()),
            "str" => Some(value.clone()),
            _ => None,
        };
        let (raw, kind) = match text {
            Some(text) if text.is_empty() => (text, CellKind::Empty),
            Some(text) => (text, CellKind::Text),
            None if kind == "b" => (boolean(), CellKind::Boolean),
            None if kind == "e" => (value.clone(), CellKind::Error),
            None if value.is_empty() => (String::new(), CellKind::Empty),
            None => match date() {
                Some(date) => (date, CellKind::Date),
                None => (value.clone(), CellKind::Number),
            },
        };
        (raw.clone(), raw, kind)
    };

    Cell {
        raw,
        display,
        kind,
        style,
    }
}

fn shared_strings(archive: &mut Archive<'_>) -> Result<Vec<String>> {
    let Some(text) = part(archive, "xl/sharedStrings.xml")? else {
        return Ok(Vec::new());
    };
    Ok(children(xml(&text)?.root_element(), "si")
        .map(rich_text)
        .collect())
}

pub(super) fn read(bytes: &[u8]) -> Result<Vec<Sheet>> {
    let mut archive = open(bytes)?;
    let workbook = part(&mut archive, "xl/workbook.xml")?
        .context("This file is not a valid .xlsx workbook.")?;
    let workbook = xml(&workbook)?;
    let date1904 = counts_from_1904(&workbook);

    let mut targets = HashMap::new();
    if let Some(rels) = part(&mut archive, "xl/_rels/workbook.xml.rels")? {
        for rel in children(xml(&rels)?.root_element(), "Relationship") {
            if let (Some(id), Some(target)) = (rel.attribute("Id"), rel.attribute("Target")) {
                let clean = target.trim_start_matches('/');
                let path = if clean.starts_with("xl/") {
                    clean.to_owned()
                } else {
                    format!("xl/{}", clean.trim_start_matches("../"))
                };
                targets.insert(id.to_owned(), path);
            }
        }
    }

    let shared = shared_strings(&mut archive)?;
    let styles = Styles::read(part(&mut archive, "xl/styles.xml")?, date1904)?;

    let mut sheets = Vec::new();
    let entries = child(workbook.root_element(), "sheets")
        .into_iter()
        .flat_map(|list| children(list, "sheet"));
    for (at, entry) in entries.enumerate() {
        // `r:id`, whatever the file calls the namespace.
        let id = entry.attributes().find(|a| a.name() == "id");
        let target = id
            .and_then(|id| targets.get(id.value()).cloned())
            .unwrap_or_else(|| format!("xl/worksheets/sheet{}.xml", at + 1));
        let Some(target) = entry_name(&archive, &target) else {
            continue;
        };
        let Some(text) = part(&mut archive, &target)? else {
            continue;
        };
        let name = entry
            .attribute("name")
            .map_or_else(|| format!("Sheet {}", at + 1), str::to_owned);
        // A chart sheet has no cells.
        if let Some(mut sheet) = read_sheet(name, target, &text, &shared, &styles)? {
            sheet.headers = table_headers(&mut archive, &sheet.target)?;
            sheets.push(sheet);
        }
    }

    if sheets.is_empty() {
        bail!("No worksheets were found in this workbook.");
    }
    Ok(sheets)
}

fn read_sheet(
    name: String,
    target: String,
    text: &str,
    shared: &[String],
    styles: &Styles,
) -> Result<Option<Sheet>> {
    let doc = xml(text)?;
    let root = doc.root_element();
    let mut cells = BTreeMap::new();

    let Some(data) = child(root, "sheetData") else {
        return Ok(None);
    };
    for (row, node) in placed(data) {
        for (pos, node) in placed_cells(row, node) {
            let cell = decode(node, shared, styles);
            if cell.kind != CellKind::Empty || cell.style.is_some() {
                cells.insert(pos, cell);
            }
        }
    }

    let mut sheet = Sheet::new(name, target, cells);
    for col in child(root, "cols")
        .into_iter()
        .flat_map(|cols| children(cols, "col"))
    {
        let number = |name| col.attribute(name).and_then(|v| v.parse::<usize>().ok());
        let width = col.attribute("width").and_then(|v| v.parse::<f32>().ok());
        if let (Some(min), Some(max), Some(width)) = (number("min"), number("max"), width)
            && min >= 1
            && width > 0.0
        {
            let pixels = (width * 7.5 + 16.0).round().clamp(64.0, 320.0);
            for col in min..=max.min(min + 256).min(MAX_COLS) {
                sheet.col_widths.insert(col - 1, pixels);
            }
        }
    }
    Ok(Some(sheet))
}

fn counts_from_1904(workbook: &Document<'_>) -> bool {
    child(workbook.root_element(), "workbookPr")
        .and_then(|pr| pr.attribute("date1904"))
        .is_some_and(|flag| flag == "1" || flag == "true")
}

/// The header row of each table of the sheet at `target`.
fn table_headers(
    archive: &mut Archive<'_>,
    target: &str,
) -> Result<Vec<(usize, RangeInclusive<usize>)>> {
    let (folder, file) = target.rsplit_once('/').unwrap_or(("", target));
    let Some(rels) = part(archive, &format!("{folder}/_rels/{file}.rels"))? else {
        return Ok(Vec::new());
    };
    let tables: Vec<String> = children(xml(&rels)?.root_element(), "Relationship")
        .filter(|rel| {
            rel.attribute("Type")
                .is_some_and(|kind| kind.ends_with("/table"))
        })
        .filter_map(|rel| rel.attribute("Target"))
        .map(|to| match to.strip_prefix("../") {
            Some(rest) => format!("xl/{rest}"),
            None if to.starts_with('/') => to.to_owned(),
            None => format!("{folder}/{to}"),
        })
        .collect();

    let mut headers = Vec::new();
    for table in tables {
        let Some(text) = part(archive, &table)? else {
            continue;
        };
        let doc = xml(&text)?;
        let root = doc.root_element();
        let mut ends = root.attribute("ref").unwrap_or_default().split(':');
        let Some(first) = ends.next().and_then(parse_ref) else {
            continue;
        };
        let last = ends.next().and_then(parse_ref).unwrap_or(first);
        if root.attribute("headerRowCount") != Some("0") {
            headers.push((first.0, first.1..=last.1));
        }
    }
    Ok(headers)
}

fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            '\r' => out.push_str("&#13;"),
            // Control characters XML 1.0 does not allow.
            '\0'..='\u{8}' | '\u{b}' | '\u{c}' | '\u{e}'..='\u{1f}' => {}
            _ => out.push(c),
        }
    }
    out
}

/// The XML of a cell holding `value`. `ns` is the sheet's own prefix with its colon, or empty.
fn encode(ns: &str, pos: Pos, value: &Value<'_>, style: Option<&str>) -> String {
    let style = style.map_or_else(String::new, |s| format!(" s=\"{}\"", escape(s)));
    let reference = cell_ref(pos);
    let cell = |attrs: &str, inner: String| {
        format!("<{ns}c r=\"{reference}\"{style}{attrs}>{inner}</{ns}c>")
    };

    match value {
        Value::Empty => format!("<{ns}c r=\"{reference}\"{style}/>"),
        Value::Formula(formula) => cell("", format!("<{ns}f>{}</{ns}f>", escape(formula))),
        Value::Boolean(yes) => cell(" t=\"b\"", format!("<{ns}v>{}</{ns}v>", u8::from(*yes))),
        Value::Number(number) => cell("", format!("<{ns}v>{number}</{ns}v>")),
        Value::Text(text) => cell(
            " t=\"inlineStr\"",
            format!(
                "<{ns}is><{ns}t xml:space=\"preserve\">{}</{ns}t></{ns}is>",
                escape(text)
            ),
        ),
    }
}

/// `formula` as it reads `rows` further down and `cols` further right: relative references
/// move; `$` ones, names, text and quoted sheet names stay.
pub fn shift_formula(formula: &str, rows: isize, cols: isize) -> String {
    let chars: Vec<char> = formula.chars().collect();
    let mut out = String::with_capacity(formula.len());
    let mut at = 0;
    let word = |c: char| c.is_alphanumeric() || c == '_' || c == '.';

    while at < chars.len() {
        let c = chars[at];
        if c == '"' || c == '\'' {
            // A doubled quote inside reads as two pieces of text side by side.
            if let Some(end) = chars[at + 1..].iter().position(|&next| next == c) {
                out.extend(&chars[at..=at + 1 + end]);
                at += end + 2;
                continue;
            }
        }
        let starts = at == 0 || !(word(chars[at - 1]) || matches!(chars[at - 1], '$' | '\\'));
        if starts
            && let Some((length, moved)) = reference(&chars[at..], rows, cols)
            && chars
                .get(at + length)
                .is_none_or(|&next| !word(next) && next != '(' && next != '!')
        {
            out.push_str(&moved);
            at += length;
            continue;
        }
        out.push(c);
        at += 1;
    }
    out
}

/// One end of a reference: its `$`, its letters or digits, and how far it reached.
fn run(
    chars: &[char],
    at: usize,
    is: fn(&char) -> bool,
    most: usize,
) -> Option<(bool, String, usize)> {
    let fixed = chars.get(at) == Some(&'$');
    let start = at + usize::from(fixed);
    let text: String = chars
        .get(start..)?
        .iter()
        .take_while(|c| is(c))
        .take(most)
        .collect();
    let end = start + text.len();
    (!text.is_empty()).then_some((fixed, text, end))
}

/// A cell (`A1`), columns (`A:C`) or rows (`1:3`) at the start of `chars`, moved.
fn reference(chars: &[char], rows: isize, cols: isize) -> Option<(usize, String)> {
    let letter: fn(&char) -> bool = char::is_ascii_alphabetic;
    let digit: fn(&char) -> bool = char::is_ascii_digit;
    let column = |fixed: bool, name: &str| {
        let col = col_index(name)?;
        Some(if fixed {
            format!("${name}")
        } else {
            col_letters(col.saturating_add_signed(cols))
        })
    };
    let line = |fixed: bool, name: &str| {
        let row = name
            .parse::<usize>()
            .ok()
            .filter(|row| (1..=MAX_ROWS).contains(row))?;
        Some(if fixed {
            format!("${name}")
        } else {
            row.saturating_add_signed(rows).max(1).to_string()
        })
    };

    if let Some((fixed, name, end)) = run(chars, 0, letter, 3) {
        if let Some((row_fixed, row, end)) = run(chars, end, digit, 7) {
            return Some((end, column(fixed, &name)? + &line(row_fixed, &row)?));
        }
        if chars.get(end) != Some(&':') {
            return None;
        }
        let (last_fixed, last, end) = run(chars, end + 1, letter, 3)?;
        return Some((
            end,
            format!("{}:{}", column(fixed, &name)?, column(last_fixed, &last)?),
        ));
    }

    let (fixed, row, end) = run(chars, 0, digit, 7)?;
    if chars.get(end) != Some(&':') {
        return None;
    }
    let (last_fixed, last, end) = run(chars, end + 1, digit, 7)?;
    Some((
        end,
        format!("{}:{}", line(fixed, &row)?, line(last_fixed, &last)?),
    ))
}

/// Replacements in a part's text, by the bytes they replace.
type Splices = Vec<(Range<usize>, String)>;

fn splice(text: &str, mut splices: Splices) -> String {
    splices.sort_by_key(|(range, _)| (range.start, range.end));
    let mut out = String::with_capacity(text.len());
    let mut copied = 0;
    for (range, with) in splices {
        out.push_str(&text[copied..range.start]);
        out.push_str(&with);
        copied = range.end;
    }
    out.push_str(&text[copied..]);
    out
}

/// Where an element's end tag starts, or `None` for `<a/>`.
fn end_tag(text: &str, node: Node<'_, '_>) -> Option<usize> {
    let range = node.range();
    let outer = &text[range.clone()];
    (!outer.ends_with("/>"))
        .then(|| outer.rfind("</").map(|at| range.start + at))
        .flatten()
}

/// Puts `inner` last in an element, opening it when it was written `<a/>`.
fn append(text: &str, node: Node<'_, '_>, tag: &str, inner: &str) -> (Range<usize>, String) {
    match end_tag(text, node) {
        Some(at) => (at..at, inner.to_owned()),
        None => {
            let end = node.range().end;
            (end - 2..end, format!(">{inner}</{tag}>"))
        }
    }
}

/// Cells filled from one formula name it by number, and only the first of them holds it.
/// When that one is edited, each of the others gets the formula written out, as it reads
/// there.
fn write_out_shared(ns: &str, data: Node<'_, '_>, sheet: &Sheet, splices: &mut Splices) {
    let mut masters: HashMap<&str, (Pos, String)> = HashMap::new();

    for (row, node) in placed(data) {
        for (pos, cell) in placed_cells(row, node) {
            let Some(formula) = child(cell, "f") else {
                continue;
            };
            let (Some("shared"), Some(index)) = (formula.attribute("t"), formula.attribute("si"))
            else {
                continue;
            };
            let edited = sheet.dirty.contains_key(&pos);

            if formula.attribute("ref").is_some() {
                let text = text_of(formula);
                if edited && !text.is_empty() {
                    masters.insert(index, (pos, text));
                } else {
                    masters.remove(index);
                }
            } else if !edited && let Some((from, text)) = masters.get(index) {
                let rows = pos.0 as isize - from.0 as isize;
                let cols = pos.1 as isize - from.1 as isize;
                let text = escape(&shift_formula(text, rows, cols));
                splices.push((formula.range(), format!("<{ns}f>{text}</{ns}f>")));
            }
        }
    }
}

/// The sheet's XML with its edited cells in it.
fn patch_sheet(
    original: &str,
    sheet: &Sheet,
    shared: &[String],
    styles: &Styles,
) -> Result<String> {
    let text = original.strip_prefix(BOM).unwrap_or(original);
    let doc = xml(text)?;
    let root = doc.root_element();
    let data = child(root, "sheetData").context("The sheet has no data to edit")?;
    // Some writers prefix every tag of the sheet.
    let ns = text[data.range().start + 1..]
        .split_once("sheetData")
        .map_or("", |(prefix, _)| prefix);
    let mut splices = Splices::new();
    write_out_shared(ns, data, sheet, &mut splices);

    let mut edits: BTreeMap<usize, BTreeMap<usize, &str>> = BTreeMap::new();
    for (&(row, col), raw) in &sheet.dirty {
        edits.entry(row).or_default().insert(col, raw);
    }
    let rows: BTreeMap<usize, Node<'_, '_>> = placed(data).collect();
    let mut new_rows = String::new();

    for (&row, cols) in &edits {
        let style = |col| {
            sheet
                .cells
                .get(&(row, col))
                .and_then(|cell| cell.style.as_deref())
        };

        let Some(&node) = rows.get(&row) else {
            let cells: String = cols
                .iter()
                .filter(|(col, raw)| !raw.is_empty() || style(**col).is_some())
                .map(|(&col, raw)| {
                    let value = styles.value(raw, style(col), None);
                    encode(ns, (row, col), &value, style(col))
                })
                .collect();
            if cells.is_empty() {
                continue;
            }
            let new_row = format!("<{ns}row r=\"{}\">{cells}</{ns}row>", row + 1);
            match rows.range(row + 1..).next() {
                Some((_, next)) => {
                    let at = next.range().start;
                    splices.push((at..at, new_row));
                }
                None => new_rows.push_str(&new_row),
            }
            continue;
        };

        let cells: BTreeMap<usize, Node<'_, '_>> = placed_cells(row, node)
            .map(|(pos, cell)| (pos.1, cell))
            .collect();
        let mut last = String::new();
        for (&col, raw) in cols {
            if let Some(cell) = cells.get(&col) {
                let was = decode(*cell, shared, styles);
                let value = styles.value(raw, style(col), Some(&was));
                splices.push((cell.range(), encode(ns, (row, col), &value, style(col))));
            } else if !raw.is_empty() || style(col).is_some() {
                let value = styles.value(raw, style(col), None);
                let new_cell = encode(ns, (row, col), &value, style(col));
                match cells.range(col + 1..).next() {
                    Some((_, next)) => {
                        let at = next.range().start;
                        splices.push((at..at, new_cell));
                    }
                    None => last.push_str(&new_cell),
                }
            }
        }
        if !last.is_empty() {
            splices.push(append(text, node, &format!("{ns}row"), &last));
        }
    }

    if !new_rows.is_empty() {
        splices.push(append(text, data, &format!("{ns}sheetData"), &new_rows));
    }
    grow_dimension(root, sheet, &mut splices);

    let bom = &original[..original.len() - text.len()];
    Ok(format!("{bom}{}", splice(text, splices)))
}

/// Widens `<dimension>` when a cell was typed outside it.
fn grow_dimension(root: Node<'_, '_>, sheet: &Sheet, splices: &mut Splices) {
    let Some(attribute) =
        child(root, "dimension").and_then(|node| node.attributes().find(|a| a.name() == "ref"))
    else {
        return;
    };
    let mut ends = attribute.value().split(':');
    let Some(mut first) = ends.next().and_then(parse_ref) else {
        return;
    };
    let mut last = ends.next().and_then(parse_ref).unwrap_or(first);
    let was = (first, last);

    for (&(row, col), _) in sheet.dirty.iter().filter(|(_, raw)| !raw.is_empty()) {
        first = (first.0.min(row), first.1.min(col));
        last = (last.0.max(row), last.1.max(col));
    }
    if (first, last) != was {
        splices.push((
            attribute.range_value(),
            format!("{}:{}", cell_ref(first), cell_ref(last)),
        ));
    }
}

/// Takes the elements `drop` picks out of a part.
fn without(original: &str, drop: impl Fn(Node<'_, '_>) -> bool) -> Result<String> {
    let text = original.strip_prefix(BOM).unwrap_or(original);
    let splices = xml(text)?
        .root_element()
        .children()
        .filter(|node| node.is_element() && drop(*node))
        .map(|node| (node.range(), String::new()))
        .collect();
    let bom = &original[..original.len() - text.len()];
    Ok(format!("{bom}{}", splice(text, splices)))
}

/// Has Excel work out every formula when it opens the workbook: the results in the file are
/// from before the edit.
fn recalculated(original: &str) -> Result<String> {
    let text = original.strip_prefix(BOM).unwrap_or(original);
    let doc = xml(text)?;
    let root = doc.root_element();
    let mut splices = Splices::new();

    if let Some(calc) = child(root, "calcPr") {
        match calc.attributes().find(|a| a.name() == "fullCalcOnLoad") {
            Some(flag) => splices.push((flag.range_value(), "1".to_owned())),
            None => {
                let outer = &text[calc.range()];
                let end = outer.find('>').context("Could not read the workbook")?;
                let end = if outer[..end].ends_with('/') {
                    end - 1
                } else {
                    end
                };
                let at = calc.range().start + end;
                splices.push((at..at, " fullCalcOnLoad=\"1\"".to_owned()));
            }
        }
    } else {
        // The schema fixes the order: these come before it.
        let before = [
            "sheets",
            "functionGroups",
            "externalReferences",
            "definedNames",
        ];
        let last = root
            .children()
            .rfind(|node| before.contains(&node.tag_name().name()))
            .context("Could not read the workbook")?;
        let ns = text[last.range().start + 1..]
            .split_once(last.tag_name().name())
            .map_or("", |(prefix, _)| prefix);
        let at = last.range().end;
        splices.push((at..at, format!("<{ns}calcPr fullCalcOnLoad=\"1\"/>")));
    }

    let bom = &original[..original.len() - text.len()];
    Ok(format!("{bom}{}", splice(text, splices)))
}

pub(super) fn write(bytes: &[u8], sheets: &[Sheet]) -> Result<Vec<u8>> {
    let mut archive = open(bytes)?;
    let mut patched = HashMap::new();
    let mut formulas_changed = false;

    let name = entry_name(&archive, "xl/workbook.xml")
        .context("This file is not a valid .xlsx workbook.")?;
    let workbook = part(&mut archive, &name)?.unwrap_or_default();
    let date1904 = counts_from_1904(&xml(&workbook)?);
    let styles = Styles::read(part(&mut archive, "xl/styles.xml")?, date1904)?;
    let shared = shared_strings(&mut archive)?;
    let formulas = sheets
        .iter()
        .flat_map(|sheet| sheet.cells.values())
        .any(|cell| cell.kind == CellKind::Formula);
    if formulas {
        patched.insert(name, recalculated(&workbook)?);
    }

    for sheet in sheets.iter().filter(|sheet| !sheet.dirty.is_empty()) {
        let original = part(&mut archive, &sheet.target)?
            .with_context(|| format!("{} is gone from the workbook", sheet.name))?;
        patched.insert(
            sheet.target.clone(),
            patch_sheet(&original, sheet, &shared, &styles)?,
        );
        formulas_changed |= sheet.formulas_changed;
    }

    // Excel builds the calculation chain again. A stale one makes it call the file damaged.
    let calc_chain = formulas_changed
        .then(|| entry_name(&archive, CALC_CHAIN))
        .flatten();
    if calc_chain.is_some() {
        for (path, attribute) in [
            ("[Content_Types].xml", "PartName"),
            ("xl/_rels/workbook.xml.rels", "Target"),
        ] {
            if let Some(name) = entry_name(&archive, path)
                && let Some(original) = part(&mut archive, &name)?
            {
                let cleaned = without(&original, |node| {
                    node.attribute(attribute)
                        .is_some_and(|value| value.ends_with("calcChain.xml"))
                })?;
                patched.insert(name, cleaned);
            }
        }
    }

    let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
    writer.set_raw_comment(archive.comment().into())?;
    for at in 0..archive.len() {
        let file = archive.by_index_raw(at)?;
        let name = file.name()?.into_owned();
        if calc_chain.as_ref() == Some(&name) {
            continue;
        }
        let Some(text) = patched.get(&name) else {
            writer.raw_copy_file(file)?;
            continue;
        };
        let mut options =
            SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
        if let Some(modified) = file.last_modified() {
            options = options.last_modified_time(modified);
        }
        drop(file);
        writer.start_file(name, options)?;
        writer.write_all(text.as_bytes())?;
    }
    Ok(writer.finish()?.into_inner())
}

/// A plain workbook of text, numbers, booleans and `=` formulas, for samples and tests.
pub fn create(sheets: &[(&str, &[&[&str]])]) -> Result<Vec<u8>> {
    const HEAD: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>"#;
    const MAIN: &str = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";
    const PACKAGE: &str = "http://schemas.openxmlformats.org/package/2006";
    const DOCUMENT: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
    const TYPE: &str = "application/vnd.openxmlformats-officedocument.spreadsheetml";

    let (mut overrides, mut entries, mut rels) = (String::new(), String::new(), String::new());
    let mut parts = Vec::new();

    for (at, (name, rows)) in sheets.iter().enumerate() {
        let number = at + 1;
        overrides.push_str(&format!(
            r#"<Override PartName="/xl/worksheets/sheet{number}.xml" ContentType="{TYPE}.worksheet+xml"/>"#
        ));
        entries.push_str(&format!(
            r#"<sheet name="{}" sheetId="{number}" r:id="rId{number}"/>"#,
            escape(name)
        ));
        rels.push_str(&format!(
            r#"<Relationship Id="rId{number}" Type="{DOCUMENT}/worksheet" Target="worksheets/sheet{number}.xml"/>"#
        ));

        let mut data = String::new();
        let mut width = 1;
        for (row, values) in rows.iter().enumerate() {
            width = width.max(values.len());
            let cells: String = values
                .iter()
                .enumerate()
                .filter(|(_, value)| !value.is_empty())
                .map(|(col, value)| encode("", (row, col), &Value::plain(value), None))
                .collect();
            data.push_str(&format!(r#"<row r="{}">{cells}</row>"#, row + 1));
        }
        parts.push((
            format!("xl/worksheets/sheet{number}.xml"),
            format!(
                r#"{HEAD}<worksheet xmlns="{MAIN}"><dimension ref="A1:{}"/><sheetData>{data}</sheetData></worksheet>"#,
                cell_ref((rows.len().max(1) - 1, width - 1))
            ),
        ));
    }

    parts.extend([
        (
            "[Content_Types].xml".to_owned(),
            format!(
                r#"{HEAD}<Types xmlns="{PACKAGE}/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/xl/workbook.xml" ContentType="{TYPE}.sheet.main+xml"/>{overrides}</Types>"#
            ),
        ),
        (
            "_rels/.rels".to_owned(),
            format!(
                r#"{HEAD}<Relationships xmlns="{PACKAGE}/relationships"><Relationship Id="rId1" Type="{DOCUMENT}/officeDocument" Target="xl/workbook.xml"/></Relationships>"#
            ),
        ),
        (
            "xl/workbook.xml".to_owned(),
            format!(
                r#"{HEAD}<workbook xmlns="{MAIN}" xmlns:r="{DOCUMENT}"><sheets>{entries}</sheets></workbook>"#
            ),
        ),
        (
            "xl/_rels/workbook.xml.rels".to_owned(),
            format!(r#"{HEAD}<Relationships xmlns="{PACKAGE}/relationships">{rels}</Relationships>"#),
        ),
    ]);
    pack(&parts)
}

/// Zips text parts under their paths.
pub(crate) fn pack(parts: &[(String, String)]) -> Result<Vec<u8>> {
    let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
    let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    for (name, text) in parts {
        writer.start_file(name.as_str(), options)?;
        writer.write_all(text.as_bytes())?;
    }
    Ok(writer.finish()?.into_inner())
}
