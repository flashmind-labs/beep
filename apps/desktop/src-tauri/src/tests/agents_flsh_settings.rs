use super::*;

fn view() -> FlshView {
    FlshView {
        zdr: Some(true),
        stream_idle_timeout_secs: None,
        quantizations: vec!["fp8".into(), "bf16".into()],
        sort: Some("throughput".into()),
        allow_fallbacks: None,
        autocompact: Some(FlshAutoCompact {
            enabled: true,
            tokens: Some(300_000),
        }),
        models: vec![
            ModelRuleView {
                model: "openrouter:vendor/model".into(),
                inherits_compaction: false,
                enabled: false,
                tokens: None,
                quantizations: None,
                only: Some(vec!["google-vertex/global".into()]),
            },
            ModelRuleView {
                model: "openrouter:vendor/fp4-only".into(),
                inherits_compaction: true,
                enabled: true,
                tokens: Some(300_000),
                quantizations: Some(vec!["fp4".into()]),
                only: None,
            },
        ],
    }
}

#[test]
fn the_page_round_trips_with_and_without_a_timeout_override() {
    for timeout_override in [None, NonZeroU32::new(120)] {
        let page = || FlshView {
            stream_idle_timeout_secs: timeout_override,
            ..view()
        };
        let settings = FlshSettings::try_from(page()).expect("valid settings");
        assert_eq!(settings.sort, Some(FlshSort::Throughput));
        assert_eq!(settings.stream_idle_timeout_secs, timeout_override);
        assert_eq!(FlshView::from(settings), page());
    }
}

#[test]
fn bad_text_is_refused() {
    let quant = FlshView {
        quantizations: vec!["fp7".into()],
        ..view()
    };
    assert!(FlshSettings::try_from(quant).is_err());
    let sort = FlshView {
        sort: Some("fastest".into()),
        ..view()
    };
    assert!(FlshSettings::try_from(sort).is_err());
    let model = FlshView {
        models: vec![ModelRuleView {
            model: "vendor/model".into(),
            inherits_compaction: false,
            enabled: true,
            tokens: None,
            quantizations: None,
            only: None,
        }],
        ..view()
    };
    assert!(FlshSettings::try_from(model).is_err());
    let tokens = FlshView {
        autocompact: Some(FlshAutoCompact {
            enabled: true,
            tokens: Some(10),
        }),
        ..view()
    };
    assert!(FlshSettings::try_from(tokens).is_err());
    let rule_quant = FlshView {
        models: vec![ModelRuleView {
            quantizations: Some(vec!["fp7".into()]),
            ..view().models.remove(0)
        }],
        ..view()
    };
    assert!(FlshSettings::try_from(rule_quant).is_err());
}

#[test]
fn parse_openrouter_slug_validates_model_names() {
    assert_eq!(
        parse_openrouter_slug("openrouter:anthropic/claude-opus-5.5").unwrap(),
        ("anthropic", "claude-opus-5.5")
    );
    assert_eq!(
        parse_openrouter_slug("~anthropic/claude-opus-5.5:nitro").unwrap(),
        ("anthropic", "claude-opus-5.5")
    );
    assert!(parse_openrouter_slug("openrouter:anthropic/*").is_err());
    assert!(parse_openrouter_slug("no-slash").is_err());
    assert!(matches!(
        classify_provider_query("openrouter:anthropic/*").unwrap(),
        ProviderQuery::Vendor("anthropic")
    ));
    assert!(matches!(
        classify_provider_query("").unwrap(),
        ProviderQuery::AllProviders
    ));
    assert!(matches!(
        classify_provider_query("openrouter:anthropic/claude-opus-5.5").unwrap(),
        ProviderQuery::Model("anthropic", "claude-opus-5.5")
    ));
}

#[tokio::test]
async fn fetch_openrouter_endpoints_builds_tls_client_and_parses_both_routes() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    async fn serve_once(body: &'static str) -> (String, tokio::task::JoinHandle<String>) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let task = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut buf = [0u8; 2048];
            let n = stream.read(&mut buf).await.unwrap();
            let req = String::from_utf8_lossy(&buf[..n]).into_owned();
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            stream.write_all(resp.as_bytes()).await.unwrap();
            req
        });
        (url, task)
    }

    let (base, server) = serve_once(
        r#"{"data":{"endpoints":[{"tag":"google-vertex/global","provider_name":"Google","quantization":"unknown","pricing":{"prompt":"0.000004","completion":"0.00002","input_cache_read":"0.0000002"},"status":0}]}}"#,
    )
    .await;
    let endpoints = fetch_openrouter_endpoints(&base, "openrouter:anthropic/claude-opus-5.5")
        .await
        .expect("fetches model endpoints");
    assert!(
        server
            .await
            .unwrap()
            .starts_with("GET /models/anthropic/claude-opus-5.5/endpoints ")
    );
    assert_eq!(endpoints.len(), 1);
    assert_eq!(endpoints[0].tag, "google-vertex/global");
    assert_eq!(endpoints[0].provider_name, "Google");

    let (base, server) = serve_once(
        r#"{"data":[{"slug":"amazon-bedrock","name":"Amazon Bedrock"},{"slug":"google-vertex","name":"Google"}]}"#,
    )
    .await;
    let providers = fetch_openrouter_endpoints(&base, "")
        .await
        .expect("fetches full provider catalog");
    assert!(server.await.unwrap().starts_with("GET /providers "));
    assert_eq!(providers.len(), 2);
    assert_eq!(providers[0].tag, "amazon-bedrock");
    assert_eq!(providers[1].tag, "google-vertex");
}

#[tokio::test]
async fn a_vendor_lists_only_the_providers_of_its_models() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move {
        loop {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut buf = [0u8; 2048];
            let n = stream.read(&mut buf).await.unwrap();
            let req = String::from_utf8_lossy(&buf[..n]).into_owned();
            let (status, body) = match req.split(' ').nth(1).unwrap() {
                "/models" => (
                    "200 OK",
                    r#"{"data":[{"id":"anthropic/a"},{"id":"anthropic/b"},{"id":"anthropic/gone"},{"id":"openai/c"}]}"#,
                ),
                "/models/anthropic/a/endpoints" => (
                    "200 OK",
                    r#"{"data":{"endpoints":[{"tag":"google-vertex/global","provider_name":"Google"},{"tag":"anthropic","provider_name":"Anthropic"}]}}"#,
                ),
                "/models/anthropic/b/endpoints" => (
                    "200 OK",
                    r#"{"data":{"endpoints":[{"tag":"google-vertex/global","provider_name":"Google"}]}}"#,
                ),
                _ => ("404 Not Found", ""),
            };
            let resp = format!(
                "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            stream.write_all(resp.as_bytes()).await.unwrap();
        }
    });

    let providers = fetch_openrouter_endpoints(&base, "openrouter:anthropic/*")
        .await
        .expect("fetches the vendor's endpoints");
    let tags: Vec<&str> = providers.iter().map(|p| p.tag.as_str()).collect();
    assert_eq!(tags, ["anthropic", "google-vertex/global"]);
}
