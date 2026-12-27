use crate::theme::BeepPalette;
use beep_controller::{
    ControllerHandle,
    mcp_servers::{Connection, EditableServer, Harness, Reply, Request, Server, Settings, Stdio},
};
use gpui_kit::component::{
    input::{Input, InputState},
    scroll::ScrollableElement as _,
};
use gpui_kit::{
    AppContext as _, Context, Entity, InteractiveElement as _, IntoElement, ParentElement as _,
    Render, StatefulInteractiveElement as _, Styled as _, Window, div, px,
};

pub(crate) struct McpView {
    controller: ControllerHandle,
    machine: String,
    choices: Vec<Harness>,
    selected: Option<Harness>,
    servers: Vec<Server>,
    name: Entity<InputState>,
    command: Entity<InputState>,
    confirm: Option<String>,
    busy: bool,
    notice: String,
}
impl McpView {
    pub(crate) fn new(
        controller: ControllerHandle,
        machine: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut view = Self {
            controller,
            machine,
            choices: Vec::new(),
            selected: None,
            servers: Vec::new(),
            name: cx.new(|cx| InputState::new(window, cx).placeholder("Server name")),
            command: cx.new(|cx| {
                InputState::new(window, cx).placeholder("Executable path without arguments")
            }),
            confirm: None,
            busy: false,
            notice: String::new(),
        };
        view.request(Request::Harnesses, cx);
        view
    }

    fn request(&mut self, request: Request, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        if let Request::List { harness } = &request {
            self.selected = Some(*harness);
            self.servers.clear();
        }
        self.confirm = None;
        self.busy = true;
        let rx = self.controller.machine_mcp(self.machine.clone(), request);
        cx.notify();
        cx.spawn(async move |weak, cx| {
            let result = rx
                .await
                .unwrap_or_else(|_| Err(anyhow::anyhow!("MCP request interrupted")));
            let _ = weak.update(cx, |this, cx| {
                this.busy = false;
                this.notice.clear();
                match result {
                    Ok(Reply::Harnesses(choices)) => {
                        this.choices = choices;
                        if let Some(&harness) = this.choices.first() {
                            this.request(Request::List { harness }, cx);
                        } else {
                            this.notice = "No supported agents installed.".into();
                        }
                    }
                    Ok(Reply::Servers(servers)) => this.servers = servers,
                    Ok(Reply::Conflict(servers)) => {
                        this.servers = servers;
                        this.notice = "Configuration changed. Review the current list.".into();
                    }
                    Ok(_) => this.notice = "Unexpected MCP response.".into(),
                    Err(error) => this.notice = error.to_string(),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn add(&mut self, harness: Harness, cx: &mut Context<Self>) {
        let name = self.name.read(cx).value().trim().to_owned();
        let command = self.command.read(cx).value().trim().to_owned();
        if name.is_empty() || command.is_empty() {
            self.notice = "Enter a server name and executable.".into();
            cx.notify();
            return;
        }
        let settings = Settings {
            enabled: true,
            claude_oauth: None,
            codex: None,
            connection: Connection::Stdio(Stdio {
                command,
                args: Vec::new(),
                env: Default::default(),
                cwd: None,
            }),
        };
        self.request(
            Request::Save {
                harness,
                previous: None,
                server: Box::new(EditableServer { name, settings }),
            },
            cx,
        );
    }
}
impl Render for McpView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = BeepPalette::current(cx);
        let mut root = div()
            .flex()
            .flex_col()
            .h(px(380.))
            .gap(px(12.))
            .text_size(px(13.));
        let machine = self.controller.machines_arc();
        if let Some(host) = machine.iter().find(|m| m.id == self.machine) {
            root = root.child(host.name.clone());
        }
        if self.busy {
            return root.child("Waiting for machine…");
        }
        let mut tabs = div().flex().gap(px(12.));
        for &harness in &self.choices {
            let label = harness.as_ref().to_owned();
            tabs = tabs.child(
                div()
                    .id(gpui_kit::SharedString::from(label.clone()))
                    .cursor_pointer()
                    .text_color(if self.selected == Some(harness) {
                        palette.accent
                    } else {
                        palette.fg
                    })
                    .child(label)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.request(Request::List { harness }, cx)
                    })),
            );
        }
        root = root.child(tabs);
        if !self.notice.is_empty() {
            root = root.child(self.notice.clone());
        }
        let Some(harness) = self.selected else {
            return root.child(
                div()
                    .id("mcp-refresh")
                    .cursor_pointer()
                    .text_color(palette.accent)
                    .child("Refresh")
                    .on_click(cx.listener(|this, _, _, cx| this.request(Request::Harnesses, cx))),
            );
        };
        let mut list = div()
            .id("server-list")
            .flex_1()
            .min_h_0()
            .overflow_y_scrollbar();
        if self.servers.is_empty() && self.notice.is_empty() {
            list = list.child("No servers configured.");
        }
        for (index, server) in self.servers.iter().enumerate() {
            let name = server.name.clone();
            let mut row = div()
                .flex()
                .gap(px(14.))
                .py(px(6.))
                .child(div().flex_1().child(name.clone()));
            if self.confirm.as_ref() == Some(&name) {
                row = row
                    .child(
                        div()
                            .id(("confirm-remove", index))
                            .cursor_pointer()
                            .text_color(palette.err)
                            .child("Confirm removal")
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.request(
                                    Request::Remove {
                                        harness,
                                        name: name.clone(),
                                    },
                                    cx,
                                )
                            })),
                    )
                    .child(
                        div()
                            .id(("cancel-remove", index))
                            .cursor_pointer()
                            .child("Cancel")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.confirm = None;
                                cx.notify();
                            })),
                    );
            } else {
                if let Some(settings) = &server.settings
                    && harness != Harness::Claude
                {
                    let previous = EditableServer {
                        name: name.clone(),
                        settings: settings.clone(),
                    };
                    row = row.child(
                        div()
                            .id(("toggle-server", index))
                            .cursor_pointer()
                            .text_color(palette.accent)
                            .child(if settings.enabled {
                                "Disable"
                            } else {
                                "Enable"
                            })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let mut next = previous.clone();
                                next.settings.enabled = !next.settings.enabled;
                                this.request(
                                    Request::Save {
                                        harness,
                                        previous: Some(Box::new(previous.clone())),
                                        server: Box::new(next),
                                    },
                                    cx,
                                );
                            })),
                    );
                }
                row = row.child(
                    div()
                        .id(("remove-server", index))
                        .cursor_pointer()
                        .child("Remove")
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.confirm = Some(name.clone());
                            cx.notify();
                        })),
                );
            }
            list = list.child(row);
        }
        root.child(list)
            .child("Only add executables you trust. The agent can run them on this machine.")
            .child(
                div()
                    .flex()
                    .gap(px(8.))
                    .child(div().flex_1().child(Input::new(&self.name)))
                    .child(div().flex_1().child(Input::new(&self.command)))
                    .child(
                        div()
                            .id("add-stdio")
                            .cursor_pointer()
                            .text_color(palette.accent)
                            .child("Add stdio server")
                            .on_click(cx.listener(move |this, _, _, cx| this.add(harness, cx))),
                    ),
            )
    }
}
