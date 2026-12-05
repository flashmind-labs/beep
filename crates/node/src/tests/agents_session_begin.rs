use super::*;

fn lined(native: u64, dropped: u64) -> History {
    History {
        session: "native".into(),
        source: Source::Stores("native".into()),
        native,
        dropped,
        shift: 0,
        guessed: false,
    }
}

#[test]
fn lining_up_again_keeps_the_numbers_clients_have_for_the_tail() {
    // Lined up with 10 history entries before the tail, which began at live
    // entry 0. Five live entries dropped since, one of them a note the file
    // lacks, so the file's tail now begins at 14, not 15.
    let first = lined(10, 0);
    let again = first.realigned(5, 14);

    // The tail's first entry is still numbered 15, as clients saw it.
    assert_eq!(again.native, 15);
    assert_eq!(again.dropped, 5);
    // The history's numbers move by one to meet it: the page before 15 reads
    // the file before 14, and is numbered back up to end at 15.
    assert_eq!(again.shift, 1);
    let file_end = 15 - again.shift;
    assert_eq!(file_end, 14);
}
