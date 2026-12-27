use std::io::{Cursor, Read as _};

use zip::ZipArchive;

use super::csv::{PAGE_SIZE, PageCache};
use super::xlsx::{self, shift_formula};
use super::{CellKind, Workbook, cell_ref, col_letters, parse_tsv, to_tsv};

fn unpack(bytes: &[u8]) -> Vec<(String, String)> {
    let mut archive = ZipArchive::new(Cursor::new(bytes)).expect("zip");
    (0..archive.len())
        .map(|at| {
            let mut file = archive.by_index(at).expect("entry");
            let mut text = String::new();
            file.read_to_string(&mut text).expect("text");
            (file.name().expect("name").into_owned(), text)
        })
        .collect()
}

/// Each entry's compressed bytes, which a raw copy keeps.
fn packed(bytes: &[u8]) -> Vec<(String, Vec<u8>)> {
    let mut archive = ZipArchive::new(Cursor::new(bytes)).expect("zip");
    (0..archive.len())
        .map(|at| {
            let mut file = archive.by_index_raw(at).expect("entry");
            let mut data = Vec::new();
            file.read_to_end(&mut data).expect("bytes");
            (file.name().expect("name").into_owned(), data)
        })
        .collect()
}

fn part(bytes: &[u8], path: &str) -> Option<String> {
    unpack(bytes)
        .into_iter()
        .find(|(name, _)| name == path)
        .map(|(_, text)| text)
}

const MAIN: &str = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";

