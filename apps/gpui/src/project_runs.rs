//! A project's GitHub and Forgejo Actions runs: running and finished lists, state filters,
//! expandable job steps, and failed job log tails.

use crate::{
    icons::{self, UiGlyph},
    project_skills::PanelEvent,
    theme::{BeepPalette, RADIUS_SM, RADIUS_XS, chrome_font, mono_font, sans_font},
};
use anyhow::anyhow;
use beep_controller::{ControllerHandle, HostedRun, HostedRuns, ProjectRunDetail, RunState};
use gpui_kit::component::{
    Disableable as _, Sizable as _,
    button::{Button, ButtonVariants as _},
    scroll::ScrollableElement as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    Context, EventEmitter, FontWeight, Hsla, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, SharedString, StatefulInteractiveElement as _, Styled as _, Window,
    div, px,
};
use std::collections::HashMap;
use std::time::{Duration, SystemTime};

#[derive(Clone)]
enum DetailLoad {
    Loading,
    Ready(Box<ProjectRunDetail>),
    Failed(String),
}

pub(crate) struct ProjectRunsView {
    controller: ControllerHandle,
    project: String,
    loading: bool,
    runs: Option<HostedRuns>,
    error: Option<String>,
    filter_state: Option<RunState>,
    expanded: Option<(String, u64)>,
    details: HashMap<(String, u64), DetailLoad>,
}

impl EventEmitter<PanelEvent> for ProjectRunsView {}

fn state_label(state: RunState) -> &'static str {
    match state {
        RunState::Queued {} => "Queued",
        RunState::Waiting {} => "Waiting",
        RunState::Running {} => "Running",
        RunState::Passed {} => "Passed",
        RunState::Failed {} => "Failed",
        RunState::Cancelled {} => "Cancelled",
        RunState::Skipped {} => "Skipped",
        RunState::Unknown {} => "Unknown",
    }
}

fn state_color(state: RunState, palette: &BeepPalette) -> Hsla {
    match state {
        RunState::Passed {} => palette.ok,
        RunState::Failed {} => palette.err,
        RunState::Running {} | RunState::Queued {} | RunState::Waiting {} => palette.accent,
        RunState::Cancelled {} | RunState::Skipped {} | RunState::Unknown {} => palette.dim,
    }
}

fn format_span(started: Option<SystemTime>, finished: Option<SystemTime>) -> String {
    let (Some(start), Some(end)) = (started, finished) else {
        return String::new();
    };
    let secs = end
        .duration_since(start)
        .unwrap_or(Duration::ZERO)
        .as_secs();
    if secs < 60 {
        format!("{secs}s")
    } else if secs < 3_600 {
        format!("{}m {}s", secs / 60, secs % 60)
    } else {
        format!("{}h {:02}m", secs / 3_600, (secs % 3_600) / 60)
    }
}

impl ProjectRunsView {
    pub(crate) fn new(
        controller: ControllerHandle,
        project: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut view = Self {
            controller,
            project,
            loading: false,
            runs: None,
            error: None,
            filter_state: None,
            expanded: None,
            details: HashMap::new(),
        };
        view.refresh(window, cx);
        view
    }

