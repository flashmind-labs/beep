use crate::{diff_view::render_file_section, theme::BeepPalette};
use beep_controller::{
    CommitId, ControllerHandle, GitQuery, GitResult, History, MachineSummary, WorktreeDiff,
};
use gpui_kit::component::{
    input::{Input, InputState},
    scroll::ScrollableElement as _,
};
use gpui_kit::{
    AppContext as _, Context, Entity, InteractiveElement as _, IntoElement, ParentElement as _,
    Render, SharedString, StatefulInteractiveElement as _, Styled as _, Window, div, px,
};

pub(crate) struct HistoryView {
    controller: ControllerHandle,
    project: String,
    hosts: Vec<MachineSummary>,
    host: usize,
    search: Entity<InputState>,
    revision: Option<CommitId>,
    query: String,
    history: Option<History>,
    patch: Option<WorktreeDiff>,
    busy: bool,
    error: Option<String>,
}

impl HistoryView {
    pub(crate) fn new(
        controller: ControllerHandle,
        project: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let hosts = controller.history_machines(&project);
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search commit messages"));
        search.update(cx, |field, cx| field.focus(window, cx));
        let mut view = Self {
            controller,
            project,
            hosts,
            host: 0,
            search,
            revision: None,
            query: String::new(),
            history: None,
            patch: None,
            busy: false,
            error: None,
        };
        view.search(cx);
        view
    }

    pub(crate) fn search(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.query = self.search.read(cx).value().trim().to_owned();
        self.patch = None;
        self.page(0, cx);
    }

    fn page(&mut self, offset: u32, cx: &mut Context<Self>) {
        self.read(
            GitQuery::History {
                revision: self.revision.clone(),
                offset,
                search: self.query.clone(),
            },
            cx,
        );
    }

    fn read(&mut self, query: GitQuery, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let Some(host) = self.hosts.get(self.host) else {
            self.error = Some("No online checkout for this project.".into());
            cx.notify();
            return;
        };
        let append = matches!(&query,GitQuery::History{offset,..} if *offset>0);
        if !append && matches!(&query, GitQuery::History { .. }) {
            self.history = None;
        }
        let rx = self
            .controller
            .git_query(self.project.clone(), host.id.clone(), query);
        self.error = None;
        self.busy = true;
        cx.notify();
        cx.spawn(async move |weak, cx| {
            let result = rx
                .await
                .unwrap_or_else(|_| Err(anyhow::anyhow!("Git request interrupted")));
            let _ = weak.update(cx, |view, cx| {
                view.busy = false;
                match result {
                    Ok(GitResult::History(mut page)) => {
                        if append && let Some(previous) = &mut view.history {
                            previous.commits.append(&mut page.commits);
                            previous.next = page.next;
                        } else {
                            view.history = Some(page);
                        }
                    }
                    Ok(GitResult::Patch(patch)) => view.patch = Some(patch),
                    Err(error) => view.error = Some(format!("{error:#}")),
                }
                cx.notify();
            });
        })
        .detach();
    }
}

