use crate::theme::BeepPalette;
use beep_controller::{
    ControllerHandle, ProjectRemotes, PushOutcome, RemoteOutcomeStatus, RemoteSource,
    SaveRemoteRequest,
    controller::{RemoteOperation, RemoteReply},
};
use gpui_kit::component::{
    button::Button,
    input::{Input, InputState},
    scroll::ScrollableElement as _,
};
use gpui_kit::{
    AppContext as _, Context, Entity, InteractiveElement as _, IntoElement, ParentElement as _,
    Render, Styled as _, Window, div, px,
};

pub(crate) struct Remotes {
    controller: ControllerHandle,
    project: String,
    data: Option<ProjectRemotes>,
    name: Entity<InputState>,
    url: Entity<InputState>,
    host: Entity<InputState>,
    owner: Entity<InputState>,
    repo: Entity<InputState>,
    create: bool,
    private: bool,
    push: bool,
    busy: bool,
    confirm: Option<RemoteOperation>,
    messages: Vec<String>,
}

impl Remotes {
    pub(crate) fn new(
        controller: ControllerHandle,
        project: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut field = |hint: &'static str, value: &'static str| {
            cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder(hint)
                    .default_value(value)
            })
        };
        let mut view = Self {
            controller,
            project,
            data: None,
            name: field("Remote name", "origin"),
            url: field("Repository URL", ""),
            host: field("Host", "github.com"),
            owner: field("Owner", ""),
            repo: field("Repository name", ""),
            create: false,
            private: true,
            push: false,
            busy: false,
            confirm: None,
            messages: Vec::new(),
        };
        view.run(RemoteOperation::List, cx);
        view
    }

    fn run(&mut self, op: RemoteOperation, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.busy = true;
        let rx = self.controller.project_remote(self.project.clone(), op);
        cx.notify();
        cx.spawn(async move |weak, cx| {
            let result = rx
                .await
                .unwrap_or_else(|_| Err(anyhow::anyhow!("Remote request interrupted")));
            let _ = weak.update(cx, |this, cx| {
                this.busy = false;
                match result {
                    Err(e) => this.messages.push(e.to_string()),
                    Ok(RemoteReply::List(data)) => this.data = Some(data),
                    Ok(RemoteReply::Changed(result)) => {
                        this.messages.clear();
                        for item in result.machines {
                            let status = match item.status {
                                RemoteOutcomeStatus::Updated => "Updated",
                                RemoteOutcomeStatus::PendingOffline => "Pending until online",
                                RemoteOutcomeStatus::Failed => "Failed",
                            };
                            this.messages.push(format!(
                                "{}: {status} {}",
                                item.machine,
                                item.message.unwrap_or_default()
                            ));
                        }
                        if let Some(push) = result.pushed {
                            this.messages.push(match push {
                                PushOutcome::Pushed { machine, branch } => {
                                    format!("Pushed {branch} from {machine}")
                                }
                                PushOutcome::EmptyRepo => "No commits to push".into(),
                                PushOutcome::DetachedHead { machine } => {
                                    format!("Skipped push on {machine} (detached HEAD)")
                                }
                                PushOutcome::Failed { machine, message } => {
                                    format!("Push failed on {machine}: {message}")
                                }
                            });
                        }
                        this.push = false;
                        this.create = false;
                        this.private = true;
                        this.run(RemoteOperation::List, cx);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn request(&self, cx: &Context<Self>) -> SaveRemoteRequest {
        let value = |field: &Entity<InputState>| field.read(cx).value().trim().to_owned();
        SaveRemoteRequest {
            name: value(&self.name),
            push: self.push,
            source: if self.create {
                RemoteSource::Create {
                    host: value(&self.host),
                    owner: value(&self.owner),
                    repo: value(&self.repo),
                    private: self.private,
                }
            } else {
                RemoteSource::Url {
                    url: value(&self.url),
                }
            },
        }
    }
}

impl Render for Remotes {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut body = div()
            .id("remotes-list")
            .h(px(470.))
            .w_full()
            .flex()
            .flex_col()
            .gap(px(8.))
            .text_size(px(13.))
            .text_color(BeepPalette::current(cx).fg)
            .overflow_y_scrollbar()
            .child(self.project.clone())
            .children(self.messages.clone());
        if self.busy {
            return body.child("Updating remotes...");
        }
        if let Some(op) = &self.confirm {
            let description = match op {
                RemoteOperation::Remove(name) => format!("Remove {name} from all checkouts?"),
                RemoteOperation::Save(request) => {
                    let dest = match &request.source {
                        RemoteSource::Url { url } => url.clone(),
                        RemoteSource::Create {
                            host,
                            owner,
                            repo,
                            private,
                        } => format!(
                            "a new {} repository at {host}/{owner}/{repo}",
                            if *private { "private" } else { "public" }
                        ),
                    };
                    format!(
                        "Set {} to {dest} across all checkouts{}?",
                        request.name,
                        if request.push {
                            " and push the current branch"
                        } else {
                            ""
                        }
                    )
                }
                RemoteOperation::List => String::new(),
            };
            return body
                .child(description)
                .child(
                    Button::new("confirm")
                        .label("Confirm")
                        .on_click(cx.listener(|this, _, _, cx| {
                            if let Some(op) = this.confirm.take() {
                                this.messages.clear();
                                this.run(op, cx)
                            }
                        })),
                )
                .child(Button::new("cancel").label("Cancel").on_click(cx.listener(
                    |this, _, _, cx| {
                        this.confirm = None;
                        cx.notify()
                    },
                )));
        }
        body = body.child(
            Button::new("refresh")
                .label("Refresh")
                .on_click(cx.listener(|this, _, _, cx| {
                    this.messages.clear();
                    this.run(RemoteOperation::List, cx)
                })),
        );
        let Some(data) = &self.data else { return body };
        if !data.offline.is_empty() {
            body = body.child(format!("Offline: {}", data.offline.join(", ")))
        }
        for (index, row) in data.remotes.iter().enumerate() {
            let name = row.name.clone();
            let url = row.url.clone();
            let remove = name.clone();
            body =
                body.child(format!("{name}  {url} ({})", row.machines.join(", ")))
                    .children(
                        row.conflicts
                            .iter()
                            .map(|c| format!("Conflict on {}: {}", c.machine, c.url)),
                    )
                    .child(
                        div()
                            .flex()
                            .gap(px(8.))
                            .child(Button::new(("edit", index)).label("Edit").on_click(
                                cx.listener(move |this, _, window, cx| {
                                    this.create = false;
                                    this.push = false;
                                    this.name
                                        .update(cx, |f, cx| f.set_value(name.clone(), window, cx));
                                    this.url
                                        .update(cx, |f, cx| f.set_value(url.clone(), window, cx));
                                    cx.notify();
                                }),
                            ))
                            .child(Button::new(("remove", index)).label("Remove").on_click(
                                cx.listener(move |this, _, _, cx| {
                                    this.confirm = Some(RemoteOperation::Remove(remove.clone()));
                                    cx.notify()
                                }),
                            )),
                    );
        }
        body = body
            .child("Add or replace remote")
            .child(Input::new(&self.name))
            .child(
                Button::new("mode")
                    .label(if self.create {
                        "Use existing URL"
                    } else {
                        "Create new repository"
                    })
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.create = !this.create;
                        cx.notify()
                    })),
            );
        if self.create {
            body = body
                .child(Input::new(&self.host))
                .child(Input::new(&self.owner))
                .child(Input::new(&self.repo))
                .child(
                    Button::new("private")
                        .label(if self.private {
                            "Visibility: private"
                        } else {
                            "Visibility: public"
                        })
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.private = !this.private;
                            cx.notify()
                        })),
                )
        } else {
            body = body.child(Input::new(&self.url))
        }
        body.child(
            Button::new("push")
                .label(if self.push {
                    "Push current branch: yes"
                } else {
                    "Push current branch: no"
                })
                .on_click(cx.listener(|this, _, _, cx| {
                    this.push = !this.push;
                    cx.notify()
                })),
        )
        .child(
            Button::new("save")
                .label("Review changes")
                .on_click(cx.listener(|this, _, _, cx| {
                    this.confirm = Some(RemoteOperation::Save(this.request(cx)));
                    cx.notify()
                })),
        )
    }
}
