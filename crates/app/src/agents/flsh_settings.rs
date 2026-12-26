//! flsh's own settings on the Coding agents page: OpenRouter routing, which
//! pi takes too, and auto-compact, for all models and per model, the same on
//! every machine. The page sends plain text; it
//! is parsed into the protocol's types here, and checked before it goes.

use crate::host::State;
use crate::{
    error::{DesktopError, Result},
    fleet::projects::desk,
};
use beep_fleet::Session;
use beep_proto::{
    FlshAutoCompact, FlshModel, FlshModelRule, FlshQuantization, FlshSettings, FlshSort,
};
use futures::{StreamExt, stream};
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use std::{collections::BTreeMap, num::NonZeroU32, time::Duration};

const ENDPOINTS_TIMEOUT: Duration = Duration::from_secs(15);
const OPENROUTER_API_BASE: &str = "https://openrouter.ai/api/v1";
/// How many of a vendor's models are asked for their endpoints at once.
const VENDOR_REQUESTS: usize = 8;

/// The settings as the page reads and writes them. Null or empty means
/// flsh's own default.
#[derive(Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct FlshView {
    zdr: Option<bool>,
    quantizations: Vec<String>,
    /// `price`, `throughput` or `latency`.
    sort: Option<String>,
    allow_fallbacks: Option<bool>,
    autocompact: Option<FlshAutoCompact>,
    models: Vec<ModelRuleView>,
    stream_idle_timeout_secs: Option<NonZeroU32>,
}

#[derive(Debug, Serialize, Deserialize, PartialEq)]
pub struct ModelRuleView {
    /// `provider:model`, such as `openrouter:vendor/model`.
    model: String,
    /// Compacts as all models do; `enabled` and `tokens` are then unused.
    inherits_compaction: bool,
    enabled: bool,
    tokens: Option<u32>,
    /// Null keeps the list for all models; empty allows any.
    quantizations: Option<Vec<String>>,
    /// OpenRouter provider tags allowed for this model (`only`).
    #[serde(default)]
    only: Option<Vec<String>>,
}

/// One upstream OpenRouter provider endpoint for a model.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct OpenRouterEndpointView {
    /// Provider tag accepted by OpenRouter's `provider.only` (for example `google-vertex/global`).
    pub tag: String,
    /// Human-readable provider name (for example `Google`).
    pub provider_name: String,
    /// Reported quantization (for example `fp8` or `unknown`).
    pub quantization: Option<String>,
    /// Input price per token in USD.
    pub prompt_price: Option<String>,
    /// Output price per token in USD.
    pub completion_price: Option<String>,
    /// Cache read price per token in USD.
    pub cache_read_price: Option<String>,
    /// Endpoint status (`0` is active).
    pub status: Option<i32>,
}

impl From<FlshSettings> for FlshView {
    fn from(settings: FlshSettings) -> Self {
        Self {
            zdr: settings.zdr,
            quantizations: names(settings.quantizations),
            sort: settings.sort.map(|sort| <&str>::from(sort).to_owned()),
            allow_fallbacks: settings.allow_fallbacks,
            autocompact: settings.autocompact,
            stream_idle_timeout_secs: settings.stream_idle_timeout_secs,
            models: settings
                .models
                .into_iter()
                .map(|rule| ModelRuleView {
                    model: rule.model.to_string(),
                    inherits_compaction: rule.inherits_compaction,
                    enabled: rule.autocompact.enabled,
                    tokens: rule.autocompact.tokens,
                    quantizations: rule.quantizations.map(names),
                    only: rule.only,
                })
                .collect(),
        }
    }
}

impl TryFrom<FlshView> for FlshSettings {
    type Error = DesktopError;

