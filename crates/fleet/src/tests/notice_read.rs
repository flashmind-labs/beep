use super::*;

fn mark(id: &str, at_ms: u64) -> Mark {
    Mark {
        id: id.into(),
        at_ms,
        digest: 7,
    }
}

#[test]
fn marks_are_positional_msgpack() {
    let bytes = Marks {
        marks: vec![mark("a", 1)],
    }
    .to_bytes()
    .expect("encodes");
    // [[["a", 1, 7]]]
    assert_eq!(bytes, [0x91, 0x91, 0x93, 0xa1, b'a', 0x01, 0x07]);
    let back = Marks::from_bytes(&bytes).expect("reads");
    assert_eq!(back.marks, [mark("a", 1)]);
}
