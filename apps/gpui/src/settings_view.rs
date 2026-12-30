//! The Settings sheet: its pages in groups on the left, the picked page's rows on the right.

use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Instant;

use beep_controller::controller::DesktopSetting;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::{
    AnyElement, AnyView, App, AppContext as _, Context, ElementId, Entity, FontWeight,
    InteractiveElement as _, IntoElement, ParentElement as _, Render, RenderOnce, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, Window, div, px, relative, rgb,
};

use crate::icons::{self, UiGlyph};
use crate::theme::{
    BeepPalette, CTL_HEIGHT_PX, RADIUS_MD, RADIUS_SM, RADIUS_XS, Skin, chrome_font, label,
    label_size, mono_font, sans_font,
};

/// Fixed height of the Settings right-column top breadcrumb bar (`44px`).
pub const SETTINGS_HEADER_HEIGHT_PX: f32 = 44.0;

/// Fixed width of the left Settings navigation column (`218px` from `.cc-set` in `center.css`).
pub const SETTINGS_RAIL_WIDTH_PX: f32 = 218.0;

/// Maximum width of the right Settings content column (`780px` from `.dset-page > section`).
pub const SETTINGS_MAX_WIDTH_PX: f32 = 780.0;

/// Default GPUI backend identifier displayed in Mesh settings.
pub const DEFAULT_GPUI_BACKEND: &str = "gpui-pre (0.3.0)";

/// Default plugin UI policy displayed in Mesh settings.
pub const DEFAULT_PLUGIN_UI_POLICY: &str = "OpenUI declarative trees";

/// Default local Whisper voice model summary.
pub const DEFAULT_VOICE_MODEL_LABEL: &str = "whisper-large-v3-turbo (local)";

/// Settings category displayed in the `218px` left navigation column.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum SettingsSection {
    #[default]
    General,
    Appearance,
    Usage,
    Computer,
    Machines,
    Agents,
    Routines,
    Voice,
    Credentials,
    Instructions,
    Skills,
    Plugins,
}

impl SettingsSection {
    /// The pages in the order the left pane lists them.
    pub const ALL: [Self; 12] = [
        Self::General,
        Self::Appearance,
        Self::Usage,
        Self::Computer,
        Self::Machines,
        Self::Agents,
        Self::Routines,
        Self::Voice,
        Self::Credentials,
        Self::Instructions,
        Self::Skills,
        Self::Plugins,
    ];

    pub const fn label(self) -> &'static str {
        match self {
            Self::General => "General",
            Self::Appearance => "Appearance",
            Self::Usage => "Usage",
            Self::Computer => "This computer",
            Self::Machines => "Machines",
            Self::Agents => "Agents",
            Self::Routines => "Routines",
            Self::Voice => "Voice",
            Self::Credentials => "Credentials",
            Self::Instructions => "Instructions",
            Self::Skills => "Skills",
            Self::Plugins => "Plugins",
        }
    }

    /// The heading a page sits under in the left pane.
    const fn group(self) -> &'static str {
        match self {
            Self::General | Self::Appearance | Self::Usage => "App",
            Self::Computer | Self::Machines => "Fleet",
            Self::Agents | Self::Routines | Self::Voice | Self::Credentials => "Agents",
            Self::Instructions | Self::Skills | Self::Plugins => "Extensions",
        }
    }

    /// The words search also finds a page by.
    const fn search_keywords(self) -> &'static str {
        match self {
            Self::General => "name updates version startup notifications",
            Self::Appearance => {
                "skin theme colors calm linear dark light layout panel pane dock right bottom sidebar"
            }
            Self::Usage => "spend cost tokens limits chart hours day week month billing",
            Self::Computer => "node data folder storage renderer runtime control",
            Self::Machines => "nodes devices mesh",
            Self::Agents => {
                "accounts login sign in models coding agents claude codex antigravity pi flsh openrouter zdr routing"
            }
            Self::Routines => "schedule repeat cron every prompt loop",
            Self::Voice => "voice speech whisper dictation shortcut push to talk option mic",
            Self::Credentials => "tokens keys api git hosts github forgejo gitea secrets",
            Self::Instructions => "agents.md claude.md prompt rules global",
            Self::Skills => "skill libraries sync packs",
            Self::Plugins => "extensions openui",
        }
    }

    const fn glyph(self) -> UiGlyph {
        match self {
            Self::General => UiGlyph::Settings,
            Self::Appearance => UiGlyph::Sliders,
            Self::Usage => UiGlyph::Timeline,
            Self::Computer => UiGlyph::Laptop,
            Self::Machines => UiGlyph::Machines,
            Self::Agents => UiGlyph::User,
            Self::Routines => UiGlyph::Refresh,
            Self::Voice => UiGlyph::Voice,
            Self::Credentials => UiGlyph::Key,
            Self::Instructions => UiGlyph::Book,
            Self::Skills => UiGlyph::Skill,
            Self::Plugins => UiGlyph::Plugin,
        }
    }
}

/// The rows search finds by title, under the page that shows them.
pub(crate) const SEARCHABLE_SETTING_ROWS: &[(SettingsSection, &str)] = &[
    (SettingsSection::General, "Launch at login"),
    (SettingsSection::General, "Window restoration"),
    (SettingsSection::General, "Coding agent notifications"),
    (SettingsSection::General, "Pull request notifications"),
    (SettingsSection::General, "Docker containers in Running"),
    (SettingsSection::General, "Sync coding agent skills"),
    (SettingsSection::General, "Project sync"),
    (SettingsSection::General, "Save files to"),
    (SettingsSection::General, "Update tools automatically"),
    (SettingsSection::General, "Update machines automatically"),
    (SettingsSection::General, "Developer mode"),
    (SettingsSection::General, "Keyboard shortcuts"),
    (SettingsSection::General, "Report a problem"),
    (SettingsSection::Appearance, "Theme"),
    (SettingsSection::Appearance, "Session panel"),
    (SettingsSection::Appearance, "Hide sidebar in conversations"),
    (SettingsSection::Computer, "Let Beep use this computer"),
    (SettingsSection::Computer, "Data folder"),
    (SettingsSection::Agents, "Zero Data Retention (ZDR)"),
    (SettingsSection::Agents, "Agent defaults and routing"),
    (SettingsSection::Voice, "Dictation model"),
    (SettingsSection::Voice, "Push-to-talk dictation"),
];

/// Summary row for a connected coding harness shown under `Accounts`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HarnessAccountSummary {
    pub id: String,
    pub name: String,
    pub connected: bool,
    pub status_label: String,
    pub default_model: String,
}

/// Summary row for an installed skill pack shown under `Skills`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillPackSummary {
    pub name: String,
    pub scope: String,
    pub description: String,
}

/// Where the session panel opens: beside the conversation or below it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum PanelDock {
    #[default]
    Right,
    Bottom,
}

/// Snapshot state rendered by the multi-section Beep Settings view.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SettingsState {
    pub active_section: SettingsSection,
    pub dark_theme: bool,
    pub skin: Skin,
    /// A conversation has the whole window until the sidebar is asked for.
    pub hide_sidebar_in_chats: bool,
    /// Where files, changes and terminals open.
    pub panel: PanelDock,
    pub launch_at_login: bool,
    pub agent_notifications: bool,
    pub forge_notifications: bool,
    pub node_auto_update: bool,
    pub developer: bool,
    pub window_restoration: bool,
    pub accounts: Vec<HarnessAccountSummary>,
    pub api_routing_mode: String,
    pub openrouter_zdr_only: bool,
    pub quantizations: Vec<String>,
    pub instructions_preview: String,
    pub language: Option<String>,
    pub mistral: bool,
    pub skills_sync_enabled: bool,
    pub project_sync: bool,
    pub docker_containers: bool,
    pub tool_updates: bool,
    pub skills: Vec<SkillPackSummary>,
    pub voice_model_label: String,
    pub voice_model_ready: bool,
    pub push_to_talk: bool,
    pub push_to_talk_shortcut: String,
    pub data_folder: PathBuf,
    pub save_folder: Option<PathBuf>,
    pub save_folder_picked: bool,
    pub use_computer: bool,
    pub local_node_status: String,
    pub machines_count: usize,
    pub gpui_backend: String,
    pub plugin_ui_policy: String,
}