impl Render for HistoryView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = BeepPalette::current(cx);
        let mut root = div()
            .flex()
            .flex_col()
            .h(px(470.))
            .w_full()
            .gap(px(10.))
            .text_size(px(12.))
            .text_color(palette.fg);
        if let Some(patch) = &self.patch {
            let mut list = div()
                .id("history-patch")
                .flex_1()
                .min_h_0()
                .overflow_y_scrollbar();
            for (index, file) in patch.files.iter().enumerate() {
                list = list.child(render_file_section(file, index, &palette));
            }
            if patch.files.is_empty() {
                list = list.child("No text changes in this commit.");
            }
            return root
                .child(
                    div()
                        .id("history-back")
                        .cursor_pointer()
                        .text_color(palette.accent)
                        .child(format!(
                            "Back to commits · {}",
                            patch.branch.as_deref().unwrap_or_default()
                        ))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.patch = None;
                            cx.notify();
                        })),
                )
                .child(list);
        }
        let mut hosts = div()
            .id("history-hosts")
            .flex()
            .gap(px(10.))
            .overflow_x_scroll();
        for (index, host) in self.hosts.iter().enumerate() {
            hosts = hosts.child(
                div()
                    .id(("history-host", index))
                    .cursor_pointer()
                    .flex_shrink_0()
                    .text_color(if self.host == index {
                        palette.accent
                    } else {
                        palette.muted
                    })
                    .child(host.name.clone())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if !this.busy {
                            this.host = index;
                            this.revision = None;
                            this.search(cx);
                        }
                    })),
            );
        }
        root = root.child(hosts).child(
            div()
                .flex()
                .items_center()
                .gap(px(10.))
                .child(div().flex_1().child(Input::new(&self.search).w_full()))
                .child(
                    div()
                        .id("history-search")
                        .cursor_pointer()
                        .text_color(palette.accent)
                        .child(if self.busy { "Reading..." } else { "Search" })
                        .on_click(cx.listener(|this, _, _, cx| this.search(cx))),
                ),
        );
        if let Some(error) = &self.error {
            root = root.child(div().text_color(palette.err).child(error.clone()));
        }
        let Some(page) = &self.history else {
            return root;
        };
        let mut refs = div()
            .id("history-refs")
            .w(px(180.))
            .flex_shrink_0()
            .overflow_y_scrollbar()
            .child(
                div()
                    .id("all-refs")
                    .cursor_pointer()
                    .p(px(5.))
                    .child("All branches")
                    .on_click(cx.listener(|this, _, _, cx| {
                        if !this.busy {
                            this.revision = None;
                            this.search(cx);
                        }
                    })),
            );
        for (index, (name, head)) in page
            .worktrees
            .iter()
            .filter_map(|tree| {
                tree.head
                    .as_ref()
                    .map(|head| (format!("Worktree · {}", tree.path), head))
            })
            .chain(
                page.refs
                    .iter()
                    .map(|reference| (reference.name.clone(), &reference.head)),
            )
            .enumerate()
        {
            let id = head.clone();
            refs = refs.child(
                div()
                    .id(("git-ref", index))
                    .p(px(5.))
                    .cursor_pointer()
                    .text_color(if self.revision.as_ref() == Some(head) {
                        palette.accent
                    } else {
                        palette.muted
                    })
                    .hover(move |s| s.bg(palette.hover))
                    .child(name)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if !this.busy {
                            this.revision = Some(id.clone());
                            this.search(cx);
                        }
                    })),
            );
        }
        let mut commits = div()
            .id("history-commits")
            .flex_1()
            .min_w_0()
            .overflow_y_scrollbar();
        if page.commits.is_empty() {
            commits = commits.child("No matching commits.");
        }
        for commit in &page.commits {
            let id = commit.id.clone();
            commits = commits.child(
                div()
                    .id(SharedString::from(id.as_ref().to_owned()))
                    .cursor_pointer()
                    .p(px(6.))
                    .hover(move |s| s.bg(palette.hover))
                    .child(commit.subject.clone())
                    .child(div().text_color(palette.muted).child(format!(
                        "{} · {}",
                        &id.as_ref()[..10],
                        commit.author
                    )))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.read(GitQuery::Patch(id.clone()), cx)
                    })),
            );
        }
        if let Some(next) = page.next {
            commits = commits.child(
                div()
                    .id("older-commits")
                    .cursor_pointer()
                    .p(px(8.))
                    .text_color(palette.accent)
                    .child("Older commits")
                    .on_click(cx.listener(move |this, _, _, cx| this.page(next, cx))),
            );
        }
        root.child(
            div()
                .flex()
                .flex_1()
                .min_h_0()
                .gap(px(10.))
                .child(refs)
                .child(commits),
        )
    }
}
