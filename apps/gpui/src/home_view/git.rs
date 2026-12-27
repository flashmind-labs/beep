//! Home's PRs and Issues tabs: a toolbar over one list, the latest first, or a
//! group per repository.

use beep_controller::state::{ForgeNotice, ForgeNoticeKind, ProjectSummary};
use beep_controller::{RowStatus, state::SessionRow};
use gpui_kit::component::Sizable as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::Input;
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::{
    AnyElement, Context, ElementId, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, Window, div,
    px,
};

use super::git_state::{
    ChipTone, GitFilter, GitPeriod, GitSort, Repo, age_short, day_label, earlier_review,
    item_chips, item_time, items_shown, project_named, repo_groups, review_prompt, review_title,
    shown_items, starts_folded,
};
use super::{
    DEFAULT_NOTICES_LIMIT, HomeTab, HomeView, HomeViewEvent, NOTICES_SHOW_MORE_STEP, home_ctl_fill,
    home_ctl_fill_hi, home_row_hover_bg, home_swatch_color, is_session_running,
};
use crate::icons::{self, UiGlyph};
use crate::theme::{BeepPalette, CTL_HEIGHT_PX, RADIUS_SM, RADIUS_XS, sans_font};
use crate::top_bar_popovers::render_notice_kind_glyph;

const REPO_COLUMN_PX: f32 = 200.0;
const AGE_COLUMN_PX: f32 = 48.0;

/// What a row's repository column shows, when the list mixes repositories.
#[derive(Clone, Copy)]
struct RowRepo<'a> {
    name: &'a str,
    project: Option<&'a ProjectSummary>,
}

fn text(size: f32, color: gpui_kit::Hsla) -> gpui_kit::Div {
    div()
        .font_family(sans_font())
        .text_size(px(size))
        .text_color(color)
}

fn swatch(project: &ProjectSummary) -> gpui_kit::Div {
    div()
        .size(px(8.0))
        .flex_shrink_0()
        .rounded(px(RADIUS_XS))
        .bg(home_swatch_color(project.color_index))
}

/// A quiet text control of the toolbar and the rows.
fn control(
    id: impl Into<ElementId>,
    selected: bool,
    palette: &BeepPalette,
) -> gpui_kit::Stateful<gpui_kit::Div> {
    let hover = home_ctl_fill_hi(palette);
    let control = text(12.0, if selected { palette.fg } else { palette.muted })
        .id(id)
        .h(px(CTL_HEIGHT_PX))
        .px(px(10.0))
        .flex_shrink_0()
        .rounded(px(RADIUS_SM))
        .cursor_pointer()
        .flex()
        .items_center()
        .gap(px(5.0));
    if selected {
        control
            .bg(hover)
            .border_1()
            .border_color(palette.fg.opacity(0.24))
    } else {
        control.hover(move |s| s.bg(hover))
    }
}