impl SettingsState {
    /// Creates a `SettingsState` with default multi-section summaries, Phase 1 GPUI backend,
    /// and OpenUI plugin defaults.
    pub fn new(dark_theme: bool, data_folder: PathBuf) -> Self {
        Self {
            active_section: SettingsSection::General,
            dark_theme,
            skin: Skin::current(),
            hide_sidebar_in_chats: true,
            panel: PanelDock::default(),
            launch_at_login: false,
            agent_notifications: true,
            forge_notifications: true,
            node_auto_update: true,
            developer: false,
            window_restoration: true,
            accounts: Self::default_accounts(),
            api_routing_mode: "Loading".into(),
            openrouter_zdr_only: false,
            quantizations: Vec::new(),
            instructions_preview: String::new(),
            language: None,
            mistral: false,
            skills_sync_enabled: false,
            project_sync: false,
            docker_containers: true,
            tool_updates: true,
            skills: Vec::new(),
            voice_model_label: DEFAULT_VOICE_MODEL_LABEL.to_owned(),
            voice_model_ready: true,
            push_to_talk: false,
            push_to_talk_shortcut: "Hold F8".to_owned(),
            data_folder,
            save_folder: dirs::download_dir(),
            save_folder_picked: false,
            use_computer: true,
            local_node_status: "Embedded desktop node · online".to_owned(),
            machines_count: 1,
            gpui_backend: DEFAULT_GPUI_BACKEND.to_owned(),
            plugin_ui_policy: DEFAULT_PLUGIN_UI_POLICY.to_owned(),
        }
    }

    /// Default coding agent harnesses (`Claude`, `Codex`, `Antigravity`, `Pi`, `Flsh`).
    pub fn default_accounts() -> Vec<HarnessAccountSummary> {
        [
            ("claude", "Claude"),
            ("codex", "Codex"),
            ("agy", "Antigravity"),
            ("pi", "Pi"),
            ("flsh", "Flsh"),
        ]
        .into_iter()
        .map(|(id, name)| HarnessAccountSummary {
            id: id.into(),
            name: name.into(),
            connected: false,
            status_label: "Unavailable".into(),
            default_model: "Unknown".into(),
        })
        .collect()
    }

    /// Human-readable active theme label (`"Dark"` or `"Light"`).
    pub const fn theme_label(&self) -> &'static str {
        if self.dark_theme { "Dark" } else { "Light" }
    }
}

impl Default for SettingsState {
    fn default() -> Self {
        Self::new(true, PathBuf::from("/srv/beep-data"))
    }
}

/// Callback invoked when switching the active Settings category in the left rail.
pub type SelectSettingsSectionCallback = Rc<dyn Fn(SettingsSection, &mut Window, &mut App)>;

/// Callback invoked when the user flips a boolean setting.
pub type SettingsToggleCallback = Rc<dyn Fn(bool, &mut Window, &mut App)>;

/// Callback invoked when the user switches between Dark and Light themes.
pub type SettingsPanelCallback = Rc<dyn Fn(PanelDock, &mut Window, &mut App)>;
pub type SettingsLookCallback = Rc<dyn Fn(Skin, bool, &mut Window, &mut App)>;

/// Callback invoked when the user opens a local folder or file path.
pub type SettingsAction = Rc<dyn Fn(&mut Window, &mut App)>;
pub type SettingsOpenPathCallback = Rc<dyn Fn(PathBuf, &mut Window, &mut App)>;

/// Interactive callbacks emitted by [`render_settings_view`].
pub struct SettingsHandlers {
    pub on_select_section: SelectSettingsSectionCallback,
    pub on_set_look: SettingsLookCallback,
    pub on_toggle_hide_sidebar: SettingsToggleCallback,
    pub on_set_panel: SettingsPanelCallback,
    pub on_toggle_launch_at_login: SettingsToggleCallback,
    pub on_toggle_notifications: SettingsToggleCallback,
    pub on_toggle_forge_notifications: SettingsToggleCallback,
    pub on_toggle_node_auto_update: SettingsToggleCallback,
    pub on_toggle_developer: SettingsToggleCallback,
    pub on_toggle_window_restoration: Option<SettingsToggleCallback>,
    pub on_toggle_zdr_only: Option<SettingsToggleCallback>,
    /// Saves a choice every machine shares.
    pub on_shared: Rc<dyn Fn(DesktopSetting)>,
    pub on_shortcuts: Option<SettingsAction>,
    pub on_machines: Option<SettingsAction>,
    pub on_language: Option<Rc<dyn Fn(Option<String>)>>,
    pub on_toggle_push_to_talk: Option<SettingsToggleCallback>,
    pub on_open_data_folder: Option<SettingsOpenPathCallback>,
    pub on_plugins: Option<SettingsAction>,
    pub on_manage: Option<SettingsAction>,
    pub on_sign_in: Option<SettingsAction>,
    pub on_report: Option<SettingsAction>,
    pub on_edit_instructions: Option<SettingsAction>,
    pub on_choose_save_folder: Option<SettingsAction>,
    pub on_reset_save_folder: Option<SettingsAction>,
    pub on_toggle_use_computer: Option<SettingsToggleCallback>,
}

impl SettingsHandlers {
    /// No-op callbacks for read-only previews and unit tests.
    pub fn noop() -> Self {
        Self {
            on_select_section: Rc::new(|_, _, _| {}),
            on_set_look: Rc::new(|_, _, _, _| {}),
            on_toggle_hide_sidebar: Rc::new(|_, _, _| {}),
            on_set_panel: Rc::new(|_, _, _| {}),
            on_toggle_launch_at_login: Rc::new(|_, _, _| {}),
            on_toggle_notifications: Rc::new(|_, _, _| {}),
            on_toggle_forge_notifications: Rc::new(|_, _, _| {}),
            on_toggle_node_auto_update: Rc::new(|_, _, _| {}),
            on_toggle_developer: Rc::new(|_, _, _| {}),
            on_toggle_window_restoration: None,
            on_toggle_zdr_only: None,
            on_shared: Rc::new(|_| {}),
            on_shortcuts: None,
            on_machines: None,
            on_language: None,
            on_toggle_push_to_talk: None,
            on_open_data_folder: None,
            on_plugins: None,
            on_manage: None,
            on_sign_in: None,
            on_report: None,
            on_edit_instructions: None,
            on_choose_save_folder: None,
            on_reset_save_folder: None,
            on_toggle_use_computer: None,
        }
    }
}

/// Props required to render the multi-section Beep Settings shell.
pub struct SettingsViewProps<'a> {
    pub state: &'a SettingsState,
    pub palette: &'a BeepPalette,
    pub handlers: SettingsHandlers,
    /// The Credentials section, while it shows.
    pub credentials: Option<AnyView>,
    /// The Routines section, while it shows.
    pub routines: Option<AnyView>,
    /// The Usage section, while it shows.
    pub usage: Option<AnyView>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum SettingsNavEntry {
    Section(SettingsSection),
    SettingRow {
        section: SettingsSection,
        title: &'static str,
    },
}

fn words_match(text: &str, query: &str) -> bool {
    let text_lower = text.to_ascii_lowercase();
    let words: Vec<&str> = text_lower
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect();
    query
        .to_ascii_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|q| !q.is_empty())
        .all(|q| words.iter().any(|w| w.starts_with(q)))
}

/// Filters left-navigation entries by `query`, matching `searchEntries` in `settings-nav.ts`:
/// section names first, then individual setting row titles, then section keyword matches.
fn filter_settings_nav_entries(query: &str) -> Vec<SettingsNavEntry> {
    let trimmed = query.trim();
    if trimmed.is_empty() {
        return SettingsSection::ALL
            .into_iter()
            .map(SettingsNavEntry::Section)
            .collect();
    }

    let mut entries = Vec::new();
    for section in SettingsSection::ALL {
        if words_match(section.label(), trimmed) {
            entries.push(SettingsNavEntry::Section(section));
        }
    }
    for &(section, title) in SEARCHABLE_SETTING_ROWS {
        if words_match(title, trimmed) {
            entries.push(SettingsNavEntry::SettingRow { section, title });
        }
    }
    for section in SettingsSection::ALL {
        if !words_match(section.label(), trimmed)
            && words_match(
                &format!("{} {}", section.label(), section.search_keywords()),
                trimmed,
            )
        {
            entries.push(SettingsNavEntry::Section(section));
        }
    }
    entries
}

