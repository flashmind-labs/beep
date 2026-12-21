use super::*;
use std::fs;
use std::io::Write;

fn rel(path: &str) -> RelPath {
    RelPath::try_from(path).unwrap()
}

fn root(temp: &tempfile::TempDir) -> WorkRoot {
    WorkRoot::at(&fs::canonicalize(temp.path()).unwrap()).unwrap()
}

#[test]
fn parses_quoted_newlines_escaped_quotes_bom_and_tsv() {
    let t = tempfile::tempdir().unwrap();
    let r = root(&t);

    let csv_bytes =
        b"\xEF\xBB\xBFName,Note,Price\r\n\"Alpha, Inc.\",\"Line 1\nLine \"\"2\"\"\",12.50\r\nBeta,Plain,99\r\n";
    fs::write(t.path().join("items.csv"), csv_bytes).unwrap();

    let reply = run(
        &r,
        &rel("items.csv"),
        &CsvOp::Meta {
            delimiter: None,
            preview_rows: 10,
        },
    )
    .unwrap();

    match reply {
        CsvReply::Meta {
            size,
            total_rows,
            cols,
            delimiter,
            editable,
            rows,
        } => {
            assert_eq!(size, csv_bytes.len() as u64);
            assert_eq!(total_rows, 3);
            assert_eq!(cols, 3);
            assert_eq!(delimiter, b',');
            assert!(editable);
            assert_eq!(rows[0], vec!["Name", "Note", "Price"]);
            assert_eq!(rows[1], vec!["Alpha, Inc.", "Line 1\nLine \"2\"", "12.50"]);
            assert_eq!(rows[2], vec!["Beta", "Plain", "99"]);
        }
        other => panic!("unexpected reply: {other:?}"),
    }

    fs::write(t.path().join("metrics.tsv"), "k\tv\nfoo\t42\n").unwrap();
    let tsv = run(
        &r,
        &rel("metrics.tsv"),
        &CsvOp::Meta {
            delimiter: None,
            preview_rows: 10,
        },
    )
    .unwrap();
    match tsv {
        CsvReply::Meta {
            delimiter, rows, ..
        } => {
            assert_eq!(delimiter, b'\t');
            assert_eq!(rows[1], vec!["foo", "42"]);
        }
        other => panic!("unexpected reply: {other:?}"),
    }
    fs::write(
        t.path().join("unquoted_inch.csv"),
        "id,item,price\n1,24\" Monitor,299\n2,Cable,12\n",
    )
    .unwrap();
    let unquoted = run(
        &r,
        &rel("unquoted_inch.csv"),
        &CsvOp::Meta {
            delimiter: None,
            preview_rows: 10,
        },
    )
    .unwrap();
    match unquoted {
        CsvReply::Meta {
            total_rows, rows, ..
        } => {
            assert_eq!(total_rows, 3);
            assert_eq!(rows[1], vec!["1", "24\" Monitor", "299"]);
            assert_eq!(rows[2], vec!["2", "Cable", "12"]);
        }
        other => panic!("unexpected: {other:?}"),
    }
}

#[test]
fn seeks_across_multiple_checkpoints_and_searches_lazily() {
    let t = tempfile::tempdir().unwrap();
    let r = root(&t);
    let path = t.path().join("big.csv");
    {
        let mut f = fs::File::create(&path).unwrap();
        writeln!(f, "id,label,amount").unwrap();
        for i in 1..=3500u64 {
            let tag = if i == 2500 {
                "Needle \"\"Quoted\"\" Item"
            } else if i == 3499 {
                "second NEEDLE"
            } else {
                "regular row"
            };
            writeln!(f, "{i},\"{tag}\",{:.2}", i as f64 * 1.5).unwrap();
        }
    }

    let meta = run(
        &r,
        &rel("big.csv"),
        &CsvOp::Meta {
            delimiter: None,
            preview_rows: 2,
        },
    )
    .unwrap();
    match meta {
        CsvReply::Meta {
            total_rows,
            cols,
            rows,
            ..
        } => {
            assert_eq!(total_rows, 3501);
            assert_eq!(cols, 3);
            assert_eq!(rows.len(), 2);
            assert_eq!(rows[0], vec!["id", "label", "amount"]);
        }
        other => panic!("unexpected: {other:?}"),
    }

    // Seek directly past multiple 1024-row checkpoints.
    let window = run(
        &r,
        &rel("big.csv"),
        &CsvOp::Rows {
            delimiter: None,
            start: 2499,
            count: 3,
        },
    )
    .unwrap();
    match window {
        CsvReply::Rows {
            start,
            total_rows,
            rows,
        } => {
            assert_eq!(start, 2499);
            assert_eq!(total_rows, 3501);
            assert_eq!(rows.len(), 3);
            assert_eq!(rows[0][0], "2499");
            assert_eq!(rows[1][0], "2500");
            assert_eq!(rows[1][1], "Needle \"Quoted\" Item");
            assert_eq!(rows[2][0], "2501");
        }
        other => panic!("unexpected: {other:?}"),
    }

    // Case-insensitive search finds both hits and supports pagination.
    let first = run(
        &r,
        &rel("big.csv"),
        &CsvOp::Search {
            delimiter: None,
            query: "needle".into(),
            start_row: 0,
            limit: 1,
            case_sensitive: false,
        },
    )
    .unwrap();
    let resume = match first {
        CsvReply::Search {
            hits,
            has_more,
            next_row,
        } => {
            assert_eq!(hits.len(), 1);
            assert_eq!(hits[0].row, 2500);
            assert_eq!(hits[0].col, 1);
            assert!(has_more);
            assert_eq!(next_row, 3499);
            next_row
        }
        other => panic!("unexpected: {other:?}"),
    };

    let second = run(
        &r,
        &rel("big.csv"),
        &CsvOp::Search {
            delimiter: None,
            query: "needle".into(),
            start_row: resume,
            limit: 10,
            case_sensitive: false,
        },
    )
    .unwrap();
    match second {
        CsvReply::Search { hits, has_more, .. } => {
            assert_eq!(hits.len(), 1);
            assert_eq!(hits[0].row, 3499);
            assert_eq!(hits[0].col, 1);
            assert!(!has_more);
        }
        other => panic!("unexpected: {other:?}"),
    }

    // Search containing quotes still matches unescaped quotes inside fields.
    let quoted = run(
        &r,
        &rel("big.csv"),
        &CsvOp::Search {
            delimiter: None,
            query: "\"Quoted\"".into(),
            start_row: 0,
            limit: 10,
            case_sensitive: true,
        },
    )
    .unwrap();
    match quoted {
        CsvReply::Search { hits, .. } => {
            assert_eq!(hits.len(), 1);
            assert_eq!(hits[0].row, 2500);
        }
        other => panic!("unexpected: {other:?}"),
    }
}

#[test]
fn refuses_git_metadata_and_symlinks() {
    let t = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    let r = root(&t);

    fs::write(outside.path().join("secret.csv"), "a,b\n1,2\n").unwrap();
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(outside.path().join("secret.csv"), t.path().join("link.csv"))
            .unwrap();
        assert!(
            run(
                &r,
                &rel("link.csv"),
                &CsvOp::Meta {
                    delimiter: None,
                    preview_rows: 10
                }
            )
            .is_err()
        );
    }
    assert!(
        run(
            &r,
            &rel(".git/config"),
            &CsvOp::Meta {
                delimiter: None,
                preview_rows: 10
            }
        )
        .is_err()
    );
}
