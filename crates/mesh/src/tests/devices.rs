use super::*;
use iroh::SecretKey;

fn key() -> SecretKey {
    SecretKey::generate()
}

fn device(key: &SecretKey, name: &str, kind: DeviceKind) -> Device {
    Device {
        id: key.public(),
        name: name.to_owned(),
        kind,
        added_at_ms: 1,
    }
}

fn permutations(ops: &[DeviceOp]) -> Vec<Vec<DeviceOp>> {
    if ops.len() <= 1 {
        return vec![ops.to_vec()];
    }

    let mut all = Vec::new();

    for i in 0..ops.len() {
        let mut rest = ops.to_vec();
        let first = rest.remove(i);

        for mut tail in permutations(&rest) {
            tail.insert(0, first.clone());
            all.push(tail);
        }
    }

    all
}

fn genesis(key: &SecretKey) -> Devices {
    Devices::genesis(key, "first", DeviceKind::Desktop)
}

fn from(ops: &[DeviceOp]) -> Devices {
    let (list, merged) = Devices::from_ops(ops).unwrap();
    assert!(merged.rejected.is_empty());
    list
}

fn only_genesis(src: &Devices) -> Devices {
    from(&src.ops()[..1])
}

#[test]
fn an_op_from_a_stranger_is_refused() {
    let (a, other) = (key(), key());
    let stranger = key();
    let mut mine = genesis(&a);
    let op = DeviceOp::sign(
        &stranger,
        mine.mesh(),
        OpBody::Add(device(&other, "x", DeviceKind::Node)),
    )
    .unwrap();
    mine.merge(&[op]);
    assert_eq!(mine.pending.len(), 1);
    assert!(!mine.is_member(other.public()));
}

#[test]
fn a_signature_is_good_for_its_own_op_and_mesh_alone() {
    {
        let (a, b, c) = (key(), key(), key());
        let mut mine = genesis(&a);
        let mut theirs = mine.clone();
        let mut op = theirs.add(&a, device(&b, "b", DeviceKind::Node)).unwrap();
        // Same op, but the device it names is swapped after signing.
        let forged = theirs.add(&a, device(&c, "c", DeviceKind::Node)).unwrap();
        op.body = forged.body;
        let merged = mine.merge(&[op]);
        assert!(matches!(
            merged.rejected.as_slice(),
            [MeshError::BadSignature]
        ));
        assert!(!mine.is_member(b.public()) && !mine.is_member(c.public()));
    }

    // A removal signed for one mesh does not replay into another.
    let (a, c, b, victim) = (key(), key(), key(), key());
    let mut x = genesis(&a);
    let mut y = genesis(&c);

    for list in [&mut x, &mut y] {
        let owner = if list.mesh() == a.public() { &a } else { &c };
        list.add(owner, device(&b, "b", DeviceKind::Desktop))
            .unwrap();
        list.add(owner, device(&victim, "v", DeviceKind::Node))
            .unwrap();
    }

    let op = x.remove(&b, victim.public()).unwrap();
    let merged = y.merge(&[op]);
    assert!(matches!(
        merged.rejected.as_slice(),
        [MeshError::BadSignature]
    ));
    assert!(y.is_member(victim.public()));
}

#[test]
fn a_removed_key_comes_back_when_added_again_in_any_order() {
    let (a, b) = (key(), key());
    let mut src = genesis(&a);
    let ops = vec![
        src.add(&a, device(&b, "b", DeviceKind::Node)).unwrap(),
        src.remove(&a, b.public()).unwrap(),
        src.add(&a, device(&b, "b", DeviceKind::Node)).unwrap(),
    ];
    assert!(src.is_member(b.public()));

    for order in permutations(&ops) {
        let mut d = only_genesis(&src);
        d.merge(&order);
        assert!(d.is_member(b.public()));
        assert!(!d.is_removed(b.public()));
    }

    let gone = src.remove(&a, b.public()).unwrap();
    let mut all = ops;
    all.push(gone);

    for order in permutations(&all) {
        let mut d = only_genesis(&src);
        d.merge(&order);
        assert!(d.is_removed(b.public()));
    }
}

#[test]
fn a_removed_device_cannot_add_once_its_removal_is_known() {
    let (a, b, c) = (key(), key(), key());
    let mut d = genesis(&a);
    d.add(&a, device(&b, "b", DeviceKind::Desktop)).unwrap();
    let mut b_side = d.clone();
    let late_add = b_side.add(&b, device(&c, "c", DeviceKind::Node)).unwrap();
    d.remove(&a, b.public()).unwrap();
    let merged = d.merge(&[late_add]);
    assert!(matches!(
        merged.rejected.as_slice(),
        [MeshError::Removed(_)]
    ));
    assert!(!d.is_member(c.public()));
    assert!(matches!(
        d.add(&b, device(&c, "c", DeviceKind::Node)),
        Err(MeshError::Removed(_))
    ));
}

#[test]
fn a_node_cannot_remove_a_device() {
    let (a, n, m) = (key(), key(), key());
    let mut d = genesis(&a);
    d.add(&a, device(&n, "n", DeviceKind::Node)).unwrap();
    d.add(&a, device(&m, "m", DeviceKind::Node)).unwrap();
    assert!(matches!(
        d.remove(&n, m.public()),
        Err(MeshError::NotDesktop(_))
    ));
    let forged = DeviceOp::sign(
        &n,
        d.mesh(),
        OpBody::Remove {
            id: m.public(),
            at_ms: 1,
        },
    )
    .unwrap();
    let merged = d.merge(&[forged]);
    assert!(matches!(
        merged.rejected.as_slice(),
        [MeshError::NotDesktop(_)]
    ));
    assert!(d.is_member(m.public()));
}

/// A clock behind the last op still orders a new `Add` or `Remove` after it.
#[test]
fn a_slow_clock_cannot_undo_a_remove_or_an_add() {
    let (a, b) = (key(), key());
    let mut d = genesis(&a);
    let future = now_ms() + 3_600_000;
    let ahead = Device {
        added_at_ms: future,
        ..device(&b, "b", DeviceKind::Node)
    };
    d.add(&a, ahead).unwrap();
    d.remove(&a, b.public()).unwrap();
    assert!(d.is_removed(b.public()));
    d.add(&a, device(&b, "b", DeviceKind::Node)).unwrap();
    assert!(d.is_member(b.public()));
}
