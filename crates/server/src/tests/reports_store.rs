use super::*;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

fn config() -> R2Config {
    R2Config {
        account_id: "account".into(),
        bucket: "reports".into(),
        access_key_id: SecretString::from("key-id"),
        secret_access_key: SecretString::from("secret"),
    }
}

/// The error text of a put to `endpoint`, which must fail.
async fn failed_put(endpoint: &str) -> String {
    let endpoint = endpoint.parse().expect("a local URL");
    let r2 = R2::at(
        endpoint,
        &config(),
        beep_proto::https::client().build().expect("a client"),
    )
    .expect("a valid R2 config");
    let error = r2
        .put("reports/mesh/abc.zip", b"zip".to_vec(), "application/zip")
        .await
        .expect_err("the put fails");
    format!("{error:#}")
}

#[tokio::test]
async fn a_failed_r2_put_does_not_log_the_signed_url() {
    // Refused: a port nothing listens on any more.
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("a port");
    let closed = listener.local_addr().expect("an address");
    drop(listener);
    // Answered: R2 says no.
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("a port");
    let open = listener.local_addr().expect("an address");
    tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.expect("the put connects");
        let mut read = Vec::new();
        let mut chunk = [0u8; 4096];

        while !read.ends_with(b"zip") {
            let n = stream.read(&mut chunk).await.expect("the put reads");
            assert!(n > 0, "the put ended early");
            read.extend_from_slice(&chunk[..n]);
        }

        let answer = "HTTP/1.1 403 Forbidden\r\ncontent-length: 0\r\nconnection: close\r\n\r\n";
        stream
            .write_all(answer.as_bytes())
            .await
            .expect("the answer writes");
    });

    for endpoint in [format!("http://{closed}"), format!("http://{open}")] {
        let text = failed_put(&endpoint).await;
        assert!(
            text.contains("putting reports/mesh/abc.zip in R2"),
            "{text}"
        );
        assert!(!text.contains("X-Amz"), "{text}");
        assert!(!text.contains("key-id"), "{text}");
    }
}
