use crate::{platform::open_external_url, theme::BeepPalette};
use beep_controller::{
    ControllerHandle,
    sign_in::{Request, State, Tool},
};
use gpui_kit::component::{
    input::{Input, InputState},
    scroll::ScrollableElement as _,
};
use gpui_kit::{
    AppContext as _, Context, Entity, InteractiveElement as _, IntoElement, ParentElement as _,
    Render, StatefulInteractiveElement as _, Styled as _, Window, div, px,
};

pub(crate) struct SignInView {
    controller: ControllerHandle,
    selected: Option<(String, Tool)>,
    answer: Entity<InputState>,
    state: State,
    busy: bool,
    error: Option<String>,
}

impl SignInView {
    pub(crate) fn new(
        controller: ControllerHandle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let answer = cx.new(|cx| {
            InputState::new(window, cx)
                .masked(true)
                .placeholder("Paste the authorization code")
        });
        Self {
            controller,
            selected: None,
            answer,
            state: State::Idle {},
            busy: false,
            error: None,
        }
    }

    fn request(&mut self, request: Request, cx: &mut Context<Self>) {
        let Some((machine, _)) = &self.selected else {
            return;
        };
        if self.busy {
            return;
        }
        self.busy = true;
        self.error = None;
        let rx = self.controller.agent_sign_in(machine.clone(), request);
        cx.notify();
        cx.spawn(async move |weak, cx| {
            let result = rx
                .await
                .unwrap_or_else(|_| Err(anyhow::anyhow!("Sign-in interrupted")));
            let _ = weak.update(cx, |this, cx| {
                this.busy = false;
                match result {
                    Ok(state) => this.state = state,
                    Err(error) => this.error = Some(error.to_string()),
                }
                cx.notify();
            });
        })
        .detach();
    }
}

impl Render for SignInView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = BeepPalette::current(cx);
        let mut root = div()
            .flex()
            .flex_col()
            .gap(px(14.))
            .h(px(345.))
            .text_size(px(14.));
        let machines = self.controller.machines_arc();
        if let Some(error) = &self.error {
            root = root.child(div().text_color(palette.err).child(error.clone()));
        }
        let Some((machine, tool)) = &self.selected else {
            let mut list = div()
                .id("sign-in-machines")
                .flex_1()
                .min_h_0()
                .overflow_y_scrollbar();
            let mut count = 0usize;
            for host in machines.iter().filter(|host| host.online) {
                let mut row = div()
                    .flex()
                    .gap(px(14.))
                    .py(px(8.))
                    .child(div().flex_1().child(host.name.clone()));
                for (label, tool) in [
                    ("Claude", Tool::Claude),
                    ("Codex", Tool::Codex),
                    ("OpenCode", Tool::Opencode),
                    ("Antigravity", Tool::Agy),
                ] {
                    let id = host.id.clone();
                    row = row.child(
                        div()
                            .id((label, count))
                            .cursor_pointer()
                            .text_color(palette.accent)
                            .child(label)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.selected = Some((id.clone(), tool));
                                this.request(
                                    Request::State {
                                        tool: tool.to_string(),
                                    },
                                    cx,
                                );
                            })),
                    );
                }
                count += 1;
                list = list.child(row);
            }
            if count == 0 {
                return root.child("Connect a machine to sign in.");
            }
            return root
                .child("Choose an agent on a computer you trust.")
                .child(list);
        };
        let machine_name = machines
            .iter()
            .find(|host| host.id == *machine)
            .map_or("Offline machine", |host| host.name.as_str());
        let tool = *tool;
        root = root.child(format!("{machine_name} · {tool}"));
        if self.busy {
            return root.child("Waiting for the agent…");
        }
        match &self.state {
            State::Waiting {
                url,
                code,
                asks_code,
            } => {
                let link = url.clone();
                let host = url
                    .trim_start_matches("https://")
                    .split(['/', '?', '#'])
                    .next()
                    .unwrap_or_default();
                root = root.child(
                    div()
                        .id("auth-browser")
                        .cursor_pointer()
                        .text_color(palette.accent)
                        .child(format!("Open {host} in your browser"))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if open_external_url(&link).is_err() {
                                this.error = Some("Could not open the sign-in page.".into());
                                cx.notify();
                            }
                        })),
                );
                if let Some(code) = code {
                    root = root.child(format!("Enter this code on the page: {code}"));
                }
                if *asks_code {
                    root = root.child(Input::new(&self.answer)).child(
                        div()
                            .id("auth-answer")
                            .cursor_pointer()
                            .text_color(palette.accent)
                            .child("Submit code")
                            .on_click(cx.listener(move |this, _, window, cx| {
                                let text = this.answer.read(cx).value().trim().to_owned();
                                if !text.is_empty() {
                                    this.answer.update(cx, |field, cx| field.clean(window, cx));
                                    this.request(
                                        Request::Answer {
                                            tool: tool.to_string(),
                                            text,
                                        },
                                        cx,
                                    );
                                }
                            })),
                    );
                }
            }
            State::Starting {} => root = root.child("The agent is starting sign-in."),
            State::SignedIn {} => root = root.child("Sign-in completed."),
            State::Failed { reason } => root = root.child(reason.clone()),
            _ => root = root.child("No sign-in in progress."),
        }
        if self.state.running() {
            root = root
                .child(
                    div()
                        .id("auth-refresh")
                        .cursor_pointer()
                        .text_color(palette.accent)
                        .child("Check status")
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.request(
                                Request::State {
                                    tool: tool.to_string(),
                                },
                                cx,
                            )
                        })),
                )
                .child(
                    div()
                        .id("auth-cancel")
                        .cursor_pointer()
                        .child("Cancel sign-in")
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.answer.update(cx, |field, cx| field.clean(window, cx));
                            this.request(
                                Request::Cancel {
                                    tool: tool.to_string(),
                                },
                                cx,
                            );
                        })),
                );
        } else {
            root = root
                .child(
                    div()
                        .id("auth-start")
                        .cursor_pointer()
                        .text_color(palette.accent)
                        .child("Start sign-in")
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.request(
                                Request::Start {
                                    tool: tool.to_string(),
                                },
                                cx,
                            )
                        })),
                )
                .child(
                    div()
                        .id("auth-sign-out")
                        .cursor_pointer()
                        .text_color(palette.err)
                        .child("Sign out")
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.answer.update(cx, |field, cx| field.clean(window, cx));
                            this.request(
                                Request::SignOut {
                                    tool: tool.to_string(),
                                },
                                cx,
                            );
                        })),
                )
                .child(
                    div()
                        .id("auth-back")
                        .cursor_pointer()
                        .child("Choose another agent")
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.selected = None;
                            this.error = None;
                            this.state = State::Idle {};
                            this.answer.update(cx, |field, cx| field.clean(window, cx));
                            cx.notify();
                        })),
                );
        }
        root
    }
}