    fn refresh(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.loading {
            return;
        }
        self.loading = true;
        self.error = None;
        let rx = self.controller.project_runs(self.project.clone());
        cx.notify();
        cx.spawn_in(window, async move |weak, cx| {
            let result = rx
                .await
                .unwrap_or_else(|_| Err(anyhow!("Could not read workflow runs.")));
            let _ = weak.update(cx, |this, cx| {
                this.loading = false;
                match result {
                    Ok(runs) => this.runs = Some(runs),
                    Err(err) => this.error = Some(err.to_string()),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn toggle_run(&mut self, host: String, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let key = (host.clone(), id);
        if self.expanded.as_ref() == Some(&key) {
            self.expanded = None;
            cx.notify();
            return;
        }
        self.expanded = Some(key.clone());
        if !matches!(
            self.details.get(&key),
            Some(DetailLoad::Ready(_) | DetailLoad::Loading)
        ) {
            self.details.insert(key.clone(), DetailLoad::Loading);
            let host_arg = (!host.is_empty()).then_some(host);
            let rx = self
                .controller
                .project_run_detail(self.project.clone(), host_arg, id);
            cx.spawn_in(window, async move |weak, cx| {
                let result = rx
                    .await
                    .unwrap_or_else(|_| Err(anyhow!("Could not read run details.")));
                let _ = weak.update(cx, |this, cx| {
                    let load = match result {
                        Ok(detail) => DetailLoad::Ready(Box::new(detail)),
                        Err(err) => DetailLoad::Failed(err.to_string()),
                    };
                    this.details.insert(key, load);
                    cx.notify();
                });
            })
            .detach();
        }
        cx.notify();
    }

    fn render_run_row(
        &self,
        hosted: &HostedRun,
        multi_host: bool,
        palette: &BeepPalette,
        cx: &mut Context<Self>,
    ) -> gpui_kit::Div {
        let run = &hosted.run;
        let key = (hosted.host.clone(), run.id);
        let is_open = self.expanded.as_ref() == Some(&key);
        let color = state_color(run.state, palette);
        let host_for_click = hosted.host.clone();
        let run_id = run.id;
        let url = run.url.clone();
        let span = if run.state.going() {
            String::new()
        } else {
            format_span(run.started_at, run.finished_at)
        };

        let mut meta_parts: Vec<String> = Vec::new();
        if multi_host && !hosted.host.is_empty() {
            meta_parts.push(hosted.host.clone());
        }
        if !run.branch.is_empty() {
            meta_parts.push(run.branch.clone());
        }
        if !run.event.is_empty() {
            meta_parts.push(run.event.clone());
        }
        if !run.actor.is_empty() {
            meta_parts.push(run.actor.clone());
        }
        if !span.is_empty() {
            meta_parts.push(span);
        }

        let head = div()
            .id(SharedString::from(format!(
                "run-row-{}-{}",
                hosted.host, run.id
            )))
            .w_full()
            .px(px(10.0))
            .py(px(7.0))
            .rounded(px(RADIUS_SM))
            .cursor_pointer()
            .hover({
                let hover = palette.hover;
                move |s| s.bg(hover)
            })
            .on_click(cx.listener(move |this, _, window, cx| {
                this.toggle_run(host_for_click.clone(), run_id, window, cx);
            }))
            .flex()
            .items_center()
            .justify_between()
            .gap(px(8.0))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(div().size(px(8.0)).rounded_full().flex_shrink_0().bg(color))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(1.0))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(6.0))
                                    .min_w_0()
                                    .child(
                                        div()
                                            .flex_shrink_0()
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_size(px(12.5))
                                            .text_color(palette.fg)
                                            .child(format!("{} #{}", run.workflow, run.number)),
                                    )
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .truncate()
                                            .text_size(px(12.5))
                                            .text_color(palette.muted)
                                            .child(run.title.clone()),
                                    ),
                            )
                            .child(
                                div()
                                    .font_family(chrome_font())
                                    .text_size(px(11.0))
                                    .text_color(palette.dim)
                                    .truncate()
                                    .child(meta_parts.join(" · ")),
                            ),
                    ),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .child(
                        div()
                            .font_family(chrome_font())
                            .text_size(px(11.0))
                            .text_color(color)
                            .child(state_label(run.state)),
                    )
                    .when(!url.is_empty(), |row| {
                        let open_url = url.clone();
                        row.child(
                            Button::new(SharedString::from(format!(
                                "run-open-{}-{}",
                                hosted.host, run.id
                            )))
                            .outline()
                            .xsmall()
                            .label("Open")
                            .on_click(move |_, _, cx| {
                                cx.stop_propagation();
                                cx.open_url(&open_url);
                            }),
                        )
                    })
                    .child(icons::render_glyph(
                        if is_open {
                            UiGlyph::ChevronDown
                        } else {
                            UiGlyph::ChevronRight
                        },
                        11.0,
                        palette.dim,
                    )),
            );

        let mut card = div()
            .w_full()
            .rounded(px(RADIUS_SM))
            .border_1()
            .border_color(palette.border)
            .flex()
            .flex_col()
            .child(head);

        if is_open {
            let detail_box = match self.details.get(&key) {
                None | Some(DetailLoad::Loading) => div()
                    .px(px(12.0))
                    .pb(px(10.0))
                    .text_size(px(12.0))
                    .text_color(palette.muted)
                    .child("Reading jobs…"),
                Some(DetailLoad::Failed(err)) => div()
                    .px(px(12.0))
                    .pb(px(10.0))
                    .text_size(px(12.0))
                    .text_color(palette.err)
                    .child(err.clone()),
                Some(DetailLoad::Ready(detail)) => {
                    let mut body = div()
                        .px(px(12.0))
                        .pb(px(10.0))
                        .pt(px(4.0))
                        .border_t_1()
                        .border_color(palette.border)
                        .flex()
                        .flex_col()
                        .gap(px(6.0));
                    if let Some(err) = &detail.error {
                        body = body.child(
                            div()
                                .text_size(px(12.0))
                                .text_color(palette.err)
                                .child(err.clone()),
                        );
                    }
                    if detail.jobs.is_empty() {
                        body = body.child(
                            div()
                                .text_size(px(12.0))
                                .text_color(palette.muted)
                                .child("The host gives no jobs for this run."),
                        );
                    } else {
                        for job in &detail.jobs {
                            let jcolor = state_color(job.state, palette);
                            let jspan = format_span(job.started_at, job.finished_at);
                            body = body.child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap(px(8.0))
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(px(6.0))
                                            .min_w_0()
                                            .child(
                                                div()
                                                    .size(px(6.5))
                                                    .rounded_full()
                                                    .flex_shrink_0()
                                                    .bg(jcolor),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(12.0))
                                                    .text_color(
                                                        if job.state == (RunState::Failed {}) {
                                                            palette.err
                                                        } else {
                                                            palette.fg
                                                        },
                                                    )
                                                    .truncate()
                                                    .child(job.name.clone()),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .font_family(chrome_font())
                                            .text_size(px(11.0))
                                            .text_color(palette.dim)
                                            .child(if jspan.is_empty() {
                                                state_label(job.state).to_owned()
                                            } else {
                                                format!("{}, {jspan}", state_label(job.state))
                                            }),
                                    ),
                            );
                        }
                    }

                    if let Some(log) = &detail.log {
                        let heading = match &log.step {
                            Some(step) => format!("End of log: {}, {step}", log.job),
                            None => format!("End of log: {}", log.job),
                        };
                        body = body.child(
                            div()
                                .mt(px(4.0))
                                .rounded(px(RADIUS_XS))
                                .border_1()
                                .border_color(palette.border)
                                .bg(palette.bg_surface)
                                .p(px(8.0))
                                .flex()
                                .flex_col()
                                .gap(px(4.0))
                                .child(
                                    div()
                                        .font_family(chrome_font())
                                        .text_size(px(10.5))
                                        .text_color(palette.muted)
                                        .child(heading),
                                )
                                .child(
                                    div()
                                        .font_family(mono_font())
                                        .text_size(px(11.0))
                                        .line_height(px(16.0))
                                        .text_color(palette.fg)
                                        .child(log.text.clone()),
                                ),
                        );
                    }
                    body
                }
            };
            card = card.child(detail_box);
        }

        card
    }
}