/// The Settings sheet: the pages on the left, the picked one on the right.
pub fn render_settings_view(props: SettingsViewProps<'_>) -> AnyElement {
    let palette = *props.palette;
    let state = props.state;

    let left_nav = SettingsNavColumn {
        active_section: state.active_section,
        palette,
        on_select: Rc::clone(&props.handlers.on_select_section),
    };
    let right_column = div()
        .flex_1()
        .min_w_0()
        .min_h_0()
        .h_full()
        .flex()
        .flex_col()
        .child(render_right_header(state.active_section, &palette))
        .child(render_active_section_pane(
            state,
            &palette,
            &props.handlers,
            props.credentials,
            props.routines,
            props.usage,
        ));

    div()
        .id("settings-sheet")
        .occlude()
        .w(px(1040.0))
        .max_w(relative(0.92))
        .h(px(720.0))
        .max_h(relative(0.88))
        .rounded(px(RADIUS_MD))
        .border_1()
        .border_color(palette.fg.opacity(0.16))
        .bg(palette.bg_base)
        .shadow_lg()
        .overflow_hidden()
        .flex()
        .child(left_nav)
        .child(right_column)
        .into_any_element()
}

struct SettingsNavViewState {
    input: Entity<InputState>,
    active_section: SettingsSection,
    palette: BeepPalette,
    on_select: SelectSettingsSectionCallback,
    _sub: Subscription,
}

impl SettingsNavViewState {
    fn new(
        window: &mut Window,
        cx: &mut Context<Self>,
        col: &SettingsNavColumn,
    ) -> SettingsNavViewState {
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("Search settings"));
        let on_select_enter = Rc::clone(&col.on_select);
        let sub = cx.subscribe_in(
            &input,
            window,
            move |this, state, event: &InputEvent, window, cx| match event {
                InputEvent::Change => {
                    cx.notify();
                }
                InputEvent::PressEnter { .. } => {
                    let query = state.read(cx).value().to_string();
                    let entries = filter_settings_nav_entries(&query);
                    if let Some(first) = entries.first() {
                        let target = match first {
                            SettingsNavEntry::Section(sec) => *sec,
                            SettingsNavEntry::SettingRow { section, .. } => *section,
                        };
                        state.update(cx, |s, cx| s.clean(window, cx));
                        (this.on_select)(target, window, cx);
                        let _ = &on_select_enter;
                    }
                }
                _ => {}
            },
        );

        Self {
            input,
            active_section: col.active_section,
            palette: col.palette,
            on_select: Rc::clone(&col.on_select),
            _sub: sub,
        }
    }
}

impl Render for SettingsNavViewState {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = self.palette;
        let query = self.input.read(cx).value().to_string();
        let searching = !query.trim().is_empty();
        let entries = filter_settings_nav_entries(&query);

        let title = div()
            .px(px(10.0))
            .mb(px(10.0))
            .font_family(sans_font())
            .font_weight(FontWeight::SEMIBOLD)
            .text_size(px(14.0))
            .text_color(palette.fg)
            .child("Settings");

        let mut find_box = div()
            .mx(px(2.0))
            .mb(px(10.0))
            .h(px(30.0))
            .pl(px(9.0))
            .pr(px(8.0))
            .rounded(px(RADIUS_SM))
            .border_1()
            .border_color(palette.border)
            .bg(palette.code_background())
            .flex()
            .items_center()
            .gap(px(7.0))
            .child(icons::render_glyph(UiGlyph::Search, 13.0, palette.muted))
            .child(
                div().flex_1().min_w_0().child(
                    Input::new(&self.input)
                        .appearance(false)
                        .bordered(false)
                        .focus_bordered(false)
                        .cleanable(searching)
                        .w_full()
                        .font_family(chrome_font())
                        .text_size(px(12.0))
                        .text_color(palette.fg),
                ),
            );

        if !searching {
            find_box = find_box.child(render_kbd_chip("/", &palette));
        }

        let mut pages = div().w_full().flex().flex_col().gap(px(2.0));
        let mut last_group = None;

        if entries.is_empty() {
            pages = pages.child(
                div()
                    .px(px(10.0))
                    .py(px(6.0))
                    .font_family(chrome_font())
                    .text_size(px(11.5))
                    .text_color(palette.muted)
                    .child("No settings match."),
            );
        } else {
            for entry in entries {
                match entry {
                    SettingsNavEntry::Section(section) => {
                        if !searching && last_group != Some(section.group()) {
                            pages = pages.child(
                                div()
                                    .px(px(10.0))
                                    .pt(px(if last_group.is_none() { 2.0 } else { 12.0 }))
                                    .pb(px(4.0))
                                    .font_family(chrome_font())
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_size(px(label_size()))
                                    .text_color(palette.dim)
                                    .child(label(section.group())),
                            );
                            last_group = Some(section.group());
                        }
                        let active = !searching && section == self.active_section;
                        let cb = Rc::clone(&self.on_select);
                        let input = self.input.clone();
                        let item_id = ElementId::Name(SharedString::from(format!(
                            "settings-nav-{}",
                            section.label().to_ascii_lowercase()
                        )));

                        let active_bg = palette.selection();
                        let icon_color = if active { palette.fg } else { palette.muted };
                        let label_color = if active {
                            palette.fg
                        } else {
                            palette.fg.opacity(0.86)
                        };

                        let row = div()
                            .id(item_id)
                            .w_full()
                            .py(px(4.0))
                            .px(px(10.0))
                            .rounded(px(RADIUS_XS))
                            .bg(if active {
                                active_bg
                            } else {
                                palette.frame.opacity(0.0)
                            })
                            .cursor_pointer()
                            .hover(move |s| if active { s } else { s.bg(palette.bg_hover) })
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .on_click(move |_, window, cx| {
                                if searching {
                                    input.update(cx, |s, cx| s.clean(window, cx));
                                }
                                cb(section, window, cx);
                            })
                            .child(icons::render_glyph(section.glyph(), 14.0, icon_color))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .font_family(sans_font())
                                    .font_weight(FontWeight::NORMAL)
                                    .text_size(px(13.0))
                                    .text_color(label_color)
                                    .child(section.label()),
                            );

                        pages = pages.child(row);
                    }
                    SettingsNavEntry::SettingRow { section, title } => {
                        let cb = Rc::clone(&self.on_select);
                        let input = self.input.clone();
                        let item_id = ElementId::Name(SharedString::from(format!(
                            "settings-search-row-{}-{}",
                            section.label().to_ascii_lowercase(),
                            title.to_ascii_lowercase().replace(' ', "-")
                        )));

                        pages = pages.child(
                            div()
                                .id(item_id)
                                .w_full()
                                .py(px(6.0))
                                .px(px(10.0))
                                .rounded(px(RADIUS_XS))
                                .cursor_pointer()
                                .hover(move |s| s.bg(palette.bg_hover))
                                .flex()
                                .items_center()
                                .gap(px(8.0))
                                .on_click(move |_, window, cx| {
                                    input.update(cx, |s, cx| s.clean(window, cx));
                                    cb(section, window, cx);
                                })
                                .child(icons::render_glyph(section.glyph(), 14.0, palette.muted))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .truncate()
                                        .font_family(sans_font())
                                        .text_size(px(13.0))
                                        .text_color(palette.fg)
                                        .child(title),
                                )
                                .child(
                                    div()
                                        .flex_shrink_0()
                                        .font_family(sans_font())
                                        .text_size(px(11.0))
                                        .text_color(palette.muted)
                                        .child(section.label()),
                                ),
                        );
                    }
                }
            }
        }

        let footer = div()
            .w_full()
            .pt(px(10.0))
            .px(px(10.0))
            .font_family(sans_font())
            .text_size(px(11.5))
            .text_color(palette.muted)
            .child(concat!("Beep desktop ", env!("CARGO_PKG_VERSION")));

        div()
            .w(px(SETTINGS_RAIL_WIDTH_PX))
            .flex_shrink_0()
            .h_full()
            .py(px(14.0))
            .px(px(8.0))
            .bg(palette.frame.opacity(0.6))
            .flex()
            .flex_col()
            .child(title)
            .child(find_box)
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scrollbar()
                    .id("settings-rail")
                    .child(pages),
            )
            .child(footer)
    }
}

#[derive(IntoElement)]
struct SettingsNavColumn {
    active_section: SettingsSection,
    palette: BeepPalette,
    on_select: SelectSettingsSectionCallback,
}

impl RenderOnce for SettingsNavColumn {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let nav = window.use_keyed_state("settings-nav-column", cx, |window, cx| {
            SettingsNavViewState::new(window, cx, &self)
        });
        nav.update(cx, |view, _| {
            view.active_section = self.active_section;
            view.palette = self.palette;
            view.on_select = self.on_select;
        });
        nav
    }
}

