//! Mesh-wide Beep diagnostics (`beep_status`, `beep_logs`, `beep_metrics`, `beep_report`)
//! with secret redaction matching `beep-node`.

use crate::error::{CompanionError, Result};
use crate::types::{LogsQuery, MetricsQueryArgs, slug_name};
use beep_mesh::{Mesh, PeerClient};
use beep_proto::node::{logs::Query as WireLogQuery, metrics::Query as WireMetricsQuery};
use beep_report::{
    ASK_LIMIT, Answer, Period, SendError, Sender, Share, Target, collect, collect_within, draft,
    redact, send, server_url, zip,
};
use chrono::{DateTime, Duration as ChronoDuration, SecondsFormat, Utc};
use iroh::SecretKey;
use regex::RegexBuilder;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::{task::spawn_blocking, time::timeout};

const DEFAULT_MINUTES: u32 = 60;
const MAX_MINUTES: u32 = 7 * 24 * 60;
const DEFAULT_LINES: usize = 300;
const MAX_LINES: usize = 2000;

fn now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |now| i64::try_from(now.as_secs()).unwrap_or(i64::MAX))
}

async fn redact_text(text: String) -> Result<String> {
    spawn_blocking(move || redact(&text))
        .await
        .map_err(|err| CompanionError::Other(anyhow::anyhow!("redacting output failed: {err}")))?
        .map_err(|err| CompanionError::Other(anyhow::anyhow!("redacting output failed: {err}")))
}

fn report_targets(mesh: &Mesh) -> Vec<Target> {
    let mut targets: Vec<Target> = mesh
        .devices()
        .into_iter()
        .filter(|status| !mesh.is_observer(status.device.id))
        .map(|status| {
            let id = status.device.id;
            let client = if status.online {
                Ok(PeerClient::over(mesh.clone(), id))
            } else {
                Err("offline".to_owned())
            };
            Target {
                id,
                name: status.device.name,
                kind: status.device.kind,
                client,
            }
        })
        .collect();
    targets.sort_by(|a, b| (&a.name, &a.id).cmp(&(&b.name, &b.id)));
    targets
}

fn target_matches(target: &Target, wanted: &str) -> bool {
    let trimmed = wanted.trim();
    if target.name.eq_ignore_ascii_case(trimmed) || target.id.to_string() == trimmed {
        return true;
    }
    let slug = slug_name(trimmed);
    !slug.is_empty() && slug_name(&target.name) == slug
}

fn find_target(mesh: &Mesh, machine: Option<&str>) -> Result<Target> {
    let targets = report_targets(mesh);
    let wanted = machine.map(str::trim).unwrap_or_default();

    if wanted.is_empty() {
        if let Some(online) = targets.iter().position(|target| target.client.is_ok()) {
            return Ok(targets.into_iter().nth(online).expect("indexed target"));
        }
        return targets
            .into_iter()
            .next()
            .ok_or_else(|| CompanionError::MachineNotFound("no machines in mesh".into()));
    }

    if let Some(found) = targets
        .iter()
        .position(|target| target_matches(target, wanted))
    {
        return Ok(targets.into_iter().nth(found).expect("indexed target"));
    }

    let names: Vec<String> = targets.into_iter().map(|t| slug_name(&t.name)).collect();
    if names.is_empty() {
        Err(CompanionError::MachineNotFound(wanted.to_owned()))
    } else {
        Err(CompanionError::MachineNotFound(format!(
            "{wanted} (known machines: {})",
            names.join(", ")
        )))
    }
}

fn heading(share: &Share) -> String {
    let os = [share.os.as_str(), share.os_version.as_str()]
        .into_iter()
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    let mut about = vec![share.kind.to_string()];
    if !os.is_empty() {
        about.push(os);
    }
    if !share.version.is_empty() {
        about.push(format!("Beep {}", share.version));
    }
    format!(
        "## {} ({}): {}",
        share.name,
        about.join(", "),
        share.answer.label()
    )
}

pub(crate) async fn beep_status(mesh: &Mesh) -> Result<String> {
    let shares = collect_within(report_targets(mesh), now_secs(), 0).await;
    let mut text = String::new();
    for share in &shares {
        text.push_str(&heading(share));
        text.push('\n');
        text.push_str(share.status.trim_end());
        text.push_str("\n\n");
    }
    redact_text(text).await
}