impl Render for ProjectRunsView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = BeepPalette::current(cx);
        let top = div()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(8.0))
            .child(
                div()
                    .font_family(sans_font())
                    .text_size(px(12.5))
                    .text_color(palette.muted)
                    .child(match &self.runs {
                        Some(data) => format!("{} runs", data.runs.len()),
                        None if self.loading => "Reading workflow runs…".to_owned(),
                        None => String::new(),
                    }),
            )
            .child(
                Button::new("project-runs-refresh")
                    .ghost()
                    .xsmall()
                    .label(if self.loading {
                        "Refreshing…"
                    } else {
                        "Refresh"
                    })
                    .disabled(self.loading)
                    .on_click(cx.listener(|this, _, window, cx| this.refresh(window, cx))),
            );

        let mut content = div()
            .flex()
            .flex_col()
            .gap(px(10.0))
            .font_family(sans_font())
            .text_size(px(13.0))
            .text_color(palette.fg)
            .child(top);

        if let Some(err) = self
            .error
            .as_deref()
            .or_else(|| self.runs.as_ref().and_then(|r| r.error.as_deref()))
        {
            content = content.child(
                div()
                    .text_size(px(12.0))
                    .text_color(palette.err)
                    .child(err.to_owned()),
            );
        }

        if let Some(data) = &self.runs {
            if data.runs.is_empty() && !self.loading {
                content = content.child(
                    div()
                        .py(px(16.0))
                        .text_size(px(12.5))
                        .text_color(palette.muted)
                        .child("No workflow runs yet."),
                );
            } else {
                let multi_host = data.hosts.len() > 1;
                let running: Vec<HostedRun> = data
                    .runs
                    .iter()
                    .filter(|r| r.run.state.going())
                    .cloned()
                    .collect();
                let finished: Vec<HostedRun> = data
                    .runs
                    .iter()
                    .filter(|r| !r.run.state.going())
                    .cloned()
                    .collect();

                if !running.is_empty() {
                    let mut section = div().flex().flex_col().gap(px(6.0)).child(
                        div()
                            .font_family(chrome_font())
                            .text_size(px(11.0))
                            .text_color(palette.muted)
                            .child(format!("Running ({})", running.len())),
                    );
                    for hosted in &running {
                        section =
                            section.child(self.render_run_row(hosted, multi_host, &palette, cx));
                    }
                    content = content.child(section);
                }

                let mut states: Vec<RunState> = Vec::new();
                for hosted in &finished {
                    if !states.contains(&hosted.run.state) {
                        states.push(hosted.run.state);
                    }
                }
                let active_filter = self.filter_state.filter(|s| states.contains(s));
                let mut fin_section = div().flex().flex_col().gap(px(6.0)).child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(8.0))
                        .child(
                            div()
                                .font_family(chrome_font())
                                .text_size(px(11.0))
                                .text_color(palette.muted)
                                .child(format!("Finished ({})", finished.len())),
                        )
                        .when(states.len() > 1, |row| {
                            let mut pills = div().flex().items_center().gap(px(4.0));
                            for state in states {
                                let selected = active_filter == Some(state);
                                let next = if selected { None } else { Some(state) };
                                pills = pills.child(
                                    Button::new(SharedString::from(format!(
                                        "runs-filter-{}",
                                        state_label(state)
                                    )))
                                    .xsmall()
                                    .when(selected, |b| b.primary())
                                    .when(!selected, |b| b.ghost())
                                    .label(state_label(state))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.filter_state = next;
                                        cx.notify();
                                    })),
                                );
                            }
                            row.child(pills)
                        }),
                );

                for hosted in finished
                    .iter()
                    .filter(|r| active_filter.is_none_or(|s| r.run.state == s))
                {
                    fin_section =
                        fin_section.child(self.render_run_row(hosted, multi_host, &palette, cx));
                }
                content = content.child(fin_section);
            }
        }

        div()
            .id("project-runs-scroll")
            .size_full()
            .overflow_y_scrollbar()
            .child(content)
    }
}