fn render_kbd_chip(text: &str, palette: &BeepPalette) -> AnyElement {
    div()
        .flex_shrink_0()
        .px(px(5.0))
        .rounded(px(RADIUS_XS))
        .border_1()
        .border_color(palette.border)
        .bg(palette.dark_tint(0.04, palette.bg_elevated))
        .font_family(chrome_font())
        .text_size(px(10.5))
        .line_height(px(16.0))
        .text_color(palette.dim)
        .child(SharedString::from(text.to_owned()))
        .into_any_element()
}

fn render_right_header(active_section: SettingsSection, palette: &BeepPalette) -> AnyElement {
    div()
        .min_h(px(SETTINGS_HEADER_HEIGHT_PX))
        .flex_shrink_0()
        .w_full()
        .px(px(24.0))
        .pt(px(14.0))
        .pb(px(6.0))
        .flex()
        .items_center()
        .justify_between()
        .gap(px(12.0))
        .child(
            div().min_w_0().flex().items_baseline().gap(px(10.0)).child(
                div()
                    .flex_shrink_0()
                    .font_family(sans_font())
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_size(px(14.0))
                    .text_color(palette.fg)
                    .child(active_section.label()),
            ),
        )
        .child(render_kbd_chip("esc", palette))
        .into_any_element()
}

fn render_active_section_pane(
    state: &SettingsState,
    palette: &BeepPalette,
    handlers: &SettingsHandlers,
    credentials: Option<AnyView>,
    routines: Option<AnyView>,
    usage: Option<AnyView>,
) -> AnyElement {
    let content = match state.active_section {
        SettingsSection::General => render_general_section(state, palette, handlers),
        SettingsSection::Appearance => render_appearance_section(state, palette, handlers),
        SettingsSection::Usage => div().children(usage).into_any_element(),
        SettingsSection::Computer => render_computer_section(state, palette, handlers),
        SettingsSection::Machines => render_machines_section(state, palette, handlers),
        SettingsSection::Agents => sections([
            render_accounts_section(state, palette, handlers),
            render_providers_section(state, palette, handlers),
        ]),
        SettingsSection::Routines => div().children(routines).into_any_element(),
        SettingsSection::Voice => render_voice_section(state, palette, handlers),
        SettingsSection::Credentials => div().children(credentials).into_any_element(),
        SettingsSection::Instructions => render_instructions_section(state, palette, handlers),
        SettingsSection::Skills => render_skills_section(state, palette, handlers),
        SettingsSection::Plugins => render_plugins_section(state, palette, handlers),
    };

    let column = div()
        .w_full()
        .max_w(px(SETTINGS_MAX_WIDTH_PX))
        .px(px(24.0))
        .pt(px(16.0))
        .pb(px(24.0))
        .flex()
        .flex_col()
        .gap(px(16.0))
        .child(content);

    div()
        .flex_1()
        .min_h_0()
        .min_w_0()
        .overflow_y_scrollbar()
        .id("settings-view-scroll")
        .child(column)
        .into_any_element()
}

fn sections(groups: impl IntoIterator<Item = AnyElement>) -> AnyElement {
    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(16.0))
        .children(groups)
        .into_any_element()
}

/// A row's button. It does nothing without an action.
fn render_action(
    id: &'static str,
    name: &'static str,
    palette: &BeepPalette,
    action: Option<SettingsAction>,
) -> AnyElement {
    let palette = *palette;
    let button = div()
        .id(id)
        .h(px(CTL_HEIGHT_PX))
        .px(px(10.0))
        .rounded(px(RADIUS_SM))
        .bg(palette.fg.opacity(0.07))
        .flex()
        .items_center()
        .font_family(chrome_font())
        .font_weight(FontWeight::MEDIUM)
        .text_size(px(11.5))
        .text_color(palette.fg)
        .child(name);

    match action {
        Some(action) => button
            .cursor_pointer()
            .hover(move |s| s.bg(palette.fg.opacity(0.13)))
            .on_click(move |_, window, cx| action(window, cx))
            .into_any_element(),
        None => button.opacity(0.5).into_any_element(),
    }
}

/// A switch for a choice every machine shares.
fn render_shared_switch(
    id: &'static str,
    title: &str,
    [on, off]: [&str; 2],
    enabled: bool,
    setting: fn(bool) -> DesktopSetting,
    palette: &BeepPalette,
    handlers: &SettingsHandlers,
) -> AnyElement {
    let save = Rc::clone(&handlers.on_shared);

    render_switch_row(
        id,
        title,
        if enabled { on } else { off },
        enabled,
        palette,
        Rc::new(move |enabled, _, _| save(setting(enabled))),
    )
}

fn render_general_section(
    state: &SettingsState,
    palette: &BeepPalette,
    handlers: &SettingsHandlers,
) -> AnyElement {
    let restore: SettingsToggleCallback = handlers
        .on_toggle_window_restoration
        .clone()
        .unwrap_or_else(|| Rc::new(|_, _, _| {}));
    let group =
        |title: &str, rows: Vec<AnyElement>| render_st_group(title, setting_rows(rows), palette);

    sections([
        group(
            "Startup",
            vec![
                render_switch_row(
                    "settings-launch-at-login",
                    "Launch at login",
                    "Keep Beep in the tray after a restart",
                    state.launch_at_login,
                    palette,
                    Rc::clone(&handlers.on_toggle_launch_at_login),
                ),
                render_switch_row(
                    "settings-window-restoration",
                    "Window restoration",
                    "Reopen your projects and conversations where they were",
                    state.window_restoration,
                    palette,
                    restore,
                ),
            ],
        ),
        group(
            "Notifications",
            vec![
                render_switch_row(
                    "settings-agent-notifications",
                    "Coding agent notifications",
                    if state.agent_notifications {
                        "When a coding agent asks something or finishes a turn"
                    } else {
                        "Coding agents only show under Waiting"
                    },
                    state.agent_notifications,
                    palette,
                    Rc::clone(&handlers.on_toggle_notifications),
                ),
                render_switch_row(
                    "settings-forge-notifications",
                    "Pull request notifications",
                    if state.forge_notifications {
                        "When someone asks for your review or assigns you a pull request or issue"
                    } else {
                        "Review requests and assignments only show on Home"
                    },
                    state.forge_notifications,
                    palette,
                    Rc::clone(&handlers.on_toggle_forge_notifications),
                ),
            ],
        ),
        group(
            "Sessions",
            vec![
                render_shared_switch(
                    "settings-docker",
                    "Docker containers in Running",
                    [
                        "Sessions list the containers their agent starts, with their ports. Applies to new sessions.",
                        "Sessions list only their own processes. Applies to new sessions.",
                    ],
                    state.docker_containers,
                    DesktopSetting::DockerContainers,
                    palette,
                    handlers,
                ),
                render_shared_switch(
                    "settings-skills-sync",
                    "Sync coding agent skills",
                    [
                        "Keep your coding agent skills in sync across your machines.",
                        "Skill syncing is paused on all your machines. Existing files stay in place.",
                    ],
                    state.skills_sync_enabled,
                    DesktopSetting::SkillSync,
                    palette,
                    handlers,
                ),
            ],
        ),
        group(
            "Files",
            vec![
                render_shared_switch(
                    "settings-project-sync",
                    "Project sync",
                    [
                        "Sync projects across all your machines, in place of Syncthing. Turning off keeps existing files in place.",
                        "Paused for every project on all machines. Turn on to reconcile your projects.",
                    ],
                    state.project_sync,
                    DesktopSetting::ProjectSync,
                    palette,
                    handlers,
                ),
                {
                    let note = state
                        .save_folder
                        .as_ref()
                        .map_or_else(|| "No folder".to_owned(), |p| p.display().to_string());
                    let mut actions = div().flex().items_center().gap(px(6.0));
                    if state.save_folder_picked {
                        actions = actions.child(render_action(
                            "settings-use-downloads",
                            "Use Downloads",
                            palette,
                            handlers.on_reset_save_folder.clone(),
                        ));
                    }
                    actions = actions.child(render_action(
                        "settings-choose-save-folder",
                        "Choose…",
                        palette,
                        handlers.on_choose_save_folder.clone(),
                    ));
                    render_row_shell("Save files to", &note, actions.into_any_element(), palette)
                },
            ],
        ),
        group(
            "Updates",
            vec![
                render_shared_switch(
                    "settings-tool-updates",
                    "Update tools automatically",
                    [
                        "Each machine installs patch releases of gh, teacli, flsh and its coding agents once its agents are idle. Minor and major releases wait for you on Machines.",
                        "Every tool update waits for you on Machines.",
                    ],
                    state.tool_updates,
                    DesktopSetting::ToolUpdates,
                    palette,
                    handlers,
                ),
                render_switch_row(
                    "settings-node-auto-update",
                    "Update machines automatically",
                    if state.node_auto_update {
                        "Each machine updates beep-node when it is seen online, after its agents finish their turns"
                    } else {
                        "A notification says when a machine is behind"
                    },
                    state.node_auto_update,
                    palette,
                    Rc::clone(&handlers.on_toggle_node_auto_update),
                ),
                render_switch_row(
                    "settings-developer-mode",
                    "Developer mode",
                    if state.developer {
                        "Updates to every release, patches included"
                    } else {
                        "Updates to minor releases only"
                    },
                    state.developer,
                    palette,
                    Rc::clone(&handlers.on_toggle_developer),
                ),
            ],
        ),
        group(
            "Help",
            vec![
                render_row_shell(
                    "Keyboard shortcuts",
                    "Every shortcut, by where it works",
                    render_action(
                        "open-shortcuts",
                        "Show…",
                        palette,
                        handlers.on_shortcuts.clone(),
                    ),
                    palette,
                ),
                render_row_shell(
                    "Report a problem",
                    "Collect logs from your machines and send them to us",
                    render_action(
                        "report-problem",
                        "Report…",
                        palette,
                        handlers.on_report.clone(),
                    ),
                    palette,
                ),
            ],
        ),
    ])
}

