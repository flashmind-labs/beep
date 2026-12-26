use super::*;
use std::net::Ipv4Addr;
use tokio::{
    io::{AsyncReadExt as _, AsyncWriteExt as _},
    net::TcpListener,
};

async fn serve(status: u16, body: &'static str) -> Url {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    let addr = listener.local_addr().unwrap();

    tokio::spawn(async move {
        loop {
            let (mut stream, _) = listener.accept().await.unwrap();
            tokio::spawn(async move {
                let mut request = [0u8; 4096];
                let _ = stream.read(&mut request).await;
                let reply = format!(
                    "HTTP/1.1 {status} X\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = stream.write_all(reply.as_bytes()).await;
            });
        }
    });

    Url::parse(&format!("http://{addr}/")).unwrap()
}

#[tokio::test]
async fn reads_the_balance_of_a_key_that_may_read_the_subscription() {
    let base = serve(
        200,
        r#"{"tier":"starter","character_count":381628,"character_limit":500000,"next_character_count_reset_unix":1800000000}"#,
    )
    .await;

    let balance = fetch(&base, &SecretString::from("key")).await;

    let Some(Balance::Known(c)) = balance else {
        panic!("expected a known balance, got {balance:?}");
    };
    assert_eq!((c.used, c.limit), (381_628, 500_000));
    assert_eq!(
        c.resets_at,
        Some(SystemTime::UNIX_EPOCH + Duration::from_secs(1_800_000_000))
    );
    assert_eq!(c.tier.as_deref(), Some("starter"));
}

#[tokio::test]
async fn a_key_without_user_read_is_not_permitted() {
    let base = serve(403, r#"{"detail":{"status":"missing_permissions"}}"#).await;

    let balance = fetch(&base, &SecretString::from("key")).await;

    assert_eq!(balance, Some(Balance::NotPermitted));
}

#[test]
fn dictated_time_rolls_the_day_and_keeps_the_month() {
    let mut dictated = Dictated::default();
    let first = NaiveDate::from_ymd_opt(2026, 11, 29).unwrap();
    let next = NaiveDate::from_ymd_opt(2026, 11, 30).unwrap();

    dictated.add(first, 5_000);
    dictated.add(first, 2_000);
    dictated.add(next, 1_000);

    assert_eq!((dictated.today_ms, dictated.month_ms), (1_000, 8_000));
    assert_eq!(
        dictated
            .rolled(NaiveDate::from_ymd_opt(2026, 12, 1).unwrap())
            .month_ms,
        0
    );

    let earlier = NaiveDate::from_ymd_opt(2026, 10, 3).unwrap();
    assert_eq!(
        dictated.rolled(earlier),
        dictated,
        "a clock set back keeps the counts"
    );
}
