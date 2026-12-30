use super::*;

#[tokio::test]
async fn zstd_rejects_decompressed_frames_over_max_frame() {
    let (writer, reader) = duplex(64 * 1024);
    let mut tx = LinkTx::new(Out::Local(writer));
    let mut rx = LinkRx::new(In::Local(reader));
    tx.enable_zstd();
    rx.enable_zstd();
    rx.set_max_frame(512);

    let bomb = "A".repeat(4096);
    tx.send(&bomb).await.unwrap();
    let err = rx.recv::<String>().await.unwrap_err();
    assert!(
        format!("{err:#}").contains("exceeds frame limit"),
        "unexpected error: {err:#}"
    );
}

#[test]
fn open_and_subscriptions_handshake_stays_compatible_with_legacy_peers() {
    use crate::node::{Open, commands, subscriptions};

    #[derive(Debug, PartialEq, serde::Serialize, serde::Deserialize)]
    struct OldOpen {
        protocol: String,
    }

    #[derive(Debug, PartialEq, serde::Serialize, serde::Deserialize)]
    struct OldSubOpen {}

    let new_open = Open {
        protocol: "agents/1".into(),
        compress: true,
    };
    let bytes = rmp_serde::to_vec(&new_open).unwrap();
    assert_eq!(
        lenient::from_slice::<OldOpen>(&bytes).unwrap(),
        OldOpen {
            protocol: "agents/1".into(),
        }
    );

    let old_bytes = rmp_serde::to_vec(&OldOpen {
        protocol: "agents/1".into(),
    })
    .unwrap();
    assert_eq!(
        lenient::from_slice::<Open>(&old_bytes).unwrap(),
        Open {
            protocol: "agents/1".into(),
            compress: false,
        }
    );

    let sub_bytes = rmp_serde::to_vec(&subscriptions::Open { compress: true }).unwrap();
    assert_eq!(
        lenient::from_slice::<OldSubOpen>(&sub_bytes).unwrap(),
        OldSubOpen {}
    );

    let old_sub_bytes = rmp_serde::to_vec(&OldSubOpen {}).unwrap();
    assert_eq!(
        lenient::from_slice::<subscriptions::Open>(&old_sub_bytes).unwrap(),
        subscriptions::Open { compress: false }
    );

    let cmd_bytes = rmp_serde::to_vec(&commands::Open::Session {
        protocol: "agents/1".into(),
        compress: true,
    })
    .unwrap();
    assert_eq!(
        lenient::from_slice::<commands::Open>(&cmd_bytes).unwrap(),
        commands::Open::Session {
            protocol: "agents/1".into(),
            compress: true,
        }
    );
}