fn render_appearance_section(
    state: &SettingsState,
    palette: &BeepPalette,
    handlers: &SettingsHandlers,
) -> AnyElement {
    setting_rows([
        render_look_row(state, palette, Rc::clone(&handlers.on_set_look)),
        render_panel_row(state.panel, palette, Rc::clone(&handlers.on_set_panel)),
        render_switch_row(
            "settings-hide-sidebar",
            "Hide sidebar in conversations",
            "A conversation you open gets the whole window",
            state.hide_sidebar_in_chats,
            palette,
            Rc::clone(&handlers.on_toggle_hide_sidebar),
        ),
    ])
}

fn render_machines_section(
    state: &SettingsState,
    palette: &BeepPalette,
    handlers: &SettingsHandlers,
) -> AnyElement {
    let linked = match state.machines_count {
        0 => "None linked yet".to_owned(),
        1 => "1 machine linked".to_owned(),
        count => format!("{count} machines linked"),
    };

    setting_rows([render_row_shell(
        "Your machines",
        &linked,
        render_action(
            "open-machines",
            "Show…",
            palette,
            handlers.on_machines.clone(),
        ),
        palette,
    )])
}

fn render_accounts_section(
    state: &SettingsState,
    palette: &BeepPalette,
    handlers: &SettingsHandlers,
) -> AnyElement {
    let mut rows = Vec::new();

    if let Some(open) = handlers.on_sign_in.clone() {
        rows.push(render_row_shell(
            "Machine sign-in",
            "Use an agent’s sign-in flow on a connected computer.",
            render_action("machine-sign-in", "Sign in…", palette, Some(open)),
            palette,
        ));
    }
    for account in &state.accounts {
        let dot_color = if account.connected {
            palette.ok
        } else {
            palette.dim
        };

        let leading = div()
            .w(px(28.0))
            .h(px(28.0))
            .flex_shrink_0()
            .rounded(px(RADIUS_XS))
            .border_1()
            .border_color(palette.border)
            .bg(palette.bg_elevated)
            .flex()
            .items_center()
            .justify_center()
            .child(icons::render_harness_icon_sized(&account.id, 15.0, palette));

        let badge = div()
            .flex()
            .items_center()
            .gap(px(8.0))
            .child(render_mono_pill(&account.default_model, palette))
            .child(
                div()
                    .px(px(7.0))
                    .py(px(2.0))
                    .rounded(px(RADIUS_XS))
                    .border_1()
                    .border_color(if account.connected {
                        palette.ok.opacity(0.32)
                    } else {
                        palette.border
                    })
                    .bg(if account.connected {
                        palette.ok.opacity(0.10)
                    } else {
                        palette.dark_tint(0.03, palette.bg_elevated)
                    })
                    .flex()
                    .items_center()
                    .gap(px(5.0))
                    .child(div().w(px(6.0)).h(px(6.0)).rounded_full().bg(dot_color))
                    .child(
                        div()
                            .font_family(chrome_font())
                            .text_size(px(11.0))
                            .text_color(if account.connected {
                                palette.fg
                            } else {
                                palette.muted
                            })
                            .child(if account.connected {
                                "Saved"
                            } else {
                                "None saved"
                            }),
                    ),
            );

        rows.push(render_row_with_leading(
            Some(leading.into_any_element()),
            &account.name,
            &account.status_label,
            badge.into_any_element(),
            palette,
        ));
    }

    render_st_group("Coding agent accounts", setting_rows(rows), palette)
}

fn render_providers_section(
    state: &SettingsState,
    palette: &BeepPalette,
    handlers: &SettingsHandlers,
) -> AnyElement {
    let zdr_cb: SettingsToggleCallback = handlers
        .on_toggle_zdr_only
        .clone()
        .unwrap_or_else(|| Rc::new(|_, _, _| {}));

    let sort_cards = div()
        .flex()
        .flex_wrap()
        .gap(px(6.0))
        .children(
            ["Default", "Price", "Throughput", "Latency"]
                .into_iter()
                .map(|mode| {
                    let active = state.api_routing_mode.eq_ignore_ascii_case(mode)
                        || (mode == "Default"
                            && (state.api_routing_mode.is_empty()
                                || state.api_routing_mode.eq_ignore_ascii_case("auto")));
                    div()
                        .px(px(10.0))
                        .py(px(5.0))
                        .rounded(px(RADIUS_XS))
                        .border_1()
                        .border_color(if active {
                            palette.accent
                        } else {
                            palette.border
                        })
                        .bg(if active {
                            palette.accent.opacity(0.12)
                        } else {
                            palette.bg_surface
                        })
                        .font_family(chrome_font())
                        .text_size(px(11.5))
                        .text_color(if active { palette.fg } else { palette.muted })
                        .child(mode)
                }),
        )
        .into_any_element();

    let priority_control = if state.quantizations.is_empty() {
        render_mono_pill("Any precision", palette)
    } else {
        let mut chain = div()
            .flex()
            .flex_wrap()
            .items_center()
            .justify_end()
            .gap(px(4.0));
        for (idx, provider) in state.quantizations.iter().enumerate() {
            if idx > 0 {
                chain = chain.child(
                    div()
                        .font_family(chrome_font())
                        .text_size(px(10.5))
                        .text_color(palette.dim)
                        .child("->"),
                );
            }
            chain = chain.child(render_mono_pill(provider, palette));
        }
        chain.into_any_element()
    };

    let mut rows = vec![
        render_row_shell(
            "Provider sorting",
            "How Flsh sorts OpenRouter providers.",
            sort_cards,
            palette,
        ),
        render_switch_row(
            "settings-openrouter-zdr",
            "Flsh · Zero Data Retention (ZDR)",
            "Require zero data retention for Flsh requests through OpenRouter.",
            state.openrouter_zdr_only,
            palette,
            zdr_cb,
        ),
        render_row_shell(
            "Quantizations",
            "Allowed weight precisions for Flsh requests through OpenRouter.",
            priority_control,
            palette,
        ),
    ];

    if let Some(open) = handlers.on_manage.clone() {
        rows.push(render_row_shell(
            "Agent defaults and routing",
            "Choose default models, sorting and allowed precisions.",
            render_action("edit-routing", "Edit…", palette, Some(open)),
            palette,
        ));
    }
    render_st_group("OpenRouter & routing", setting_rows(rows), palette)
}

fn render_instructions_section(
    state: &SettingsState,
    palette: &BeepPalette,
    handlers: &SettingsHandlers,
) -> AnyElement {
    let edit = render_action(
        "edit-instructions",
        "Open…",
        palette,
        handlers.on_edit_instructions.clone(),
    );
    let path_rows = [render_row_shell(
        "Global instructions",
        "One text for every coding agent, with its versions, written into each agent's file on your machines",
        edit,
        palette,
    )];

    let preview_box = div()
        .w_full()
        .mt(px(4.0))
        .p(px(12.0))
        .rounded(px(RADIUS_SM))
        .bg(palette.code_background())
        .font_family(mono_font())
        .font_weight(FontWeight::NORMAL)
        .text_size(px(12.0))
        .line_height(px(19.0))
        .text_color(palette.fg)
        .child(SharedString::from(
            if state.instructions_preview.trim().is_empty() {
                "No custom global instructions configured yet.".to_owned()
            } else {
                state.instructions_preview.clone()
            },
        ));

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(16.0))
        .child(render_st_group(
            "Your rules for every agent",
            setting_rows(path_rows),
            palette,
        ))
        .child(render_st_group(
            "Active rules preview",
            preview_box.into_any_element(),
            palette,
        ))
        .into_any_element()
}

