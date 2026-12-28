use super::*;
use std::{io::Write, time::Instant};

#[test]
fn one_thread_reads_a_growing_file_and_a_failed_read_keeps_the_last() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("rollout.jsonl");
    std::fs::write(&path, "a\n").unwrap();
    let memo: Memo<Vec<String>> = Memo::new(4);
    let parses = Mutex::new(Vec::new());
    // Reads on after the lines it has, and notes how many it took.
    let read = |lines: &mut Vec<String>| -> std::io::Result<()> {
        let text = std::fs::read_to_string(&path)?;
        let new: Vec<String> = text.lines().skip(lines.len()).map(str::to_owned).collect();
        lock(&parses).push(new.len());
        lines.extend(new);
        Ok(())
    };
    memo.update(&path, read).unwrap();

    let mut file = std::fs::File::options().append(true).open(&path).unwrap();
    writeln!(file, "b").unwrap();

    std::thread::scope(|scope| {
        let mut second = None;
        let first = memo.update(&path, |lines| {
            let other = scope.spawn(|| memo.update(&path, read).unwrap());
            // Until the other one waits for this read, or is through without it.
            let limit = Instant::now() + std::time::Duration::from_secs(4);
            let waits = || {
                let kept = lock(&memo.kept);
                kept.reading
                    .get(&path)
                    .is_some_and(|gate| Arc::strong_count(gate) > 2)
            };
            while !waits() && !other.is_finished() {
                assert!(Instant::now() < limit, "the second reader never came");
                std::thread::yield_now();
            }
            second = Some(other);
            read(lines)
        });
        assert_eq!(first.unwrap(), ["a", "b"]);
        assert_eq!(second.unwrap().join().unwrap(), ["a", "b"]);
    });
    // The first line once, then the new one once.
    assert_eq!(*lock(&parses), [1, 1]);

    writeln!(file, "c").unwrap();
    let failed = memo.update(&path, |_| Err(std::io::Error::other("unreadable")));
    assert!(failed.is_err());
    assert_eq!(memo.update(&path, read).unwrap(), ["a", "b", "c"]);
    assert_eq!(*lock(&parses), [1, 1, 1]);
}