    fn try_from(view: FlshView) -> Result<Self> {
        let bad = |text: String| DesktopError::BadRequest(text);
        let quantizations = parsed(&view.quantizations)?;
        let sort = view
            .sort
            .as_deref()
            .map(|sort| {
                sort.parse::<FlshSort>()
                    .map_err(|_| bad(format!("{sort} is not a provider sort.")))
            })
            .transpose()?;
        // A released node writes a rule's compaction even when it inherits:
        // there it is the rule for all models.
        let inherited = view.autocompact.unwrap_or(FlshAutoCompact {
            enabled: true,
            tokens: None,
        });
        let models = view
            .models
            .into_iter()
            .map(|rule| {
                let name = rule.model.trim();
                let model = name.parse::<FlshModel>().map_err(|_| {
                    bad(format!(
                        "{name} is not a model flsh knows; name it provider:model, such as openrouter:vendor/model."
                    ))
                })?;
                let autocompact = match rule.inherits_compaction {
                    true => inherited,
                    false => FlshAutoCompact {
                        enabled: rule.enabled,
                        tokens: rule.tokens,
                    },
                };
                let only = rule.only.map(|providers| {
                    providers
                        .into_iter()
                        .map(|provider| provider.trim().to_owned())
                        .collect()
                });
                Ok(FlshModelRule {
                    model,
                    autocompact,
                    inherits_compaction: rule.inherits_compaction,
                    quantizations: rule.quantizations.as_deref().map(parsed).transpose()?,
                    only,
                })
            })
            .collect::<Result<Vec<_>>>()?;
        let settings = FlshSettings {
            zdr: view.zdr,
            quantizations,
            sort,
            allow_fallbacks: view.allow_fallbacks,
            autocompact: view.autocompact,
            stream_idle_timeout_secs: view.stream_idle_timeout_secs,
            models,
        };
        settings.check().map_err(|e| bad(e.to_string()))?;
        Ok(settings)
    }
}

/// Quantizations as the page shows them.
fn names(quantizations: Vec<FlshQuantization>) -> Vec<String> {
    quantizations
        .into_iter()
        .map(|q| <&str>::from(q).to_owned())
        .collect()
}

/// Quantizations the page sent.
fn parsed(names: &[String]) -> Result<Vec<FlshQuantization>> {
    names
        .iter()
        .map(|q| {
            q.parse::<FlshQuantization>().map_err(|_| {
                DesktopError::BadRequest(format!("{q} is not a quantization OpenRouter knows."))
            })
        })
        .collect()
}

/// The user's flsh settings.
pub async fn flsh_settings_get(fleet: State<Arc<Session>>) -> Result<Option<FlshView>> {
    Ok(Some(desk(&fleet).await?.flsh().into()))
}

/// Saves the user's flsh settings for every machine.
pub async fn flsh_settings_save(fleet: State<Arc<Session>>, settings: FlshView) -> Result<()> {
    let settings = FlshSettings::try_from(settings)?;
    Ok(desk(&fleet).await?.save_flsh(&settings).await?)
}

/// Lists upstream OpenRouter providers for `model`.
///
/// For a concrete model (`openrouter:vendor/model`), queries OpenRouter's
/// `/models/{vendor}/{model}/endpoints` API. For a vendor wildcard
/// (`openrouter:vendor/*`), joins those of each of the vendor's models. For
/// a blank model, returns OpenRouter's full `/providers` catalog.
pub async fn flsh_openrouter_model_providers(model: String) -> Result<Vec<OpenRouterEndpointView>> {
    fetch_openrouter_endpoints(OPENROUTER_API_BASE, &model).await
}

#[derive(Deserialize)]
struct ProvidersResponse {
    #[serde(default)]
    data: Vec<RawProvider>,
}

#[derive(Deserialize)]
struct RawProvider {
    slug: String,
    #[serde(default)]
    name: String,
}

#[derive(Deserialize)]
struct ModelsResponse {
    #[serde(default)]
    data: Vec<RawModel>,
}

#[derive(Deserialize)]
struct RawModel {
    id: String,
}

#[derive(Deserialize)]
struct EndpointsResponse {
    data: EndpointsData,
}

#[derive(Deserialize)]
struct EndpointsData {
    #[serde(default)]
    endpoints: Vec<RawEndpoint>,
}

#[derive(Deserialize)]
struct RawEndpoint {
    tag: String,
    #[serde(default)]
    provider_name: String,
    #[serde(default)]
    quantization: Option<String>,
    #[serde(default)]
    pricing: RawPricing,
    #[serde(default)]
    status: Option<i32>,
}