fn render_skills_section(
    state: &SettingsState,
    palette: &BeepPalette,
    handlers: &SettingsHandlers,
) -> AnyElement {
    let mut skill_rows = Vec::new();
    if let Some(open) = handlers.on_manage.clone() {
        skill_rows.push(render_row_shell(
            "Manage libraries",
            "Add repositories and choose which skills to install.",
            render_action("manage-skills", "Manage…", palette, Some(open)),
            palette,
        ));
    }
    for skill in &state.skills {
        skill_rows.push(render_row_shell(
            &skill.name,
            &skill.description,
            render_mono_pill(&skill.scope, palette),
            palette,
        ));
    }

    setting_rows(skill_rows)
}

fn render_voice_section(
    state: &SettingsState,
    palette: &BeepPalette,
    handlers: &SettingsHandlers,
) -> AnyElement {
    let ptt_cb: SettingsToggleCallback = handlers
        .on_toggle_push_to_talk
        .clone()
        .unwrap_or_else(|| Rc::new(|_, _, _| {}));

    let model_status = div()
        .px(px(8.0))
        .py(px(3.0))
        .rounded(px(RADIUS_XS))
        .border_1()
        .border_color(palette.border)
        .bg(palette.dark_tint(0.03, palette.bg_elevated))
        .flex()
        .items_center()
        .gap(px(6.0))
        .child(
            div()
                .w(px(6.0))
                .h(px(6.0))
                .rounded_full()
                .bg(if state.voice_model_ready {
                    palette.ok
                } else {
                    palette.needs_you
                }),
        )
        .child(
            div()
                .font_family(chrome_font())
                .text_size(px(11.5))
                .text_color(palette.fg)
                .child(SharedString::from(state.voice_model_label.clone())),
        );

    let shortcut_caps = {
        let mut row = div().flex().items_center().gap(px(4.0));
        for token in state.push_to_talk_shortcut.split_whitespace() {
            row = row.child(render_kbd_chip(token, palette));
        }
        row.into_any_element()
    };

    use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
    const LANGUAGES: &[(&str, &str, bool)] = &[
        ("", "Automatic", true),
        ("af", "Afrikaans", true),
        ("am", "Amharic", false),
        ("ar", "Arabic", true),
        ("as", "Assamese", false),
        ("ast", "Asturian", false),
        ("az", "Azerbaijani", false),
        ("ba", "Bashkir", false),
        ("be", "Belarusian", false),
        ("bg", "Bulgarian", true),
        ("bn", "Bengali", true),
        ("bo", "Tibetan", false),
        ("bs", "Bosnian", false),
        ("ca", "Catalan", true),
        ("ceb", "Cebuano", false),
        ("ckb", "Sorani Kurdish", false),
        ("cs", "Czech", true),
        ("cy", "Welsh", false),
        ("da", "Danish", true),
        ("de", "German", true),
        ("el", "Greek", true),
        ("en", "English", true),
        ("es", "Spanish", true),
        ("et", "Estonian", true),
        ("eu", "Basque", false),
        ("fa", "Persian", true),
        ("ff", "Fula", false),
        ("fi", "Finnish", true),
        ("fil", "Filipino", false),
        ("fr", "French", true),
        ("ga", "Irish", false),
        ("gl", "Galician", false),
        ("gu", "Gujarati", true),
        ("ha", "Hausa", false),
        ("he", "Hebrew", true),
        ("hi", "Hindi", true),
        ("hr", "Croatian", true),
        ("hu", "Hungarian", true),
        ("hy", "Armenian", false),
        ("id", "Indonesian", true),
        ("is", "Icelandic", false),
        ("it", "Italian", true),
        ("ja", "Japanese", true),
        ("jv", "Javanese", false),
        ("ka", "Georgian", false),
        ("kk", "Kazakh", false),
        ("km", "Khmer", false),
        ("kn", "Kannada", true),
        ("ko", "Korean", true),
        ("ky", "Kyrgyz", false),
        ("lb", "Luxembourgish", false),
        ("lg", "Luganda", false),
        ("ln", "Lingala", false),
        ("lo", "Lao", false),
        ("lt", "Lithuanian", true),
        ("lv", "Latvian", true),
        ("mg", "Malagasy", false),
        ("mi", "Maori", false),
        ("mk", "Macedonian", false),
        ("ml", "Malayalam", true),
        ("mn", "Mongolian", false),
        ("mr", "Marathi", true),
        ("ms", "Malay", true),
        ("mt", "Maltese", false),
        ("my", "Burmese", false),
        ("ne", "Nepali", false),
        ("nl", "Dutch", true),
        ("no", "Norwegian", true),
        ("oc", "Occitan", false),
        ("or", "Odia", false),
        ("pa", "Punjabi", true),
        ("pl", "Polish", true),
        ("ps", "Pashto", false),
        ("pt", "Portuguese", true),
        ("ro", "Romanian", true),
        ("ru", "Russian", true),
        ("rw", "Kinyarwanda", false),
        ("sd", "Sindhi", false),
        ("si", "Sinhala", false),
        ("sk", "Slovak", true),
        ("sl", "Slovenian", true),
        ("sn", "Shona", false),
        ("so", "Somali", false),
        ("sr", "Serbian", true),
        ("su", "Sundanese", false),
        ("sv", "Swedish", true),
        ("sw", "Swahili", true),
        ("ta", "Tamil", true),
        ("te", "Telugu", true),
        ("tg", "Tajik", false),
        ("th", "Thai", true),
        ("ti", "Tigrinya", false),
        ("tn", "Tswana", false),
        ("tr", "Turkish", true),
        ("tt", "Tatar", false),
        ("ug", "Uyghur", false),
        ("uk", "Ukrainian", true),
        ("ur", "Urdu", true),
        ("uz", "Uzbek", false),
        ("vi", "Vietnamese", true),
        ("wo", "Wolof", false),
        ("yo", "Yoruba", false),
        ("yue", "Cantonese", false),
        ("zh", "Chinese", true),
        ("zu", "Zulu", false),
    ];
    let selected = state.language.clone().unwrap_or_default();
    let mistral = state.mistral;
    let label = LANGUAGES
        .iter()
        .find(|&&(code, _, supported)| code == selected && (!mistral || supported))
        .map_or("Automatic", |row| row.1);
    let handler = handlers.on_language.clone();
    let picker = gpui_kit::component::button::Button::new("voice-language")
        .child(label)
        .dropdown_menu_with_anchor(gpui_kit::Anchor::TopRight, move |mut menu, _, _| {
            for &(code, name, supported) in LANGUAGES {
                if mistral && !supported {
                    continue;
                }
                let handler = handler.clone();
                menu = menu.item(PopupMenuItem::new(name).checked(label == name).on_click(
                    move |_, _, _| {
                        if let Some(f) = &handler {
                            f((!code.is_empty()).then(|| code.to_owned()));
                        }
                    },
                ));
            }
            menu
        });
    let dictation_rows = [
        render_row_shell(
            "Language",
            "Use automatic detection or choose a spoken language.",
            picker.into_any_element(),
            palette,
        ),
        render_switch_row(
            "settings-push-to-talk",
            "Push-to-talk dictation",
            "Hold the dictation shortcut to transcribe speech directly into the composer.",
            state.push_to_talk,
            palette,
            ptt_cb,
        ),
        render_row_shell(
            "Push-to-talk shortcut",
            "Available while the composer has focus.",
            shortcut_caps,
            palette,
        ),
        render_row_shell(
            "Dictation model",
            "Configured transcription provider for voice input.",
            model_status.into_any_element(),
            palette,
        ),
    ];

    render_st_group("Dictation", setting_rows(dictation_rows), palette)
}

fn render_computer_section(
    state: &SettingsState,
    palette: &BeepPalette,
    handlers: &SettingsHandlers,
) -> AnyElement {
    let toggle_use: SettingsToggleCallback = handlers
        .on_toggle_use_computer
        .clone()
        .unwrap_or_else(|| Rc::new(|_, _, _| {}));

    setting_rows([
        render_switch_row(
            "settings-use-computer",
            "Let Beep use this computer",
            if state.use_computer {
                "Beep can run commands and coding agents here when you ask"
            } else {
                "Off. Restart Beep to stop sharing this computer's compute"
            },
            state.use_computer,
            palette,
            toggle_use,
        ),
        render_static_value_row(
            "Beep on this computer",
            "Runs coding agents here and shares this computer's projects",
            &state.local_node_status,
            false,
            palette,
        ),
        render_path_row(
            "settings-open-data-folder",
            "Data folder",
            "Keys, saved state and logs",
            &state.data_folder,
            palette,
            handlers.on_open_data_folder.clone(),
        ),
        render_row_shell(
            "Renderer",
            "Draws the window on the GPU",
            render_mono_pill(&state.gpui_backend, palette),
            palette,
        ),
    ])
}