/// Two sheets with styles, rich and shared strings, a shared formula and a calculation chain.
fn styled_workbook() -> Vec<u8> {
    let parts = [
        (
            "[Content_Types].xml",
            r#"<Types><Override PartName="/xl/calcChain.xml" ContentType="calc"/><Override PartName="/xl/styles.xml" ContentType="styles"/></Types>"#
                .to_owned(),
        ),
        (
            "xl/workbook.xml",
            format!(
                r#"<workbook xmlns="{MAIN}" xmlns:r="urn:r"><sheets><sheet name="Parts" sheetId="1" r:id="rId1"/><sheet name="Notes" sheetId="2" r:id="rId3"/></sheets></workbook>"#
            ),
        ),
        (
            "xl/_rels/workbook.xml.rels",
            r#"<Relationships><Relationship Id="rId1" Target="worksheets/sheet1.xml"/><Relationship Id="rId2" Target="calcChain.xml"/><Relationship Id="rId3" Target="/xl/worksheets/sheet2.xml"/></Relationships>"#
                .to_owned(),
        ),
        (
            "xl/sharedStrings.xml",
            "<sst><si><t>Plain</t></si><si><r><t>Rich </t></r><r><t>Text</t></r></si></sst>"
                .to_owned(),
        ),
        (
            "xl/styles.xml",
            r#"<styleSheet><numFmts><numFmt numFmtId="164" formatCode="yyyy-mm-dd"/></numFmts><cellXfs><xf numFmtId="0"/><xf numFmtId="14"/><xf numFmtId="164"/></cellXfs></styleSheet>"#
                .to_owned(),
        ),
        ("xl/calcChain.xml", r#"<calcChain><c r="C2" i="1"/></calcChain>"#.to_owned()),
        ("xl/theme/theme1.xml", r#"<a:theme xmlns:a="urn:a" name="KeepMe"/>"#.to_owned()),
        (
            "xl/worksheets/sheet1.xml",
            format!(
                "<?xml version=\"1.0\"?>\r\n<worksheet xmlns=\"{MAIN}\"><dimension ref=\"A1:C3\"/><cols><col min=\"1\" max=\"1\" width=\"24\"/></cols><sheetData>\n <row r=\"1\" ht=\"20\"><c r=\"A1\" t=\"s\" s=\"0\"><v>0</v></c><c r=\"B1\" t=\"s\" s=\"1\"><v>1</v></c></row>\n <row r=\"2\"><c r=\"A2\" s=\"1\"><v>46011</v></c><c r=\"B2\" s=\"2\"><v>46011.5</v></c><c r=\"C2\"><f t=\"shared\" ref=\"C2:C3\" si=\"0\">A2+1</f><v>3</v></c></row>\n <row r=\"3\"><c r=\"C3\"><f t=\"shared\" si=\"0\"/><v>4</v></c></row>\n</sheetData><mergeCells count=\"1\"><mergeCell ref=\"A1:A1\"/></mergeCells></worksheet>"
            ),
        ),
        (
            "xl/worksheets/sheet2.xml",
            format!(r#"<worksheet xmlns="{MAIN}"><sheetData/></worksheet>"#),
        ),
    ];
    let parts: Vec<(String, String)> = parts
        .into_iter()
        .map(|(name, text)| (name.to_owned(), text))
        .collect();
    xlsx::pack(&parts).expect("workbook")
}

fn open(bytes: Vec<u8>) -> Workbook {
    Workbook::open("book.xlsx", bytes).expect("opens")
}

#[test]
fn reads_shared_strings_dates_and_widths() {
    let book = open(styled_workbook());
    let sheet = &book.sheets[0];
    let shown = |pos| sheet.cells[&pos].display.as_str();

    assert_eq!(book.sheets[1].name, "Notes");
    assert_eq!(shown((0, 0)), "Plain");
    assert_eq!(shown((0, 1)), "Rich Text");
    assert_eq!(shown((1, 0)), "2025-12-20");
    assert_eq!(sheet.cells[&(1, 0)].kind, CellKind::Date);
    assert_eq!(shown((1, 1)), "2025-12-20 12:00");
    assert_eq!(sheet.cells[&(1, 2)].raw, "=A2+1");
    assert_eq!(shown((1, 2)), "3");
    assert!(sheet.col_widths[&0] > 150.0);
}

#[test]
fn saving_one_cell_keeps_every_other_byte() {
    let original = styled_workbook();
    let mut book = open(original.clone());
    assert!(book.apply(0, [((0, 0), "Changed & saved".to_owned())]));
    let saved = book.save().expect("saves");

    let sheet = "xl/worksheets/sheet1.xml";
    let others = |bytes: &[u8]| {
        let mut parts = packed(bytes);
        // Excel is asked to work out the formulas again.
        parts.retain(|(name, _)| name != sheet && name != "xl/workbook.xml");
        parts
    };
    assert_eq!(others(&saved), others(&original));
    assert!(
        part(&saved, "xl/workbook.xml")
            .expect("workbook")
            .contains("</sheets><calcPr fullCalcOnLoad=\"1\"/></workbook>")
    );
    assert_eq!(
        part(&saved, sheet).expect("sheet"),
        part(&original, sheet).expect("sheet").replace(
            "<c r=\"A1\" t=\"s\" s=\"0\"><v>0</v></c>",
            "<c r=\"A1\" s=\"0\" t=\"inlineStr\"><is><t xml:space=\"preserve\">Changed &amp; saved</t></is></c>",
        )
    );
}

#[test]
fn editing_a_formula_drops_the_chain_and_writes_out_the_filled_cells() {
    let original = styled_workbook();
    let mut book = open(original.clone());
    book.apply(0, [((1, 2), "9".to_owned())]);
    book.apply(0, [((3, 3), "99".to_owned())]);
    book.apply(1, [((0, 0), "note".to_owned())]);
    let saved = book.save().expect("saves");

    assert_eq!(part(&saved, "xl/calcChain.xml"), None);
    for path in ["[Content_Types].xml", "xl/_rels/workbook.xml.rels"] {
        assert!(!part(&saved, path).expect("part").contains("calcChain"));
    }
    assert_eq!(
        part(&saved, "xl/theme/theme1.xml"),
        part(&original, "xl/theme/theme1.xml")
    );
    let sheet = part(&saved, "xl/worksheets/sheet1.xml").expect("sheet");
    assert!(sheet.contains("<c r=\"C2\"><v>9</v></c>"), "{sheet}");
    assert!(
        sheet.contains("<c r=\"C3\"><f>A3+1</f><v>4</v></c>"),
        "{sheet}"
    );
    assert!(sheet.contains("<row r=\"4\"><c r=\"D4\"><v>99</v></c></row>"));
    assert!(sheet.contains("<dimension ref=\"A1:D4\"/>"));
    assert!(sheet.contains("<row r=\"1\" ht=\"20\">"));

    let again = open(saved);
    assert_eq!(again.sheets[0].cells[&(2, 2)].raw, "=A3+1");
    assert_eq!(again.sheets[1].cells[&(0, 0)].display, "note");
}

/// Edits one cell of a workbook whose only sheet is `xml`, and gives the sheet as saved.
fn saved_sheet(xml: &str, pos: (usize, usize), raw: &str) -> String {
    let mut parts = unpack(&xlsx::create(&[("S", &[&["x"]])]).expect("workbook"));
    for (name, text) in &mut parts {
        if name.starts_with("xl/worksheets/") {
            xml.clone_into(text);
        }
    }
    let mut book = open(xlsx::pack(&parts).expect("workbook"));
    book.apply(0, [(pos, raw.to_owned())]);
    part(&book.save().expect("saves"), "xl/worksheets/sheet1.xml").expect("sheet")
}

#[test]
fn a_prefixed_sheet_keeps_its_prefix() {
    let xml = format!(
        r#"<x:worksheet xmlns:x="{MAIN}"><x:dimension ref="A1:A2"/><x:sheetData><x:row r="1"><x:c r="A1"><x:v>1</x:v></x:c></x:row><x:row r="2"><x:c r="A2"><x:v>2</x:v></x:c></x:row></x:sheetData></x:worksheet>"#
    );
    assert_eq!(
        saved_sheet(&xml, (0, 0), "5"),
        xml.replace("<x:v>1<", "<x:v>5<")
    );
    assert!(saved_sheet(&xml, (2, 0), "hi").contains(
        r#"<x:row r="3"><x:c r="A3" t="inlineStr"><x:is><x:t xml:space="preserve">hi</x:t></x:is></x:c></x:row></x:sheetData>"#
    ));
}

#[test]
fn cells_are_inserted_in_column_order_and_self_closed_elements_open() {
    let xml = format!(
        r#"<worksheet xmlns="{MAIN}"><sheetData><row r="2"/><row r="4"><c r="C4"><v>1</v></c></row></sheetData></worksheet>"#
    );
    assert!(saved_sheet(&xml, (3, 0), "2").contains(r#"<c r="A4"><v>2</v></c><c r="C4">"#));
    assert!(saved_sheet(&xml, (1, 1), "2").contains(r#"<row r="2"><c r="B2"><v>2</v></c></row>"#));
    assert!(
        saved_sheet(&xml, (2, 0), "2")
            .contains(r#"<row r="2"/><row r="3"><c r="A3"><v>2</v></c></row><row r="4">"#)
    );
}

#[test]
fn shifting_a_formula_moves_relative_references_only() {
    assert_eq!(
        shift_formula("SUM(A1:B$2)+LOG10($C3)+'Q1 A1'!D4+Q1!E5&\"A1\"", 2, 1),
        "SUM(B3:C$2)+LOG10($C5)+'Q1 A1'!E6+Q1!F7&\"A1\""
    );
    assert_eq!(
        shift_formula("SUM(A:A)+SUM(1:$1)", 1, 1),
        "SUM(B:B)+SUM(2:$1)"
    );
    assert_eq!(
        shift_formula("A1*YTD2024+Sätze24+XFD1", 1, 0),
        "A2*YTD2024+Sätze24+XFD2"
    );
}

#[test]
fn bytes_that_are_no_workbook_say_so() {
    let error = Workbook::open("a.xlsx", vec![1, 2, 3, 4])
        .err()
        .expect("refused");
    assert!(error.to_string().starts_with("Could not unpack"));
}

fn csv(text: &str) -> Workbook {
    Workbook::open("data.csv", text.as_bytes().to_vec()).expect("opens")
}

fn saved_text(book: &Workbook) -> String {
    String::from_utf8(book.save().expect("saves")).expect("utf-8")
}

#[test]
fn saving_a_csv_changes_only_the_edited_rows() {
    let text = "\u{feff}flag,n,x,y\r\ntrue, 007 ,,\r\n\"kept\",2,,\r\n,,,\r\n\r\nlast,1";
    let mut book = csv(text);
    assert_eq!(saved_text(&book), text);

    book.apply(0, [((1, 1), "true".to_owned())]);
    assert_eq!(saved_text(&book), text.replace(" 007 ", "true"));

    book.apply(0, [((2, 0), String::new()), ((6, 0), "new".to_owned())]);
    let expected = text.replace(" 007 ", "true").replace("\"kept\"", "");
    assert_eq!(saved_text(&book), expected + "\r\nnew\r\n");
}

#[test]
fn csv_quoting_delimiters_and_line_ends() {
    let mut book = csv("\"Item\",\"Note\"\r\n\"Widget \"\"Pro\"\"\",\"Line 1\r\nLine 2\"\r\n");
    assert_eq!(book.sheets[0].cells[&(1, 0)].display, "Widget \"Pro\"");
    assert_eq!(book.sheets[0].cells[&(1, 1)].raw, "Line 1\r\nLine 2");
    book.apply(0, [((0, 1), "a, \"b\"".to_owned())]);
    assert!(saved_text(&book).starts_with("Item,\"a, \"\"b\"\"\"\r\n"));

    assert_eq!(csv("a;b;c\n1;2;3\n").sheets[0].cells[&(1, 2)].raw, "3");
    let tsv = Workbook::open("a.tsv", b"a,b\tc\n".to_vec()).expect("opens");
    assert_eq!(tsv.sheets[0].cells[&(0, 0)].raw, "a,b");

    let mut old = csv("a\rb\r");
    old.apply(0, [((3, 0), "d".to_owned())]);
    assert_eq!(saved_text(&old), "a\rb\r\rd\r");
}

#[test]
fn a_csv_that_is_not_utf8_is_marked() {
    let book = Workbook::open("a.csv", vec![b'a', 0xFF, b'\n']).expect("opens");
    assert!(book.is_lossy());
    assert!(!csv("a\n").is_lossy());
}

#[test]
fn undo_and_redo_restore_cells_and_the_dirty_state() {
    let mut book = csv("a,b\n");
    assert!(!book.apply(0, [((0, 0), "a".to_owned())]));
    book.apply(0, [((0, 0), "x".to_owned()), ((0, 1), "y".to_owned())]);
    assert!(book.is_dirty());

    assert_eq!(book.undo().map(|hit| hit.pos), Some((0, 0)));
    assert!(!book.is_dirty());
    assert_eq!(book.sheets[0].cells[&(0, 0)].raw, "a");
    assert!(book.redo().is_some());
    assert_eq!(saved_text(&book), "x,y\n");
}

#[test]
fn search_runs_over_sheets_in_row_order() {
    let bytes = xlsx::create(&[
        (
            "First",
            &[&["Name", "Tag"], &["Alpha", "core"], &["Beta", "alpha-2"]],
        ),
        ("Second", &[&["Ref"], &["ALPHA-3"]]),
    ])
    .expect("workbook");
    let book = open(bytes);
    let at = |query, case| -> Vec<_> {
        let (hits, _) = book.search(query, case);
        hits.into_iter().map(|hit| (hit.sheet, hit.pos)).collect()
    };
    assert_eq!(at("alpha", false), [(0, (1, 0)), (0, (2, 1)), (1, (1, 0))]);
    assert_eq!(at("Alpha", true), [(0, (1, 0))]);
}

#[test]
fn clipboard_text_and_references() {
    assert_eq!(parse_tsv("a\tb\r\n1\t2\r\n"), [["a", "b"], ["1", "2"]]);
    for rows in [
        vec![vec!["a\tb", "c"], vec!["1", ""]],
        vec![vec!["two\nlines", "\"quoted\" words"]],
        vec![vec!["say \"hi\"", "\"open"]],
    ] {
        assert_eq!(parse_tsv(&to_tsv(&rows)), rows);
    }
    assert_eq!(parse_tsv("\"a\" b\tc"), [["\"a\" b", "c"]]);
    assert_eq!(col_letters(702), "AAA");
    assert_eq!(cell_ref((11, 27)), "AB12");
}

#[test]
fn the_page_cache_drops_the_page_used_longest_ago() {
    let mut cache = PageCache::default();
    for page in 0..16 {
        cache.insert(page, vec![vec![page.to_string()]]);
    }
    cache.touch(0);
    cache.insert(16, Vec::new());

    assert!(cache.has(0) && cache.has(16) && !cache.has(1));
    assert_eq!(cache.row(0), Some(&["0".to_owned()][..]));
    assert_eq!(cache.row(PAGE_SIZE), None);
}

#[test]
fn a_date_stays_a_date_and_a_padded_id_stays_text() {
    let mut book = open(styled_workbook());
    book.apply(
        0,
        [
            ((1, 0), "2025-12-21".to_owned()),
            ((1, 1), "2025-12-21 18:00".to_owned()),
            ((5, 0), "00124".to_owned()),
            ((5, 1), "1234567890123456".to_owned()),
            ((5, 2), "0.5".to_owned()),
        ],
    );
    let saved = book.save().expect("saves");
    let sheet = part(&saved, "xl/worksheets/sheet1.xml").expect("sheet");
    assert!(
        sheet.contains(r#"<c r="A2" s="1"><v>46012</v></c>"#),
        "{sheet}"
    );
    assert!(
        sheet.contains(r#"<c r="B2" s="2"><v>46012.75</v></c>"#),
        "{sheet}"
    );
    assert!(sheet.contains(r#"<c r="C6"><v>0.5</v></c>"#), "{sheet}");

    let again = open(saved);
    let cell = |pos| {
        (
            again.sheets[0].cells[&pos].raw.as_str(),
            again.sheets[0].cells[&pos].kind,
        )
    };
    assert_eq!(cell((1, 0)), ("2025-12-21", CellKind::Date));
    assert_eq!(cell((1, 1)), ("2025-12-21 18:00", CellKind::Date));
    assert_eq!(cell((5, 0)), ("00124", CellKind::Text));
    assert_eq!(cell((5, 1)), ("1234567890123456", CellKind::Text));
}

#[test]
fn table_headers_are_locked_and_chart_sheets_left_out() {
    let mut parts = unpack(&styled_workbook());
    for (name, text) in &mut parts {
        if name == "xl/worksheets/sheet2.xml" {
            *text = format!(r#"<chartsheet xmlns="{MAIN}"><sheetViews/></chartsheet>"#);
        }
    }
    parts.push((
        "xl/worksheets/_rels/sheet1.xml.rels".to_owned(),
        r#"<Relationships><Relationship Id="rId1" Type="http://x/relationships/table" Target="../tables/table1.xml"/></Relationships>"#.to_owned(),
    ));
    parts.push((
        "xl/tables/table1.xml".to_owned(),
        format!(r#"<table xmlns="{MAIN}" ref="A1:B3"/>"#),
    ));

    let mut book = open(xlsx::pack(&parts).expect("workbook"));
    assert_eq!(book.sheets.len(), 1);
    assert!(!book.apply(0, [((0, 1), "Renamed".to_owned())]));
    assert!(book.apply(0, [((0, 2), "Beside".to_owned()), ((1, 1), "5".to_owned())]));
    assert!(book.save().is_ok());
}

#[test]
fn rows_past_the_grid_stay_in_a_csv() {
    let text = "1\n".repeat(super::MAX_ROWS + 3);
    let mut book = csv(&text);
    book.apply(0, [((0, 0), "2".to_owned())]);
    assert_eq!(saved_text(&book), text.replacen('1', "2", 1));
}