struct QueryWindow {
    start: DateTime<Utc>,
    end: DateTime<Utc>,
}

impl QueryWindow {
    fn new(start: Option<&str>, end: Option<&str>, lookback: ChronoDuration) -> Result<Self> {
        let parse = |value: &str| -> Result<DateTime<Utc>> {
            let time = DateTime::parse_from_rfc3339(value).map_err(|_| {
                CompanionError::InvalidArgument(
                    "Use UTC RFC 3339 timestamps, for example 2026-01-02T03:04:05Z.".into(),
                )
            })?;
            if time.offset().local_minus_utc() != 0 {
                return Err(CompanionError::InvalidArgument(
                    "start and end must be in UTC (Z or +00:00).".into(),
                ));
            }
            Ok(time.with_timezone(&Utc))
        };
        let end = end.map(parse).transpose()?.unwrap_or_else(Utc::now);
        let start = match start.map(parse).transpose()? {
            Some(start) => start,
            None => end.checked_sub_signed(lookback).ok_or_else(|| {
                CompanionError::InvalidArgument(
                    "The metrics or logs lookback is outside the supported timestamp range.".into(),
                )
            })?,
        };
        if start >= end || end.signed_duration_since(start) > ChronoDuration::days(7) {
            return Err(CompanionError::InvalidArgument(
                "start must precede end by at most 7 days.".into(),
            ));
        }
        Ok(Self { start, end })
    }

    fn rfc3339(&self) -> (String, String) {
        (
            self.start.to_rfc3339_opts(SecondsFormat::Nanos, true),
            self.end.to_rfc3339_opts(SecondsFormat::Nanos, true),
        )
    }
}

fn validate_search(search: Option<&str>, regex: bool) -> Result<()> {
    if regex && search.is_none() {
        return Err(CompanionError::InvalidArgument(
            "regex requires search.".into(),
        ));
    }
    if let Some(search) = search {
        if search.len() > 4096 {
            return Err(CompanionError::InvalidArgument(
                "search must be at most 4096 bytes.".into(),
            ));
        }
        if regex {
            RegexBuilder::new(search)
                .size_limit(1024 * 1024)
                .build()
                .map_err(|err| CompanionError::InvalidArgument(format!("Invalid regex: {err}")))?;
        }
    }
    Ok(())
}

fn build_log_query(args: &LogsQuery) -> Result<Option<WireLogQuery>> {
    if args.offset.is_none()
        && args.search.is_none()
        && args.regex.is_none()
        && args.start.is_none()
        && args.end.is_none()
    {
        return Ok(None);
    }
    if args.start.is_some() && args.minutes.is_some() {
        return Err(CompanionError::InvalidArgument(
            "Use start or minutes, not both.".into(),
        ));
    }
    let minutes = args
        .minutes
        .unwrap_or(DEFAULT_MINUTES)
        .clamp(1, MAX_MINUTES);
    let lines = args.lines.unwrap_or(DEFAULT_LINES).clamp(1, MAX_LINES);
    let window = QueryWindow::new(
        args.start.as_deref(),
        args.end.as_deref(),
        ChronoDuration::minutes(i64::from(minutes)),
    )?;
    let offset = args.offset.unwrap_or(0);
    if offset > 100_000 {
        return Err(CompanionError::InvalidArgument(
            "offset must be at most 100000.".into(),
        ));
    }
    validate_search(args.search.as_deref(), args.regex.unwrap_or(false))?;
    let (start, end) = window.rfc3339();

    Ok(Some(WireLogQuery {
        start,
        end,
        search: args.search.clone(),
        regex: args.regex.unwrap_or(false),
        lines: lines as u32,
        offset,
        allow_untimed: args.start.is_none() && args.end.is_none(),
    }))
}

