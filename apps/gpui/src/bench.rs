//! Headless micro-benchmark runner (`beep-gpui --bench`) that requires no display server.

use std::fmt::Write as _;
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::Result;
use beep_controller::diff::parse_unified_diff;
use beep_controller::state::ToolStep;
use beep_controller::{AppController, AppPaths, ChatEntry, ChatEntryKind, NullSink};

/// Target line count for synthetic transcript and diff benchmarks.
pub const BENCH_LINE_COUNT: usize = 2_000;

/// Measurements captured by a headless benchmark run.
#[derive(Debug, Clone)]
pub struct BenchReport {
    pub preview_boot: Duration,
    pub preview_sessions: usize,
    pub transcript_build: Duration,
    pub transcript_entries: usize,
    pub diff_parse: Duration,
    pub diff_files: usize,
    pub diff_lines: usize,
}

/// Runs the headless benchmarks, prints a compact summary table to stdout, and returns metrics.
pub fn run() -> Result<BenchReport> {
    let report = measure()?;
    print_summary(&report);
    Ok(report)
}

/// Executes the headless benchmark timings without printing.
pub fn measure() -> Result<BenchReport> {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()?;

    let bench_dir = std::env::temp_dir().join(format!(
        "beep-gpui-bench-{}-{}",
        std::process::id(),
        Instant::now().elapsed().as_nanos()
    ));
    let paths = AppPaths::new(bench_dir.clone())?;

    let boot_start = Instant::now();
    let controller =
        AppController::start_offline_preview(paths, Arc::new(NullSink), rt.handle().clone())?;
    let sessions = controller.sessions();
    let _projects = controller.projects();
    let _open = controller.open_session();
    let preview_boot = boot_start.elapsed();
    drop(controller);
    let _ = std::fs::remove_dir_all(&bench_dir);

    let transcript_start = Instant::now();
    let transcript = generate_transcript(BENCH_LINE_COUNT);
    let transcript_build = transcript_start.elapsed();

    let raw_diff = generate_unified_diff(BENCH_LINE_COUNT);
    let diff_start = Instant::now();
    let parsed_diff = parse_unified_diff(&raw_diff, Some("bench/diff-2000".to_owned()));
    let diff_parse = diff_start.elapsed();

    let diff_lines = parsed_diff.files.iter().map(|f| f.lines.len()).sum();

    Ok(BenchReport {
        preview_boot,
        preview_sessions: sessions.len(),
        transcript_build,
        transcript_entries: transcript.len(),
        diff_parse,
        diff_files: parsed_diff.files.len(),
        diff_lines,
    })
}

fn generate_transcript(total_lines: usize) -> Vec<ChatEntry> {
    let lines_per_entry = 4;
    let entry_count = total_lines / lines_per_entry;
    let mut entries = Vec::with_capacity(entry_count);

    for i in 0..entry_count {
        let kind = if i % 2 == 0 {
            ChatEntryKind::User
        } else {
            ChatEntryKind::Assistant {
                agent: "claude".to_owned(),
                model: Some("claude-sonnet-4-6".to_owned()),
                tools: vec![ToolStep {
                    id: format!("tool-{i}"),
                    label: "Read file".to_owned(),
                    detail: Some(format!("src/module_{}.rs", i % 12)),
                    running: false,
                    failed: false,
                    started_at_secs: None,
                }],
            }
        };

        let markdown = format!(
            "Turn {i}: verifying native rendering pipeline.\n\
             - Checked layout bounds and scrollbar state.\n\
             - Validated `AppController` snapshot reads.\n\
             - Confirmed zero-polling idle wakeups."
        );

        entries.push(ChatEntry {
            id: format!("bench-entry-{i}"),
            kind,
            markdown,
            timestamp_label: Some("12:00".to_owned()),
        });
    }

    entries
}

fn generate_unified_diff(total_lines: usize) -> String {
    let files = 10;
    let lines_per_file = total_lines / files;
    let mut out = String::with_capacity(total_lines * 48);

    for file_idx in 0..files {
        let _ = writeln!(
            out,
            "diff --git a/src/file_{file_idx}.rs b/src/file_{file_idx}.rs\n\
             index 1111111..2222222 100644\n\
             --- a/src/file_{file_idx}.rs\n\
             +++ b/src/file_{file_idx}.rs\n\
             @@ -1,{lines_per_file} +1,{lines_per_file} @@"
        );

        for line_idx in 0..lines_per_file {
            let prefix = match line_idx % 4 {
                0 => '+',
                1 => '-',
                _ => ' ',
            };
            let _ = writeln!(
                out,
                "{prefix}let value_{line_idx} = compute_step({file_idx}, {line_idx});"
            );
        }
    }

    out
}

fn print_summary(report: &BenchReport) {
    println!("beep-gpui headless benchmark");
    println!("----------------------------");
    println!(
        "{:<34} {:>10.3} ms  ({} sessions)",
        "offline_preview boot -> snapshot",
        ms(report.preview_boot),
        report.preview_sessions
    );
    println!(
        "{:<34} {:>10.3} ms  ({} entries / {} lines)",
        "generate 2,000-line transcript",
        ms(report.transcript_build),
        report.transcript_entries,
        BENCH_LINE_COUNT
    );
    println!(
        "{:<34} {:>10.3} ms  ({} files, {} diff lines)",
        "parse 2,000-line unified diff",
        ms(report.diff_parse),
        report.diff_files,
        report.diff_lines
    );
}

fn ms(duration: Duration) -> f64 {
    duration.as_secs_f64() * 1_000.0
}

#[cfg(test)]
mod tests {
    use super::{BENCH_LINE_COUNT, measure};

    #[test]
    fn headless_benchmark_completes_with_expected_counts() {
        let report = measure().expect("headless benchmark should succeed");
        assert!(report.preview_sessions >= 1);
        assert_eq!(report.transcript_entries, BENCH_LINE_COUNT / 4);
        assert_eq!(report.diff_files, 10);
        assert!(report.diff_lines >= BENCH_LINE_COUNT);
    }
}