fn render_plugins_section(
    state: &SettingsState,
    palette: &BeepPalette,
    handlers: &SettingsHandlers,
) -> AnyElement {
    setting_rows([
        render_row_shell(
            "Plugins",
            "Install a local plugin or open one you have",
            render_action(
                "manage-plugins",
                "Manage…",
                palette,
                handlers.on_plugins.clone(),
            ),
            palette,
        ),
        render_static_value_row(
            "What a plugin can draw",
            "Plugins describe their views; Beep draws them",
            &state.plugin_ui_policy,
            false,
            palette,
        ),
    ])
}

fn render_mono_pill(text: &str, palette: &BeepPalette) -> AnyElement {
    div()
        .flex_shrink_0()
        .px(px(7.0))
        .py(px(2.0))
        .rounded(px(RADIUS_XS))
        .border_1()
        .border_color(palette.border)
        .bg(palette.dark_tint(0.035, palette.bg_elevated))
        .font_family(chrome_font())
        .text_size(px(11.0))
        .line_height(px(16.0))
        .text_color(palette.muted)
        .child(SharedString::from(text.to_owned()))
        .into_any_element()
}

fn setting_rows(rows: impl IntoIterator<Item = AnyElement>) -> AnyElement {
    div()
        .w_full()
        .flex()
        .flex_col()
        .children(rows)
        .into_any_element()
}

fn render_st_group(title: &str, body: AnyElement, palette: &BeepPalette) -> AnyElement {
    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(2.0))
        .child(
            div()
                .font_family(chrome_font())
                .font_weight(FontWeight::MEDIUM)
                .text_size(px(label_size()))
                .text_color(palette.dim)
                .child(label(title)),
        )
        .child(body)
        .into_any_element()
}

fn render_look_row(
    state: &SettingsState,
    palette: &BeepPalette,
    on_set_look: SettingsLookCallback,
) -> AnyElement {
    let palette = *palette;
    let mut grid = div()
        .w_full()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(px(6.0));

    for skin in Skin::ALL {
        let dark = skin.is_dark();
        let active = state.skin == skin && state.dark_theme == dark;
        let (bg_hex, accent_hex) = skin.preview_hex();
        let select = Rc::clone(&on_set_look);
        let swatch_bg = gpui_kit::Hsla::from(gpui_kit::rgb(bg_hex));
        let swatch_accent = gpui_kit::Hsla::from(gpui_kit::rgb(accent_hex));

        let mut pill = div()
            .id(SharedString::from(format!("skin-{}", skin.name())))
            .h(px(26.0))
            .px(px(9.0))
            .rounded(px(RADIUS_SM))
            .border_1()
            .border_color(if active {
                palette.accent
            } else {
                palette.border
            })
            .bg(if active {
                palette.selection()
            } else {
                palette.dark_tint(0.03, palette.bg_elevated)
            })
            .flex()
            .items_center()
            .gap(px(6.0))
            .font_family(sans_font())
            .font_weight(if active {
                FontWeight::SEMIBOLD
            } else {
                FontWeight::NORMAL
            })
            .text_size(px(12.0))
            .text_color(if active { palette.fg } else { palette.muted })
            .child(
                div()
                    .size(px(12.0))
                    .rounded_full()
                    .bg(swatch_bg)
                    .border_1()
                    .border_color(palette.border_strong)
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(div().size(px(5.0)).rounded_full().bg(swatch_accent)),
            )
            .child(skin.name());

        if !active {
            pill = pill
                .cursor_pointer()
                .hover(move |s| s.bg(palette.bg_hover).text_color(palette.fg))
                .on_click(move |_, window, cx| select(skin, dark, window, cx));
        }

        grid = grid.child(pill);
    }

    div()
        .w_full()
        .px(px(14.0))
        .py(px(12.0))
        .flex()
        .flex_col()
        .gap(px(10.0))
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(2.0))
                .child(
                    div()
                        .font_family(sans_font())
                        .font_weight(FontWeight::MEDIUM)
                        .text_size(px(13.0))
                        .text_color(palette.fg)
                        .child("Theme"),
                )
                .child(
                    div()
                        .font_family(sans_font())
                        .text_size(px(12.0))
                        .text_color(palette.muted)
                        .child("Pick a dark or light skin for every window."),
                ),
        )
        .child(grid)
        .into_any_element()
}

fn render_panel_row(
    panel: PanelDock,
    palette: &BeepPalette,
    on_set: SettingsPanelCallback,
) -> AnyElement {
    let choices = [("Right", PanelDock::Right), ("Bottom", PanelDock::Bottom)];
    let control = render_segments(
        palette,
        choices.into_iter().map(|(name, choice)| {
            let set = Rc::clone(&on_set);
            let pick: SettingsAction = Rc::new(move |window, cx| set(choice, window, cx));
            (name, panel == choice, pick)
        }),
    );

    render_row_shell(
        "Session panel",
        "Default position for files, changes and terminals",
        control,
        palette,
    )
}

fn render_segments(
    palette: &BeepPalette,
    choices: impl Iterator<Item = (&'static str, bool, SettingsAction)>,
) -> AnyElement {
    let palette = *palette;
    let mut control = div()
        .p(px(2.0))
        .rounded(px(RADIUS_SM))
        .bg(palette.dark_tint(0.03, palette.bg_elevated))
        .border_1()
        .border_color(palette.border)
        .flex()
        .items_center()
        .gap(px(2.0));

    for (name, active, pick) in choices {
        let mut segment = div()
            .id(name)
            .h(px(22.0))
            .px(px(11.0))
            .rounded(px(RADIUS_XS))
            .flex()
            .items_center()
            .font_family(sans_font())
            .font_weight(FontWeight::MEDIUM)
            .text_size(px(12.0))
            .child(name);
        segment = if active {
            segment.bg(palette.selection()).text_color(palette.fg)
        } else {
            segment
                .text_color(palette.muted)
                .cursor_pointer()
                .hover(move |s| s.bg(palette.bg_hover).text_color(palette.fg))
                .on_click(move |_, window, cx| pick(window, cx))
        };
        control = control.child(segment);
    }

    control.into_any_element()
}

fn render_switch_row(
    id: &'static str,
    label: &str,
    description: &str,
    enabled: bool,
    palette: &BeepPalette,
    on_toggle: SettingsToggleCallback,
) -> AnyElement {
    let switch = SettingsSwitch {
        id,
        enabled,
        palette: *palette,
        on_toggle,
    };
    render_row_shell(label, description, switch.into_any_element(), palette)
}

#[derive(IntoElement)]
struct SettingsSwitch {
    id: &'static str,
    enabled: bool,
    palette: BeepPalette,
    on_toggle: SettingsToggleCallback,
}

impl RenderOnce for SettingsSwitch {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let Self {
            id,
            enabled,
            palette,
            on_toggle,
        } = self;
        let track = if enabled {
            palette.accent
        } else {
            palette.dark_tint(0.12, palette.border_strong)
        };
        let hover = if enabled {
            palette.accent.opacity(0.88)
        } else {
            palette.dark_tint(0.17, palette.muted.opacity(0.55))
        };

        // Remember only the thumb's position at the last press. The setting owns the target.
        let press = window.use_keyed_state(id, cx, |_, _| None::<(Instant, f32)>);
        let target = if enabled { 14.0 } else { 0.0 };
        let mut offset = target;
        if !cx.reduce_motion()
            && let Some((start, from)) = *press.read(cx)
        {
            let progress = start.elapsed().as_secs_f32() / 0.14;
            if progress < 1.0 && from != target {
                offset = target + (from - target) * (1.0 - progress).powi(3);
                window.request_animation_frame();
            }
        }

        div()
            .id(id)
            .debug_selector(|| id.into())
            .w(px(32.0))
            .h(px(18.0))
            .flex_shrink_0()
            .relative()
            .rounded(px(RADIUS_XS))
            .bg(track)
            .cursor_pointer()
            .hover(move |s| s.bg(hover))
            .on_click(move |_, window, cx| {
                press.update(cx, |state, _| *state = Some((Instant::now(), offset)));
                on_toggle(!enabled, window, cx);
            })
            .child(
                div()
                    .absolute()
                    .top(px(2.0))
                    .left(px(2.0 + offset))
                    .w(px(14.0))
                    .h(px(14.0))
                    .rounded_full()
                    .bg(if enabled {
                        palette.on_accent
                    } else {
                        rgb(0xFFFFFF).into()
                    }),
            )
    }
}