#[derive(Default, Deserialize)]
struct RawPricing {
    #[serde(default)]
    prompt: Option<String>,
    #[serde(default)]
    completion: Option<String>,
    #[serde(default)]
    input_cache_read: Option<String>,
}

/// Normalizes an OpenRouter model name (`openrouter:author/slug`, `author/slug`,
/// with optional leading `~` or `:variant`) into `(author, slug)`.
fn parse_openrouter_slug(model: &str) -> Result<(&str, &str)> {
    let bad = |msg: String| DesktopError::BadRequest(msg);
    let trimmed = model.trim();
    let without_provider = trimmed
        .get(..11)
        .filter(|prefix| prefix.eq_ignore_ascii_case("openrouter:"))
        .map_or(trimmed, |_| &trimmed[11..]);
    let without_tilde = without_provider.trim_start_matches('~');
    let canonical = without_tilde
        .split_once(':')
        .map_or(without_tilde, |(base, _)| base);
    let Some((author, slug)) = canonical.split_once('/') else {
        return Err(bad(format!(
            "{model} is not an OpenRouter model (expected openrouter:vendor/model)."
        )));
    };
    let ok = |part: &str| {
        !part.is_empty()
            && !part.contains('/')
            && !part.contains('*')
            && !part.contains('?')
            && !part.contains('#')
            && !part.chars().any(char::is_whitespace)
            && part != "."
            && part != ".."
    };
    if !ok(author) || !ok(slug) {
        return Err(bad(format!("{model} is not a single OpenRouter model id.")));
    }
    Ok((author, slug))
}

enum ProviderQuery<'a> {
    Model(&'a str, &'a str),
    Vendor(&'a str),
    AllProviders,
}

fn classify_provider_query(model: &str) -> Result<ProviderQuery<'_>> {
    let trimmed = model.trim();
    if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("openrouter:") {
        return Ok(ProviderQuery::AllProviders);
    }
    if let Ok((author, slug)) = parse_openrouter_slug(trimmed) {
        return Ok(ProviderQuery::Model(author, slug));
    }
    let without_provider = trimmed
        .get(..11)
        .filter(|prefix| prefix.eq_ignore_ascii_case("openrouter:"))
        .map_or(trimmed, |_| &trimmed[11..]);
    if let Some(vendor) = without_provider.strip_suffix("/*")
        && !vendor.is_empty()
        && !vendor.contains(['/', '*', '?', '#'])
    {
        return Ok(ProviderQuery::Vendor(vendor));
    }
    if without_provider.contains('*') {
        return Ok(ProviderQuery::AllProviders);
    }
    Err(DesktopError::BadRequest(format!(
        "{model} is not an OpenRouter model (expected openrouter:vendor/model or openrouter:vendor/*)."
    )))
}

async fn fetch_openrouter_endpoints(
    base_url: &str,
    model: &str,
) -> Result<Vec<OpenRouterEndpointView>> {
    let query = classify_provider_query(model)?;
    let client = beep_proto::https::client()
        .timeout(ENDPOINTS_TIMEOUT)
        .build()
        .map_err(|e| DesktopError::Other(anyhow::anyhow!("HTTP client error: {e}")))?;
    let base = base_url.trim_end_matches('/');

    match query {
        ProviderQuery::Model(author, slug) => model_endpoints(&client, base, author, slug)
            .await?
            .ok_or_else(|| {
                DesktopError::BadRequest(format!("OpenRouter has no model {author}/{slug}."))
            }),
        ProviderQuery::Vendor(vendor) => vendor_endpoints(&client, base, vendor).await,
        ProviderQuery::AllProviders => {
            let url = format!("{base}/providers");
            let resp = client.get(&url).send().await.map_err(|e| {
                DesktopError::Other(anyhow::anyhow!("OpenRouter providers request failed: {e}"))
            })?;
            let status = resp.status();
            if !status.is_success() {
                return Err(DesktopError::BadRequest(format!(
                    "OpenRouter returned {status} for providers list."
                )));
            }
            let parsed: ProvidersResponse = resp.json().await.map_err(|e| {
                DesktopError::Other(anyhow::anyhow!(
                    "Invalid OpenRouter providers response: {e}"
                ))
            })?;
            let mut items: Vec<OpenRouterEndpointView> = parsed
                .data
                .into_iter()
                .filter(|p| !p.slug.is_empty())
                .map(|p| OpenRouterEndpointView {
                    provider_name: if p.name.is_empty() {
                        p.slug.clone()
                    } else {
                        p.name
                    },
                    tag: p.slug,
                    quantization: None,
                    prompt_price: None,
                    completion_price: None,
                    cache_read_price: None,
                    status: None,
                })
                .collect();
            items.sort_by(|a, b| {
                a.provider_name
                    .to_ascii_lowercase()
                    .cmp(&b.provider_name.to_ascii_lowercase())
                    .then_with(|| a.tag.cmp(&b.tag))
            });
            Ok(items)
        }
    }
}