impl HomeView {
    /// Starts the other list whole; the period stays.
    pub(super) fn sync_git_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let noun = match self.tab {
            HomeTab::Prs => "pull requests",
            HomeTab::Issues => "issues",
            HomeTab::Board | HomeTab::Machines => return,
        };
        if self.git_search_tab == self.tab {
            return;
        }
        self.git_search_tab = self.tab;
        self.git_search.update(cx, |input, cx| {
            input.set_value("", window, cx);
            input.set_placeholder(format!("Search {noun}"), window, cx);
        });
        self.git_filter.needs_you = false;
        self.git_filter.query.clear();
        self.git_limit = DEFAULT_NOTICES_LIMIT;
    }

    /// Narrows the list anew, from its top.
    pub(super) fn set_git_filter(&mut self, filter: GitFilter, cx: &mut Context<Self>) {
        if self.git_filter != filter {
            self.git_filter = filter;
            self.git_limit = DEFAULT_NOTICES_LIMIT;
            cx.notify();
        }
    }

    fn set_git_sort(&mut self, sort: GitSort, cx: &mut Context<Self>) {
        self.git_sort = sort;
        self.git_limit = DEFAULT_NOTICES_LIMIT;
        cx.notify();
    }

    fn render_git_toolbar(
        &self,
        kind: ForgeNoticeKind,
        now_ms: i64,
        palette: &BeepPalette,
        cx: &Context<Self>,
    ) -> AnyElement {
        let palette = *palette;
        let filter = &self.git_filter;
        let waiting = self
            .forge_notices
            .iter()
            .filter(|notice| notice.kind == kind && notice.needs_you)
            .count();

        let search = div()
            .w(px(320.0))
            .min_w(px(160.0))
            .h(px(CTL_HEIGHT_PX + 4.0))
            .pr(px(6.0))
            .rounded(px(RADIUS_SM))
            .bg(home_ctl_fill(&palette))
            .border_1()
            .border_color(palette.border)
            .flex()
            .items_center()
            .child(
                div().flex_1().min_w_0().child(
                    Input::new(&self.git_search)
                        .appearance(false)
                        .small()
                        .cleanable(true),
                ),
            )
            .child(
                text(11.0, palette.dim)
                    .px(px(5.0))
                    .rounded(px(RADIUS_XS))
                    .bg(home_ctl_fill(&palette))
                    .child("/"),
            );

        let mut tools = div().flex().items_center().gap(px(8.0));
        if waiting > 0 || filter.needs_you {
            tools = tools.child(
                control("home-git-needs-you", filter.needs_you, &palette)
                    .bg(home_ctl_fill(&palette))
                    .child(SharedString::from(format!("Needs you {waiting}")))
                    .on_click(cx.listener(|this, _, _, cx| {
                        let mut next = this.git_filter.clone();
                        next.needs_you = !next.needs_you;
                        this.set_git_filter(next, cx);
                    })),
            );
        }

        let back = match filter.period {
            GitPeriod::Day { back } => back,
            GitPeriod::All | GitPeriod::Week => 0,
        };
        let mut periods = div()
            .flex()
            .rounded(px(RADIUS_SM))
            .bg(home_ctl_fill(&palette));
        for (id, label, period) in [
            ("home-git-all", "All".to_owned(), GitPeriod::All),
            ("home-git-week", "This week".to_owned(), GitPeriod::Week),
            (
                "home-git-day",
                day_label(back, now_ms),
                GitPeriod::Day { back },
            ),
        ] {
            periods = periods.child(
                control(id, filter.period == period, &palette)
                    .child(SharedString::from(label))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let mut next = this.git_filter.clone();
                        next.period = period;
                        this.set_git_filter(next, cx);
                    })),
            );
        }
        tools = tools.child(periods);

        if let GitPeriod::Day { back } = filter.period {
            for (id, glyph, next_back) in [
                (
                    "home-git-previous-day",
                    UiGlyph::ChevronLeft,
                    back.checked_add(1),
                ),
                (
                    "home-git-next-day",
                    UiGlyph::ChevronRight,
                    back.checked_sub(1),
                ),
            ] {
                let color = if next_back.is_some() {
                    palette.muted
                } else {
                    palette.dim.opacity(0.4)
                };
                tools = tools.child(
                    control(id, false, &palette)
                        .px(px(6.0))
                        .child(icons::render_glyph(glyph, 11.0, color))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if let Some(back) = next_back {
                                let mut next = this.git_filter.clone();
                                next.period = GitPeriod::Day { back };
                                this.set_git_filter(next, cx);
                            }
                        })),
                );
            }
        }

        let view = cx.entity().downgrade();
        let active = self.git_sort;
        tools = tools.child(
            Button::new("home-git-sort")
                .ghost()
                .small()
                .font_family(sans_font())
                .text_size(px(12.0))
                .text_color(palette.muted)
                .child(active.label())
                .child(icons::render_glyph(
                    UiGlyph::ChevronDown,
                    10.0,
                    palette.muted,
                ))
                .dropdown_menu_with_anchor(gpui_kit::Anchor::TopRight, move |mut menu, _, _| {
                    for sort in GitSort::ALL {
                        let view = view.clone();
                        menu = menu.item(
                            PopupMenuItem::new(sort.label())
                                .checked(sort == active)
                                .on_click(move |_, _, cx| {
                                    let _ = view.update(cx, |this, cx| this.set_git_sort(sort, cx));
                                }),
                        );
                    }
                    menu
                }),
        );

        div()
            .w_full()
            .flex()
            .items_center()
            .justify_between()
            .flex_wrap()
            .gap(px(8.0))
            .child(search)
            .child(tools)
            .into_any_element()
    }

    /// The Review button and the row menu of an item of an imported project. `again_beside` puts
    /// Review again beside Open review, for a pull request that waits for the user.
    pub(super) fn render_git_actions(
        &self,
        notice: &ForgeNotice,
        project: &ProjectSummary,
        again_beside: bool,
        palette: &BeepPalette,
        cx: &Context<Self>,
    ) -> gpui_kit::Div {
        let palette = *palette;
        let id = SharedString::from(notice.id.clone());
        let project_id = project.id.clone();
        let is_pr = notice.kind == ForgeNoticeKind::PullRequest;
        let earlier: Option<&SessionRow> = is_pr
            .then(|| earlier_review(&self.sessions, notice))
            .flatten();

        let mut actions = div().flex().items_center().gap(px(4.0));
        if let Some(row) = earlier {
            let (machine_id, session_id) = (row.machine_id.clone(), row.id.clone());
            let running =
                row.is_running || matches!(row.status, RowStatus::Working | RowStatus::NeedsYou);
            actions = actions.child(
                control(
                    ElementId::Name(format!("home-git-review-{id}").into()),
                    false,
                    &palette,
                )
                .bg(home_ctl_fill(&palette))
                .text_color(palette.fg)
                .child(if running { "Reviewing" } else { "Open review" })
                .on_click(cx.listener(move |_, _, _, cx| {
                    cx.stop_propagation();
                    cx.emit(HomeViewEvent::OpenSession {
                        machine_id: machine_id.clone(),
                        session_id: session_id.clone(),
                    });
                })),
            );
        } else if is_pr
            && let Some(title) = review_title(notice)
            && let Some(prompt) = review_prompt(notice, false)
        {
            let project_id = project_id.clone();
            actions = actions.child(
                control(
                    ElementId::Name(format!("home-git-review-{id}").into()),
                    false,
                    &palette,
                )
                .bg(home_ctl_fill(&palette))
                .text_color(palette.fg)
                .child("Review")
                .on_click(cx.listener(move |_, _, _, cx| {
                    cx.stop_propagation();
                    cx.emit(HomeViewEvent::StartTask {
                        project_id: project_id.clone(),
                        title: title.clone(),
                        prompt: prompt.clone(),
                    });
                })),
            );
        }

        let again = earlier.and_then(|row| {
            Some(HomeViewEvent::Compose {
                session: Some((row.machine_id.clone(), row.id.clone())),
                project_id: Some(project_id.clone()),
                prompt: review_prompt(notice, true)?,
            })
        });
        let working = earlier.is_some_and(is_session_running);
        let again = match again {
            Some(again) if again_beside && !working => {
                actions = actions.child(
                    control(
                        ElementId::Name(format!("home-git-again-{id}").into()),
                        false,
                        &palette,
                    )
                    .text_color(palette.fg)
                    .child("Review again")
                    .on_click(cx.listener(move |_, _, _, cx| {
                        cx.stop_propagation();
                        cx.emit(again.clone());
                    })),
                );
                None
            }
            again => again,
        };
        let reply = notice.url.as_ref().map(|url| HomeViewEvent::Compose {
            session: None,
            project_id: Some(project_id.clone()),
            prompt: format!("Help me reply to {url}"),
        });
        let entries: Vec<(&'static str, HomeViewEvent)> = [
            ("Review again", again),
            ("Reply with agent", reply),
            (
                "Open project",
                Some(HomeViewEvent::OpenProject { project_id }),
            ),
        ]
        .into_iter()
        .filter_map(|(label, event)| Some((label, event?)))
        .collect();
        let view = cx.entity().downgrade();

        let more = Button::new(ElementId::Name(format!("home-git-more-{id}").into()))
            .ghost()
            .xsmall()
            .text_color(palette.muted)
            .label("⋯")
            .dropdown_menu_with_anchor(gpui_kit::Anchor::TopRight, move |mut menu, _, _| {
                for (label, event) in &entries {
                    let (view, event) = (view.clone(), event.clone());
                    menu = menu.item(PopupMenuItem::new(*label).on_click(move |_, _, cx| {
                        let _ = view.update(cx, |_, cx| cx.emit(event.clone()));
                    }));
                }
                menu
            });
        // The row opens the item; a click on the menu must not reach it.
        actions.child(
            div()
                .id(ElementId::Name(format!("home-git-menu-{id}").into()))
                .on_click(|_, _, cx| cx.stop_propagation())
                .child(more),
        )
    }

    fn render_git_row(
        &self,
        notice: &ForgeNotice,
        repo: Option<RowRepo<'_>>,
        at: i64,
        now_ms: i64,
        palette: &BeepPalette,
        cx: &Context<Self>,
    ) -> AnyElement {
        let palette = *palette;
        let hover = home_row_hover_bg(&palette);
        let group = SharedString::from(format!("home-git-{}", notice.id));
        let project = project_named(&self.projects, &notice.project_name);

        let mut row = div()
            .id(ElementId::Name(group.clone()))
            .group(group.clone())
            .relative()
            .w_full()
            .h(px(30.0))
            .px(px(8.0))
            .rounded(px(RADIUS_SM))
            .cursor_pointer()
            .hover(move |s| s.bg(hover))
            .flex()
            .items_center()
            .gap(px(10.0))
            .child(
                div()
                    .w(px(24.0))
                    .flex_shrink_0()
                    .child(render_notice_kind_glyph(notice.kind, &palette)),
            );

        if let Some(repo) = repo {
            let (org, name) = repo
                .name
                .split_at(repo.name.rfind('/').map_or(0, |i| i + 1));
            row = row.child(
                div()
                    .w(px(REPO_COLUMN_PX))
                    .flex_shrink_0()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .children(repo.project.map(swatch))
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .flex()
                            .child(
                                text(12.5, palette.muted).child(SharedString::from(org.to_owned())),
                            )
                            .child(
                                text(12.5, palette.fg).child(SharedString::from(name.to_owned())),
                            ),
                    ),
            );
        }

        let mut title = div()
            .flex_1()
            .min_w_0()
            .flex()
            .items_center()
            .gap(px(8.0))
            .child(
                text(11.5, palette.muted)
                    .flex_shrink_0()
                    .child(SharedString::from(format!(
                        "#{}",
                        notice.item_number.unwrap_or_default()
                    ))),
            )
            .child(
                text(13.0, palette.fg)
                    .min_w_0()
                    .truncate()
                    .child(SharedString::from(notice.title.clone())),
            );
        if let Some(label) = notice.labels.first() {
            let more = notice.labels.len() - 1;
            let tags = std::iter::once(label.clone()).chain((more > 0).then(|| format!("+{more}")));
            for tag in tags {
                title = title.child(
                    text(10.5, palette.muted)
                        .flex_shrink_0()
                        .px(px(6.0))
                        .rounded(px(RADIUS_SM))
                        .border_1()
                        .border_color(palette.border)
                        .child(SharedString::from(tag)),
                );
            }
        }
        row = row.child(title);

        // The row's actions take the chips' place on hover.
        let mut chips = div().flex().flex_shrink_0().gap(px(6.0));
        if project.is_some() {
            chips = chips.group_hover(group.clone(), |s| s.invisible());
        }
        for (chip, tone) in item_chips(notice) {
            let color = match tone {
                ChipTone::Plain => palette.muted,
                ChipTone::Wait => palette.warn,
                ChipTone::Good => palette.ok,
                ChipTone::Bad => palette.err,
            };
            chips = chips.child(
                text(11.0, color)
                    .flex_shrink_0()
                    .px(px(6.0))
                    .py(px(1.0))
                    .rounded(px(RADIUS_SM))
                    .bg(home_ctl_fill(&palette))
                    .child(chip),
            );
        }

        row = row.child(chips).child(
            text(11.5, palette.muted)
                .w(px(AGE_COLUMN_PX))
                .flex_shrink_0()
                .flex()
                .justify_end()
                .child(SharedString::from(age_short(at, now_ms))),
        );

        if let Some(project) = project {
            // Over the end of the title, so a row keeps its layout on hover.
            row = row.child(
                self.render_git_actions(notice, project, false, &palette, cx)
                    .absolute()
                    .top(px(3.0))
                    .right(px(AGE_COLUMN_PX + 14.0))
                    .px(px(4.0))
                    .rounded(px(RADIUS_SM))
                    .bg(palette.bg_elevated)
                    .invisible()
                    .group_hover(group, |s| s.visible()),
            );
        }

        let (id, url) = (notice.id.clone(), notice.url.clone());
        row.on_click(cx.listener(move |_, _, _, cx| {
            cx.emit(HomeViewEvent::NoticeAction {
                notice_id: id.clone(),
                url: url.clone(),
                machine_id: None,
                session_id: None,
            });
        }))
        .into_any_element()
    }

    /// One list, the latest first, each item beside its repository.
    fn render_git_run(
        &self,
        items: &[&ForgeNotice],
        now_ms: i64,
        palette: &BeepPalette,
        cx: &Context<Self>,
    ) -> gpui_kit::Div {
        let mut list = div().w_full().flex().flex_col();
        for &notice in items.iter().take(self.git_limit) {
            let repo = RowRepo {
                name: &notice.project_name,
                project: project_named(&self.projects, &notice.project_name),
            };
            let at = item_time(self.git_sort, notice);
            list = list.child(self.render_git_row(notice, Some(repo), at, now_ms, palette, cx));
        }
        let hidden = items.len().saturating_sub(self.git_limit);
        if hidden > 0 {
            list = list.child(
                control("home-git-show-more", false, palette)
                    .self_start()
                    .child(SharedString::from(format!(
                        "Show {} more",
                        hidden.min(NOTICES_SHOW_MORE_STEP)
                    )))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.git_limit = this.git_limit.saturating_add(NOTICES_SHOW_MORE_STEP);
                        cx.notify();
                    })),
            );
        }
        list
    }

    /// Whether the fold `key` is open, `initial` until it is toggled.
    fn git_open(&self, key: &str, initial: bool) -> bool {
        self.git_folds.get(key).copied().unwrap_or(initial)
    }

    fn toggle_git_fold(
        &self,
        key: String,
        open: bool,
        cx: &Context<Self>,
    ) -> impl Fn(&gpui_kit::ClickEvent, &mut gpui_kit::Window, &mut gpui_kit::App) + 'static {
        cx.listener(move |this, _, _, cx| {
            this.git_folds.insert(key.clone(), !open);
            cx.notify();
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn render_git_group(
        &self,
        repo: &Repo<'_>,
        scope: &str,
        initial: bool,
        limit: usize,
        now_ms: i64,
        palette: &BeepPalette,
        cx: &Context<Self>,
    ) -> AnyElement {
        let key = format!("{scope}:{}", repo.key);
        let open = self.git_open(&key, initial);
        let all_key = format!("{key}:all");
        let all = self.git_open(&all_key, false);
        let glyph = if open {
            UiGlyph::ChevronDown
        } else {
            UiGlyph::ChevronRight
        };

        let mut head = control(ElementId::Name(key.clone().into()), false, palette)
            .w_full()
            .text_color(palette.fg)
            .child(icons::render_glyph(glyph, 10.0, palette.muted))
            .children(repo.project.map(swatch))
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(SharedString::from(repo.name.to_owned())),
            )
            .child(
                text(11.5, palette.muted).child(SharedString::from(repo.items.len().to_string())),
            );
        if repo.waiting > 0 {
            let needs = if repo.waiting == 1 { "needs" } else { "need" };
            head = head.child(
                text(11.5, palette.warn)
                    .child(SharedString::from(format!("{} {needs} you", repo.waiting))),
            );
        }
        head = head
            .child(div().flex_1())
            .on_click(self.toggle_git_fold(key, open, cx));
        if let Some(project) = repo.project {
            let project_id = project.id.clone();
            head = head.child(
                div()
                    .id(ElementId::Name(
                        format!("home-git-visit-{}", repo.key).into(),
                    ))
                    .child(icons::render_glyph(UiGlyph::Folder, 13.0, palette.muted))
                    .on_click(cx.listener(move |_, _, _, cx| {
                        cx.stop_propagation();
                        cx.emit(HomeViewEvent::OpenProject {
                            project_id: project_id.clone(),
                        });
                    })),
            );
        }

        let mut group = div().w_full().flex().flex_col().child(head);
        if !open {
            return group.into_any_element();
        }
        let shown = if all { repo.items.len() } else { limit };
        for &notice in repo.items.iter().take(shown) {
            group = group.child(self.render_git_row(
                notice,
                None,
                notice.updated_ms,
                now_ms,
                palette,
                cx,
            ));
        }
        let hidden = repo.items.len().saturating_sub(limit);
        if hidden > 0 {
            let label = if all {
                "Show fewer".to_owned()
            } else {
                format!("Show {hidden} more")
            };
            group = group.child(
                control(ElementId::Name(all_key.clone().into()), false, palette)
                    .self_start()
                    .ml(px(34.0))
                    .child(SharedString::from(label))
                    .on_click(self.toggle_git_fold(all_key, all, cx)),
            );
        }
        group.into_any_element()
    }

    /// A group per repository; the quiet ones of a crowded list share one line.
    fn render_git_groups(
        &self,
        kind: ForgeNoticeKind,
        items: &[&ForgeNotice],
        now_ms: i64,
        palette: &BeepPalette,
        cx: &Context<Self>,
    ) -> gpui_kit::Div {
        let filter = &self.git_filter;
        let repos = repo_groups(items, &self.projects);
        let limit = items_shown(repos.len());
        // What is folded in one search stays out of the next.
        let scope = format!(
            "{kind:?}:{:?}:{}:{}",
            filter.period,
            filter.needs_you,
            filter.query.trim()
        );
        // A narrowed list opens every repository, so each match shows.
        let (open, quiet): (Vec<_>, Vec<_>) = repos
            .iter()
            .partition(|repo| filter.narrows() || !starts_folded(repo, repos.len(), now_ms));

        let mut list = div().w_full().flex().flex_col().gap(px(12.0));
        for repo in open {
            list =
                list.child(self.render_git_group(repo, &scope, true, limit, now_ms, palette, cx));
        }
        if !quiet.is_empty() {
            let key = format!("{scope}:quiet");
            let shown = self.git_open(&key, false);
            let count: usize = quiet.iter().map(|repo| repo.items.len()).sum();
            let glyph = if shown {
                UiGlyph::ChevronDown
            } else {
                UiGlyph::ChevronRight
            };
            let noun = if quiet.len() == 1 {
                "quiet repository"
            } else {
                "quiet repositories"
            };
            list = list.child(
                control("home-git-quiet", false, palette)
                    .self_start()
                    .child(icons::render_glyph(glyph, 10.0, palette.muted))
                    .child(SharedString::from(format!("{} {noun}", quiet.len())))
                    .child(text(11.0, palette.dim).child(SharedString::from(format!(
                        "{count} open · no activity in 30 days"
                    ))))
                    .on_click(self.toggle_git_fold(key, shown, cx)),
            );
            if shown {
                for repo in quiet {
                    list = list.child(
                        self.render_git_group(repo, &scope, false, limit, now_ms, palette, cx),
                    );
                }
            }
        }
        list
    }

    pub(super) fn render_git_tab(
        &self,
        kind: ForgeNoticeKind,
        now_ms: i64,
        palette: &BeepPalette,
        cx: &Context<Self>,
    ) -> AnyElement {
        let filter = &self.git_filter;
        let items = shown_items(&self.forge_notices, kind, filter, self.git_sort, now_ms);
        let noun = match kind {
            ForgeNoticeKind::PullRequest => "pull request",
            ForgeNoticeKind::Issue | ForgeNoticeKind::Approval => "issue",
        };

        let mut column = div()
            .w_full()
            .px(px(16.0))
            .pt(px(8.0))
            .pb(px(18.0))
            .flex()
            .flex_col()
            .gap(px(12.0))
            .child(self.render_git_toolbar(kind, now_ms, palette, cx));

        if items.is_empty() {
            let empty = if filter.needs_you || !filter.query.trim().is_empty() {
                format!("No {noun}s match.")
            } else if filter.period == GitPeriod::All {
                format!("No open {noun}s.")
            } else {
                format!("No {noun} changed in that time.")
            };
            let any = self.forge_notices.iter().any(|notice| notice.kind == kind);
            let mut note = text(12.5, palette.muted)
                .py(px(20.0))
                .flex()
                .items_center()
                .gap(px(8.0))
                .child(SharedString::from(empty));
            if filter.narrows() && any {
                note = note.child(
                    control("home-git-show-all", false, palette)
                        .text_color(palette.fg)
                        .child("Show all")
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.git_search
                                .update(cx, |input, cx| input.set_value("", window, cx));
                            this.set_git_filter(GitFilter::default(), cx);
                        })),
                );
            }
            column = column.child(note);
        } else if self.git_sort == GitSort::Repository {
            column = column.child(self.render_git_groups(kind, &items, now_ms, palette, cx));
        } else {
            column = column.child(self.render_git_run(&items, now_ms, palette, cx));
        }

        div()
            .id("home-git-scroll")
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_y_scrollbar()
            .child(column)
            .into_any_element()
    }
}
