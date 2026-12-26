use super::*;
use tokio::io::{AsyncWriteExt, BufReader};

#[tokio::test]
async fn lines_over_the_cap_are_dropped_whole() {
    let input = format!("short\n{}\nafter\r\nlast", "x".repeat(100));
    // A small buffer, so the long line spans many reads.
    let reader = BufReader::with_capacity(8, input.as_bytes());
    let mut lines = LineReader::new(reader, 10);
    let mut read = Vec::new();

    while let Some(line) = lines.next().await.unwrap() {
        read.push(line);
    }

    assert_eq!(
        read,
        [
            Line::Text("short".into()),
            Line::TooLong(100),
            Line::Text("after".into()),
            Line::Text("last".into()),
        ]
    );
}

#[tokio::test]
async fn a_read_dropped_mid_line_loses_nothing() {
    let (mut write, read) = tokio::io::duplex(64);
    let mut lines = LineReader::new(BufReader::new(read), 100);

    write.write_all(b"first ").await.unwrap();
    tokio::select! {
        biased;
        line = lines.next() => panic!("no line has ended: {line:?}"),
        () = tokio::task::yield_now() => {}
    }
    write.write_all(b"half\nnext\n").await.unwrap();

    assert_eq!(
        lines.next().await.unwrap(),
        Some(Line::Text("first half".into()))
    );
    assert_eq!(lines.next().await.unwrap(), Some(Line::Text("next".into())));
}