/// The endpoints of one model; `None` when OpenRouter does not have it.
async fn model_endpoints(
    client: &reqwest::Client,
    base: &str,
    author: &str,
    slug: &str,
) -> Result<Option<Vec<OpenRouterEndpointView>>> {
    let url = format!("{base}/models/{author}/{slug}/endpoints");
    let resp = client.get(&url).send().await.map_err(|e| {
        DesktopError::Other(anyhow::anyhow!("OpenRouter endpoints request failed: {e}"))
    })?;
    let status = resp.status();
    if status == reqwest::StatusCode::NOT_FOUND {
        return Ok(None);
    }
    if !status.is_success() {
        return Err(DesktopError::BadRequest(format!(
            "OpenRouter returned {status} for {author}/{slug}."
        )));
    }
    let parsed: EndpointsResponse = resp.json().await.map_err(|e| {
        DesktopError::Other(anyhow::anyhow!(
            "Invalid OpenRouter endpoints response: {e}"
        ))
    })?;

    Ok(Some(
        parsed
            .data
            .endpoints
            .into_iter()
            .map(|endpoint| OpenRouterEndpointView {
                tag: endpoint.tag,
                provider_name: endpoint.provider_name,
                quantization: endpoint.quantization,
                prompt_price: endpoint.pricing.prompt,
                completion_price: endpoint.pricing.completion,
                cache_read_price: endpoint.pricing.input_cache_read,
                status: endpoint.status,
            })
            .collect(),
    ))
}

/// Every provider that serves one of `vendor`'s models, each tag once. The
/// quantization, prices and status differ per model, so they are left out.
async fn vendor_endpoints(
    client: &reqwest::Client,
    base: &str,
    vendor: &str,
) -> Result<Vec<OpenRouterEndpointView>> {
    let failed = |e: reqwest::Error| {
        DesktopError::Other(anyhow::anyhow!("OpenRouter models request failed: {e}"))
    };
    let resp = client
        .get(format!("{base}/models"))
        .send()
        .await
        .and_then(reqwest::Response::error_for_status)
        .map_err(failed)?;
    let models: ModelsResponse = resp.json().await.map_err(failed)?;
    let requests: Vec<_> = models
        .data
        .iter()
        .filter_map(|model| model.id.split_once('/'))
        .filter(|(author, _)| author.eq_ignore_ascii_case(vendor))
        .map(|(author, slug)| model_endpoints(client, base, author, slug))
        .collect();

    // One failed model does not cost the list; it is an error only when
    // nothing else answered.
    let answers: Vec<_> = stream::iter(requests)
        .buffer_unordered(VENDOR_REQUESTS)
        .collect()
        .await;
    let mut found = Vec::new();
    let mut failure = None;
    for answer in answers {
        match answer {
            Ok(endpoints) => found.extend(endpoints.into_iter().flatten()),
            Err(error) => failure = Some(error),
        }
    }
    if found.is_empty()
        && let Some(failure) = failure
    {
        return Err(failure);
    }
    let by_tag: BTreeMap<String, String> = found
        .into_iter()
        .map(|endpoint| (endpoint.tag, endpoint.provider_name))
        .collect();

    Ok(by_tag
        .into_iter()
        .map(|(tag, provider_name)| OpenRouterEndpointView {
            tag,
            provider_name,
            quantization: None,
            prompt_price: None,
            completion_price: None,
            cache_read_price: None,
            status: None,
        })
        .collect())
}

#[cfg(test)]
#[path = "../tests/agents_flsh_settings.rs"]
mod tests;
