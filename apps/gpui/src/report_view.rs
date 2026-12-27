use crate::theme::BeepPalette;
use beep_controller::{ControllerHandle, ReportDraft, ReportPeriod};
use gpui_kit::component::{
    input::{Input, InputState},
    scroll::ScrollableElement as _,
};
use gpui_kit::{
    AppContext as _, Context, Entity, InteractiveElement as _, IntoElement, ParentElement as _,
    Render, StatefulInteractiveElement as _, Styled as _, Window, div, px,
};

pub(crate) struct ReportView {
    controller: ControllerHandle,
    description: Entity<InputState>,
    draft: Option<ReportDraft>,
    file: usize,
    busy: bool,
    status: String,
}

impl ReportView {
    pub(crate) fn new(
        controller: ControllerHandle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let description = cx.new(|cx| {
            InputState::new(window, cx).placeholder("What happened? Avoid personal details.")
        });
        Self {
            controller,
            description,
            draft: None,
            file: 0,
            busy: false,
            status:
                "Choose a period to collect diagnostics from connected machines for local review."
                    .into(),
        }
    }

    fn collect(&mut self, period: ReportPeriod, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.busy = true;
        self.draft = None;
        self.file = 0;
        self.status = "Collecting diagnostics…".into();
        let rx = self
            .controller
            .collect_report(period, env!("CARGO_PKG_VERSION").into());
        cx.notify();
        cx.spawn(async move |weak, cx| {
            let result = rx
                .await
                .unwrap_or_else(|_| Err(anyhow::anyhow!("Collection interrupted")));
            let _ = weak.update(cx, |view, cx| {
                view.busy = false;
                match result {
                    Ok(draft) => {
                        view.draft = Some(draft);
                        view.status = "Review the files before sending to Beep.".into();
                    }
                    Err(e) => view.status = e.to_string(),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn send(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let Some(draft) = self.draft.clone() else {
            return;
        };
        let text = self.description.read(cx).value().trim().to_owned();
        if text.is_empty() {
            self.status = "Describe the problem before sending.".into();
            cx.notify();
            return;
        }
        self.busy = true;
        self.status = "Sending report…".into();
        let rx = self.controller.submit_report(draft, text);
        cx.notify();
        cx.spawn(async move |weak, cx| {
            let result = rx
                .await
                .unwrap_or_else(|_| Err(anyhow::anyhow!("Submission interrupted")));
            let _ = weak.update(cx, |view, cx| {
                view.busy = false;
                match result {
                    Ok(reference) => {
                        view.draft = None;
                        view.status = format!("Sent. Report reference {reference}");
                    }
                    Err(e) => view.status = e.to_string(),
                }
                cx.notify();
            });
        })
        .detach();
    }
}
impl Render for ReportView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = BeepPalette::current(cx);
        let mut root = div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .h(px(440.))
            .text_size(px(13.))
            .child(self.status.clone());
        if self.busy {
            return root;
        }
        let mut periods = div().flex().gap(px(16.));
        for (label, period) in [
            ("Last hour", ReportPeriod::Hour),
            ("Today", ReportPeriod::Today),
            ("Last 24 hours", ReportPeriod::Day),
        ] {
            periods = periods.child(
                div()
                    .id(label)
                    .text_color(palette.accent)
                    .cursor_pointer()
                    .child(label)
                    .on_click(cx.listener(move |this, _, _, cx| this.collect(period, cx))),
            );
        }
        root = root
            .child(periods)
            .child(Input::new(&self.description).w_full());
        if let Some(draft) = &self.draft {
            let mut files = div()
                .id("report-files")
                .w(px(215.))
                .h_full()
                .overflow_y_scrollbar();
            for (i, path) in std::iter::once("Manifest")
                .chain(draft.files.iter().map(|f| f.path.as_str()))
                .enumerate()
            {
                files = files.child(
                    div()
                        .id(("report-file", i))
                        .cursor_pointer()
                        .text_color(if self.file == i {
                            palette.accent
                        } else {
                            palette.fg
                        })
                        .child(path.to_owned())
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.file = i;
                            cx.notify();
                        })),
                );
            }
            let text = if self.file == 0 {
                serde_json::to_string_pretty(&draft.manifest).unwrap_or_else(|e| e.to_string())
            } else {
                draft.files[self.file - 1].text.clone()
            };
            root = root
                .child(
                    div()
                        .flex()
                        .flex_1()
                        .min_h_0()
                        .gap(px(12.))
                        .child(files)
                        .child(
                            div()
                                .id(("report-preview", self.file))
                                .flex_1()
                                .min_w_0()
                                .h_full()
                                .overflow_y_scrollbar()
                                .text_size(px(12.))
                                .child(text),
                        ),
                )
                .child(
                    div()
                        .id("send-report")
                        .cursor_pointer()
                        .text_color(palette.accent)
                        .child("Send report to Beep")
                        .on_click(cx.listener(|this, _, _, cx| this.send(cx))),
                );
        }
        root
    }
}