fn render_path_row(
    button_id: &'static str,
    label: &str,
    description: &str,
    path: &Path,
    palette: &BeepPalette,
    on_open: Option<SettingsOpenPathCallback>,
) -> AnyElement {
    let palette = *palette;
    let display_path = path.display().to_string();

    let mut trailing = div().flex().items_center().gap(px(8.0)).min_w_0().child(
        div()
            .min_w_0()
            .max_w(px(280.0))
            .h(px(CTL_HEIGHT_PX))
            .px(px(9.0))
            .rounded(px(RADIUS_XS))
            .bg(palette.code_background())
            .border_1()
            .border_color(palette.border)
            .flex()
            .items_center()
            .truncate()
            .font_family(mono_font())
            .font_weight(FontWeight::NORMAL)
            .text_size(px(11.5))
            .text_color(palette.muted)
            .child(SharedString::from(display_path)),
    );

    if let Some(open_cb) = on_open {
        let target = path.to_path_buf();
        trailing = trailing.child(
            div()
                .id(button_id)
                .flex_shrink_0()
                .h(px(CTL_HEIGHT_PX))
                .px(px(10.0))
                .rounded(px(RADIUS_XS))
                .bg(palette.dark_tint(0.045, palette.bg_elevated))
                .border_1()
                .border_color(palette.border_strong)
                .cursor_pointer()
                .hover(move |s| s.bg(palette.dark_tint(0.085, palette.bg_hover)))
                .flex()
                .items_center()
                .font_family(sans_font())
                .font_weight(FontWeight::NORMAL)
                .text_size(px(12.0))
                .text_color(palette.fg)
                .on_click(move |_, window, cx| open_cb(target.clone(), window, cx))
                .child("Open"),
        );
    }

    render_row_shell(label, description, trailing.into_any_element(), &palette)
}

fn render_static_value_row(
    label: &str,
    description: &str,
    value: &str,
    mono: bool,
    palette: &BeepPalette,
) -> AnyElement {
    let right = div()
        .font_family(if mono { chrome_font() } else { sans_font() })
        .font_weight(FontWeight::NORMAL)
        .text_size(px(if mono { 11.5 } else { 12.5 }))
        .text_color(palette.muted)
        .child(SharedString::from(value.to_owned()));

    render_row_shell(label, description, right.into_any_element(), palette)
}

fn render_row_shell(
    label: &str,
    description: &str,
    control: AnyElement,
    palette: &BeepPalette,
) -> AnyElement {
    render_row_with_leading(None, label, description, control, palette)
}

fn render_row_with_leading(
    leading: Option<AnyElement>,
    label: &str,
    description: &str,
    control: AnyElement,
    palette: &BeepPalette,
) -> AnyElement {
    let palette = *palette;
    let mut row = div()
        .w_full()
        .py(px(6.0))
        .flex()
        .items_center()
        .justify_between()
        .gap(px(14.0));

    if let Some(icon) = leading {
        row = row.child(icon);
    }

    row.child(
        div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(1.5))
            .child(
                div()
                    .truncate()
                    .font_family(sans_font())
                    .font_weight(FontWeight::MEDIUM)
                    .text_size(px(13.5))
                    .line_height(px(19.0))
                    .text_color(palette.fg)
                    .child(SharedString::from(label.to_owned())),
            )
            .child(
                div()
                    .font_family(sans_font())
                    .font_weight(FontWeight::NORMAL)
                    .text_size(px(12.0))
                    .line_height(px(17.0))
                    .text_color(palette.muted)
                    .child(SharedString::from(description.to_owned())),
            ),
    )
    .child(
        div()
            .flex_shrink_0()
            .min_w_0()
            .max_w(gpui_kit::relative(0.55))
            .child(control),
    )
    .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::{
        DEFAULT_GPUI_BACKEND, DEFAULT_PLUGIN_UI_POLICY, DEFAULT_VOICE_MODEL_LABEL,
        SettingsNavEntry, SettingsSection, SettingsState, filter_settings_nav_entries,
    };
    use std::path::PathBuf;

    #[cfg(debug_assertions)]
    #[gpui_kit::test]
    fn switch_keeps_its_size_across_toggles(cx: &mut gpui_kit::TestAppContext) {
        use super::{BeepPalette, SettingsHandlers, SettingsViewProps, render_settings_view};
        use gpui_kit::{Context, IntoElement, Modifiers, Render, Window, px, size};
        use std::rc::Rc;

        struct Preview(SettingsState);
        impl Render for Preview {
            fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
                let view = cx.entity().downgrade();
                render_settings_view(SettingsViewProps {
                    credentials: None,
                    routines: None,
                    usage: None,
                    state: &self.0,
                    handlers: SettingsHandlers {
                        on_toggle_launch_at_login: Rc::new(move |enabled, _, cx| {
                            let _ = view.update(cx, |preview, cx| {
                                preview.0.launch_at_login = enabled;
                                cx.notify();
                            });
                        }),
                        ..SettingsHandlers::noop()
                    },
                    palette: &BeepPalette::dark(),
                })
            }
        }

        cx.update(|cx| {
            gpui_kit::init(cx);
            crate::theme::apply_beep_theme(true, cx);
        });
        let (view, cx) = cx.add_window_view(|_, _| Preview(SettingsState::default()));
        for enabled in [true, false] {
            let switch = cx
                .debug_bounds("settings-launch-at-login")
                .expect("login switch");
            assert_eq!(switch.size, size(px(32.0), px(18.0)));
            cx.simulate_click(switch.center(), Modifiers::default());
            assert_eq!(
                view.update(cx, |preview, _| preview.0.launch_at_login),
                enabled
            );
        }
    }

    #[test]
    fn initializes_phase_one_runtime_defaults() {
        let state = SettingsState::new(true, PathBuf::from("/srv/project/data"));
        assert_eq!(state.active_section, SettingsSection::General);
        assert_eq!(state.theme_label(), "Dark");
        assert!(!state.launch_at_login);
        assert!(state.agent_notifications);
        assert!(state.window_restoration);
        assert_eq!(state.gpui_backend, DEFAULT_GPUI_BACKEND);
        assert_eq!(DEFAULT_PLUGIN_UI_POLICY, "OpenUI declarative trees");
        assert_eq!(state.plugin_ui_policy, DEFAULT_PLUGIN_UI_POLICY);
        assert_eq!(state.voice_model_label, DEFAULT_VOICE_MODEL_LABEL);
        let light = SettingsState::new(false, PathBuf::from("/srv/project/data"));
        assert_eq!(light.theme_label(), "Light");
    }

    #[test]
    fn lists_the_pages_and_five_harnesses() {
        assert_eq!(
            SettingsSection::ALL.map(SettingsSection::label),
            [
                "General",
                "Appearance",
                "Usage",
                "This computer",
                "Machines",
                "Agents",
                "Routines",
                "Voice",
                "Credentials",
                "Instructions",
                "Skills",
                "Plugins",
            ]
        );

        let state = SettingsState::default();
        let names: Vec<&str> = state.accounts.iter().map(|a| a.name.as_str()).collect();
        assert_eq!(names, vec!["Claude", "Codex", "Antigravity", "Pi", "Flsh"]);
        assert!(!state.openrouter_zdr_only);
        assert!(state.skills.is_empty());
        assert!(state.accounts.iter().all(|account| !account.connected));
    }

    #[test]
    fn filters_settings_nav_by_section_row_title_and_keywords() {
        let all = filter_settings_nav_entries("");
        assert_eq!(all.len(), SettingsSection::ALL.len());

        let zdr = filter_settings_nav_entries("zdr");
        assert!(zdr.contains(&SettingsNavEntry::SettingRow {
            section: SettingsSection::Agents,
            title: "Zero Data Retention (ZDR)",
        }));
        assert!(zdr.contains(&SettingsNavEntry::Section(SettingsSection::Agents)));

        let whisper = filter_settings_nav_entries("dictation model");
        assert!(whisper.contains(&SettingsNavEntry::SettingRow {
            section: SettingsSection::Voice,
            title: "Dictation model",
        }));

        assert!(filter_settings_nav_entries("nonexistent-xyz").is_empty());
    }
}