pub(crate) async fn beep_logs(mesh: &Mesh, args: LogsQuery) -> Result<String> {
    let query = build_log_query(&args)?;
    let minutes = args
        .minutes
        .unwrap_or(DEFAULT_MINUTES)
        .clamp(1, MAX_MINUTES);
    let lines = args.lines.unwrap_or(DEFAULT_LINES).clamp(1, MAX_LINES);
    let target = find_target(mesh, args.machine.as_deref())?;

    let raw = if let Some(query) = query {
        use beep_proto::node::logs::{QUERY_PROTOCOL, Reply};
        let client = target
            .client
            .map_err(|_| CompanionError::MachineOffline(target.name.clone()))?;
        let reply = timeout(ASK_LIMIT, client.call::<_, Reply>(QUERY_PROTOCOL, &query))
            .await
            .map_err(|_| CompanionError::Timeout(format!("log query on {}", target.name)))?
            .map_err(|err| {
                CompanionError::NodeRefused(format!(
                    "Log query failed on {}: {err:#}. Requires log-query/1.",
                    target.name
                ))
            })?;
        match reply {
            Reply::Log { text } => format!(
                "{}'s Beep log, {} matching lines, offset {}, UTC [{}, {}):\n{text}",
                target.name,
                text.lines().count(),
                query.offset,
                query.start,
                query.end
            ),
            Reply::Failed { reason } => return Err(CompanionError::NodeRefused(reason)),
            _ => {
                return Err(CompanionError::Other(anyhow::anyhow!(
                    "unknown log query reply from {}",
                    target.name
                )));
            }
        }
    } else {
        let since = now_secs() - i64::from(minutes) * 60;
        let Some(share) = collect(vec![target], since).await.pop() else {
            return Err(CompanionError::NodeRefused(
                "The machine gave nothing.".into(),
            ));
        };
        let note = match &share.answer {
            Answer::Answered => format!("the past {minutes} minutes"),
            Answer::OlderNode => "an older node: its latest lines, whatever their time".to_owned(),
            Answer::Offline { .. } => return Err(CompanionError::MachineOffline(share.name)),
            other => {
                return Err(CompanionError::NodeRefused(format!(
                    "{}: {}",
                    share.name,
                    other.label()
                )));
            }
        };
        let all: Vec<&str> = share.log.lines().collect();
        let kept = &all[all.len().saturating_sub(lines)..];
        if kept.is_empty() {
            format!("{}'s Beep log has nothing from {note}.", share.name)
        } else {
            format!(
                "{}'s Beep log, {} lines of {note}:\n{}\n",
                share.name,
                kept.len(),
                kept.join("\n")
            )
        }
    };

    redact_text(raw).await
}

fn build_metrics_query(
    args: &MetricsQueryArgs,
    duration: Duration,
) -> Result<Option<WireMetricsQuery>> {
    if args.start.is_none()
        && args.end.is_none()
        && args.search.is_none()
        && args.regex.is_none()
        && args.limit.is_none()
        && args.offset.is_none()
    {
        return Ok(None);
    }
    if args.start.is_some() && args.period.is_some() {
        return Err(CompanionError::InvalidArgument(
            "Use start or period, not both.".into(),
        ));
    }
    let lookback = ChronoDuration::from_std(duration)
        .map_err(|err| CompanionError::InvalidArgument(err.to_string()))?;
    let window = QueryWindow::new(args.start.as_deref(), args.end.as_deref(), lookback)?;
    if window.start.timestamp() < 0 {
        return Err(CompanionError::InvalidArgument(
            "start must be on or after 1970.".into(),
        ));
    }
    validate_search(args.search.as_deref(), args.regex.unwrap_or(false))?;
    let limit = args.limit.unwrap_or(200);
    let offset = args.offset.unwrap_or(0);
    if !(1..=2048).contains(&limit) || offset > 2048 {
        return Err(CompanionError::InvalidArgument(
            "limit must be between 1 and 2048, and offset at most 2048.".into(),
        ));
    }
    let (start, end) = window.rfc3339();

    Ok(Some(WireMetricsQuery {
        start,
        end,
        search: args.search.clone(),
        regex: args.regex.unwrap_or(false),
        limit,
        offset,
    }))
}

