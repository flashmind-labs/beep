//! A project's routines: one line per routine of its chats, with Cancel.

use crate::{
    icons,
    project_skills::PanelEvent,
    theme::{BeepPalette, RADIUS_SM, chrome_font, sans_font},
};
use beep_controller::{ControllerHandle, ProjectRoutine, RoutineView};
use chrono::{DateTime, Local, TimeZone as _};
use gpui_kit::component::{
    Disableable as _,
    button::{Button, ButtonVariants as _},
    scroll::ScrollableElement as _,
};
use gpui_kit::{
    Context, EventEmitter, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    Render, SharedString, StatefulInteractiveElement as _, Styled as _, Task, Window, div, px,
};
use std::collections::{BTreeMap, HashSet};

pub(crate) struct ProjectRoutinesView {
    controller: ControllerHandle,
    project: Option<String>,
    pushed: BTreeMap<String, Vec<RoutineView>>,
    cancelling: HashSet<String>,
    error: String,
    _follow: Task<()>,
}

impl EventEmitter<PanelEvent> for ProjectRoutinesView {}

/// When a routine runs next: `14:00` today, else `Mon 09:00`.
fn next_label(next: u64, now: DateTime<Local>) -> String {
    let at = i64::try_from(next)
        .ok()
        .and_then(|next| Local.timestamp_opt(next, 0).single());
    match at {
        Some(at) if at.date_naive() == now.date_naive() => at.format("%H:%M").to_string(),
        Some(at) => at.format("%a %H:%M").to_string(),
        None => String::new(),
    }
}

/// Where a subagent routine runs: empty for in-chat.
fn subagent_label(routine: &RoutineView) -> String {
    if !routine.subagent {
        return String::new();
    }
    let target: Vec<&str> = [
        routine.harness.as_deref(),
        routine.model.as_ref().map(|model| model.as_ref()),
    ]
    .into_iter()
    .flatten()
    .filter(|part| !part.is_empty())
    .collect();

    if target.is_empty() {
        " · subagent".to_owned()
    } else {
        format!(" · subagent ({})", target.join(" / "))
    }
}

impl ProjectRoutinesView {
    /// `project` is the id of the project whose chats' routines show, or `None` for all projects.
    pub(crate) fn new(
        controller: ControllerHandle,
        project: Option<String>,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut watch = controller.watch_routines();
        let follow = cx.spawn(async move |weak, cx| {
            while let Some((machine, routines)) = watch.pushes.recv().await {
                let heard = weak.update(cx, |this, cx| {
                    this.pushed.insert(machine, routines);
                    cx.notify();
                });
                if heard.is_err() {
                    break;
                }
            }
        });

        Self {
            controller,
            project,
            pushed: BTreeMap::new(),
            cancelling: HashSet::new(),
            error: String::new(),
            _follow: follow,
        }
    }

    fn cancel(&mut self, row: &ProjectRoutine, cx: &mut Context<Self>) {
        let id = row.routine.id.clone();
        let key = id.to_string();
        self.cancelling.insert(key.clone());
        self.error.clear();
        let cancelled =
            self.controller
                .cancel_routine(&row.machine_id, row.routine.session.clone(), id);
        cx.notify();
        cx.spawn(async move |weak, cx| {
            let result = cancelled
                .await
                .unwrap_or_else(|_| Err(anyhow::anyhow!("Cancel interrupted")));
            let _ = weak.update(cx, |this, cx| {
                this.cancelling.remove(&key);
                if let Err(error) = result {
                    this.error = error.to_string();
                }
                cx.notify();
            });
        })
        .detach();
    }
}

impl Render for ProjectRoutinesView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = BeepPalette::current(cx);
        let rows = match &self.project {
            Some(project) => self.controller.project_routines(project, &self.pushed),
            None => self.controller.all_routines(&self.pushed),
        };
        let root = div()
            .id("project-routines")
            .max_h(px(420.0))
            .flex()
            .flex_col()
            .gap(px(6.0))
            .font_family(sans_font())
            .text_size(px(13.0))
            .text_color(palette.fg)
            .overflow_y_scrollbar();
        if rows.is_empty() {
            let empty = if self.project.is_some() {
                "No routines in this project's chats."
            } else {
                "No routines scheduled across your machines."
            };
            return root.child(div().text_color(palette.muted).child(empty));
        }

        let now = Local::now();
        let hover = palette.bg_hover;
        let mut root = root;
        for row in rows {
            let routine = &row.routine;
            let sub = format!(
                "{}{} · {} · next {}",
                routine.schedule,
                subagent_label(routine),
                row.machine_name,
                next_label(routine.next, now)
            );
            let title = row.chat_title.clone().unwrap_or("Untitled chat".to_owned());
            let busy = self.cancelling.contains(routine.id.as_ref());
            let (machine, session) = (row.machine_id.clone(), routine.session.to_string());
            let cancel = row.clone();

            root = root.child(
                div()
                    .id(SharedString::from(format!(
                        "routine-{}-{}",
                        row.machine_id, routine.id
                    )))
                    .p(px(8.0))
                    .rounded(px(RADIUS_SM))
                    .cursor_pointer()
                    .hover(move |s| s.bg(hover))
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .on_click(cx.listener(move |_, _, _, cx| {
                        cx.emit(PanelEvent::OpenSession {
                            machine: machine.clone(),
                            session: session.clone(),
                        });
                    }))
                    .child(icons::render_harness_icon_sized(
                        &routine.agent,
                        15.0,
                        &palette,
                    ))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .truncate()
                                    .font_weight(FontWeight::MEDIUM)
                                    .child(SharedString::from(title)),
                            )
                            .child(
                                div()
                                    .font_family(chrome_font())
                                    .text_size(px(11.5))
                                    .text_color(palette.muted)
                                    .child(SharedString::from(sub)),
                            )
                            .child(
                                div()
                                    .truncate()
                                    .text_size(px(12.0))
                                    .text_color(palette.muted)
                                    .child(SharedString::from(routine.prompt.clone())),
                            ),
                    )
                    .child(
                        Button::new(SharedString::from(format!("cancel-{}", routine.id)))
                            .ghost()
                            .label("Cancel")
                            .disabled(busy)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                this.cancel(&cancel, cx);
                            })),
                    ),
            );
        }
        if !self.error.is_empty() {
            root = root.child(
                div()
                    .text_color(palette.err)
                    .child(SharedString::from(self.error.clone())),
            );
        }

        root
    }
}

#[cfg(test)]
#[path = "tests/project_routines.rs"]
mod tests;