pub(crate) async fn beep_metrics(mesh: &Mesh, args: MetricsQueryArgs) -> Result<String> {
    use beep_proto::node::metrics::{MAX_PERIOD, PROTOCOL, QUERY_PROTOCOL, Reply, Request};

    let period = args.period.as_deref().unwrap_or("1h");
    let duration = humantime::parse_duration(period).map_err(|err| {
        CompanionError::InvalidArgument(format!(
            "Invalid metrics period {period:?}. Use a duration such as 15m, 1h or 1d: {err}"
        ))
    })?;
    if duration < Duration::from_secs(1) || duration > Duration::from_secs(MAX_PERIOD) {
        return Err(CompanionError::InvalidArgument(
            "The metrics period must be between 1s and 7d.".into(),
        ));
    }

    let query = build_metrics_query(&args, duration)?;
    let target = find_target(mesh, args.machine.as_deref())?;
    let client = target
        .client
        .map_err(|_| CompanionError::MachineOffline(target.name.clone()))?;
    let until = u64::try_from(now_secs()).unwrap_or(0);
    let request = Request {
        since: until.saturating_sub(duration.as_secs()),
        until,
    };
    let protocol = if query.is_some() {
        QUERY_PROTOCOL
    } else {
        PROTOCOL
    };
    let reply = timeout(Duration::from_secs(30), async {
        match &query {
            Some(q) => client.call::<_, Reply>(protocol, q).await,
            None => client.call::<_, Reply>(protocol, &request).await,
        }
    })
    .await
    .map_err(|_| CompanionError::Timeout(format!("metrics on {}", target.name)))?
    .map_err(|err| {
        CompanionError::NodeRefused(format!(
            "{}: {err:#}. Metrics collection requires {protocol}.",
            target.name
        ))
    })?;

    let window = query.as_ref().map_or_else(
        || period.to_owned(),
        |q| format!("UTC [{}, {})", q.start, q.end),
    );
    let raw = match reply {
        Reply::Summary { text } => {
            format!(
                "{}'s Beep metrics, requested {window}:\n{text}",
                target.name
            )
        }
        Reply::Failed { reason } => {
            return Err(CompanionError::NodeRefused(format!(
                "{}: {reason}",
                target.name
            )));
        }
    };

    redact_text(raw).await
}

pub(crate) async fn beep_report(
    mesh: &Mesh,
    key: &SecretKey,
    description: &str,
    period: Option<&str>,
) -> Result<String> {
    let description = description.trim().to_owned();
    if description.is_empty() {
        return Err(CompanionError::InvalidArgument(
            "description must not be empty".into(),
        ));
    }
    let period = match period.map(str::trim) {
        None | Some("") => Period::Today,
        Some(raw) => raw.parse::<Period>().map_err(|_| {
            CompanionError::InvalidArgument(format!(
                "period must be hour, today or day, not {raw:?}"
            ))
        })?,
    };

    let since = period.since_now();
    let shares = collect(report_targets(mesh), since).await;
    let sender = Sender {
        id: key.public(),
        mesh: Some(mesh.id()),
        app: "companion",
        app_version: env!("CARGO_PKG_VERSION").to_owned(),
    };

    let (body, answers) = spawn_blocking(move || {
        let drafted = draft(&description, period, since, sender, shares)?;
        let answers: Vec<String> = drafted
            .manifest
            .machines
            .iter()
            .map(|machine| format!("{} {}", machine.name, machine.answer.label()))
            .collect();
        zip(&drafted).map(|bytes| (bytes, answers))
    })
    .await
    .map_err(|err| CompanionError::Other(anyhow::anyhow!("building report failed: {err}")))?
    .map_err(|err| CompanionError::Other(anyhow::anyhow!("building report failed: {err}")))?;

    let url = server_url()
        .map_err(|err| CompanionError::Other(anyhow::anyhow!("report server url: {err}")))?;
    let receipt = send(&url, body, key).await.map_err(|err| match err {
        SendError::Refused(words) => CompanionError::NodeRefused(format!("Not sent: {words}")),
        other => CompanionError::Other(anyhow::anyhow!("Not sent: {other}")),
    })?;

    Ok(format!(
        "Sent. Reference: {}\nMachines: {}.",
        receipt.reference,
        answers.join(", ")
    ))
}
