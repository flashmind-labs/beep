//! Multi-section Beep Settings shell ported from `screens/settings/settings-shell-view.tsx`,
//! `general-view.tsx`, `agentaccounts-view.tsx`, `providers-view.tsx`, `instructions.tsx`,
//! `skills-view.tsx`, and `voice.tsx`.
//!
//! Renders original Beep's two-column Settings layout: a `218px` left navigation pane
//! (`Settings` heading, live `"Search settings"` filter with `/` keycap, section items
//! `General`, `Accounts`, `Providers`, `Instructions`, `Skills`, `Voice`, `Mesh`, and version
//! footer) beside a right detail pane with a breadcrumb top bar (`esc` keycap) and `.st-group`
//! cards with crisp uppercase mono headings and single-line setting rows.

use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Instant;

use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::{
    AnyElement, AnyView, App, AppContext as _, Context, ElementId, Entity, FontWeight, Hsla,
    InteractiveElement as _, IntoElement, ParentElement as _, Render, RenderOnce, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, Window, div, px, rgb,
};

use crate::icons::{self, UiGlyph};
use crate::theme::{
    BeepPalette, CTL_HEIGHT_PX, RADIUS_SM, RADIUS_XS, Skin, chrome_font, label, label_size,
    mono_font, sans_font,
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
    Accounts,
    Credentials,
    Providers,
    Instructions,
    Skills,
    Voice,
    Mesh,
}

impl SettingsSection {
    /// All settings sections in left-rail display order.
    pub const ALL: [Self; 8] = [
        Self::General,
        Self::Accounts,
        Self::Credentials,
        Self::Providers,
        Self::Instructions,
        Self::Skills,
        Self::Voice,
        Self::Mesh,
    ];

    /// Short title shown in the left category rail and breadcrumb.
    pub const fn label(self) -> &'static str {
        match self {
            Self::General => "General",
            Self::Accounts => "Accounts",
            Self::Credentials => "Credentials",
            Self::Providers => "Providers",
            Self::Instructions => "Instructions",
            Self::Skills => "Skills",
            Self::Voice => "Voice",
            Self::Mesh => "Mesh",
        }
    }

    /// Descriptive subtitle displayed in the section header bar.
    pub const fn subtitle(self) -> &'static str {
        match self {
            Self::General => "Appearance, startup behavior, notifications, and window restoration.",
            Self::Accounts => {
                "Connected coding agent harnesses and their default model selections."
            }
            Self::Credentials => "Git hosts and API keys, as your machines get them.",
            Self::Providers => {
                "API routing, OpenRouter Zero Data Retention policy, and quantizations."
            }
            Self::Instructions => {
                "Your global rules injected into every coding agent session Beep launches."
            }
            Self::Skills => {
                "Installed local and Beep skill packs synchronized across your machines."
            }
            Self::Voice => "Local Whisper speech-to-text model status and push-to-talk shortcuts.",
            Self::Mesh => {
                "Local mesh storage, embedded desktop node status, and native GPUI runtime."
            }
        }
    }

    /// Search keywords matching `SETTINGS_PAGES` in `settings-nav.ts`.
    const fn search_keywords(self) -> &'static str {
        match self {
            Self::General => {
                "skin theme calm linear dark light sidebar conversations appearance startup login autostart notifications restore window"
            }
            Self::Accounts => "agents claude codex antigravity agy pi flsh sign in models",
            Self::Credentials => "git hosts github forgejo gitea token api keys secrets",
            Self::Providers => "openrouter zdr zero data retention api routing priority anthropic",
            Self::Instructions => "agents.md claude.md prompt rules global",
            Self::Skills => "skill libraries sync packs",
            Self::Voice => "whisper speech dictation shortcut push to talk option mic",
            Self::Mesh => "machines nodes data folder runtime gpui openui plugins",
        }
    }

    const fn glyph(self) -> UiGlyph {
        match self {
            Self::General => UiGlyph::Settings,
            Self::Accounts => UiGlyph::Subagents,
            Self::Credentials => UiGlyph::Write,
            Self::Providers => UiGlyph::Terminals,
            Self::Instructions => UiGlyph::File,
            Self::Skills => UiGlyph::Artifacts,
            Self::Voice => UiGlyph::Mic,
            Self::Mesh => UiGlyph::Changes,
        }
    }
}

/// Searchable individual setting rows indexed under their owning [`SettingsSection`].
pub(crate) const SEARCHABLE_SETTING_ROWS: &[(SettingsSection, &str)] = &[
    (SettingsSection::General, "Theme"),
    (SettingsSection::General, "Hide sidebar in conversations"),
    (SettingsSection::General, "Launch at login"),
    (SettingsSection::General, "Coding agent notifications"),
    (SettingsSection::General, "Pull request notifications"),
    (SettingsSection::General, "Window restoration"),
    (SettingsSection::Providers, "API routing"),
    (
        SettingsSection::Providers,
        "Flsh · Zero Data Retention (ZDR)",
    ),
    (SettingsSection::Providers, "Quantizations"),
    (SettingsSection::Instructions, "Instructions file"),
    (SettingsSection::Skills, "Sync coding agent skills"),
    (SettingsSection::Voice, "Dictation model"),
    (SettingsSection::Voice, "Push-to-talk dictation"),
    (SettingsSection::Voice, "Push-to-talk shortcut"),
    (SettingsSection::Mesh, "Data folder"),
    (SettingsSection::Mesh, "Local node status"),
    (SettingsSection::Mesh, "Mesh machines"),
    (SettingsSection::Mesh, "GPUI backend"),
    (SettingsSection::Mesh, "Plugin UI policy"),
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
    pub skills: Vec<SkillPackSummary>,
    pub voice_model_label: String,
    pub voice_model_ready: bool,
    pub push_to_talk: bool,
    pub push_to_talk_shortcut: String,
    pub data_folder: PathBuf,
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
            skills: Vec::new(),
            voice_model_label: DEFAULT_VOICE_MODEL_LABEL.to_owned(),
            voice_model_ready: true,
            push_to_talk: false,
            push_to_talk_shortcut: "Hold F8".to_owned(),
            data_folder,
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
    pub on_toggle_skills_sync: Option<SettingsToggleCallback>,
    pub on_language: Option<Rc<dyn Fn(Option<String>)>>,
    pub on_toggle_push_to_talk: Option<SettingsToggleCallback>,
    pub on_open_data_folder: Option<SettingsOpenPathCallback>,
    pub on_plugins: Option<SettingsAction>,
    pub on_manage: Option<SettingsAction>,
    pub on_sign_in: Option<SettingsAction>,
    pub on_report: Option<SettingsAction>,
    pub on_edit_instructions: Option<SettingsAction>,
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
            on_toggle_skills_sync: None,
            on_language: None,
            on_toggle_push_to_talk: None,
            on_open_data_folder: None,
            on_plugins: None,
            on_manage: None,
            on_sign_in: None,
            on_report: None,
            on_edit_instructions: None,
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

/// Renders original Beep's two-column Settings shell (`218px` left navigation column + right detail column).
pub fn render_settings_view(props: SettingsViewProps<'_>) -> AnyElement {
    let palette = *props.palette;
    let state = props.state;

    let connected_accounts = state.accounts.iter().filter(|a| a.connected).count();
    let left_nav = SettingsNavColumn {
        active_section: state.active_section,
        connected_accounts,
        skills_count: state.skills.len(),
        machines_count: state.machines_count,
        version_label: format!("Beep desktop · {}", state.gpui_backend),
        palette,
        on_select: Rc::clone(&props.handlers.on_select_section),
    };

    let right_header = render_right_header(state.active_section, &palette);
    let section_body =
        render_active_section_pane(state, &palette, &props.handlers, props.credentials);

    let right_column = div()
        .flex_1()
        .min_w_0()
        .min_h_0()
        .h_full()
        .bg(palette.sheet)
        .flex()
        .flex_col()
        .child(right_header)
        .child(section_body);

    div()
        .flex_1()
        .min_w_0()
        .h_full()
        .bg(palette.sheet)
        .flex()
        .flex_row()
        .overflow_hidden()
        .child(left_nav)
        .child(right_column)
        .into_any_element()
}

struct SettingsNavViewState {
    input: Entity<InputState>,
    active_section: SettingsSection,
    connected_accounts: usize,
    skills_count: usize,
    machines_count: usize,
    version_label: String,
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
            connected_accounts: col.connected_accounts,
            skills_count: col.skills_count,
            machines_count: col.machines_count,
            version_label: col.version_label.clone(),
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
            .text_size(px(15.0))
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
                        let active = !searching && section == self.active_section;
                        let cb = Rc::clone(&self.on_select);
                        let input = self.input.clone();
                        let item_id = ElementId::Name(SharedString::from(format!(
                            "settings-nav-{}",
                            section.label().to_ascii_lowercase()
                        )));

                        let badge: Option<String> = match section {
                            SettingsSection::Accounts if self.connected_accounts > 0 => {
                                Some(self.connected_accounts.to_string())
                            }
                            SettingsSection::Skills if self.skills_count > 0 => {
                                Some(self.skills_count.to_string())
                            }
                            SettingsSection::Mesh if self.machines_count > 0 => {
                                Some(self.machines_count.to_string())
                            }
                            _ => None,
                        };

                        let active_bg = palette.selection();
                        let icon_color = if active { palette.fg } else { palette.muted };
                        let label_color = if active {
                            palette.fg
                        } else {
                            palette.fg.opacity(0.86)
                        };

                        let mut row = div()
                            .id(item_id)
                            .w_full()
                            .py(px(6.0))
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

                        if let Some(count) = badge {
                            row = row.child(
                                div()
                                    .flex_shrink_0()
                                    .px(px(6.0))
                                    .py(px(1.0))
                                    .rounded_full()
                                    .bg(palette.dark_tint(0.07, palette.bg_elevated))
                                    .font_family(chrome_font())
                                    .text_size(px(10.5))
                                    .line_height(px(16.0))
                                    .text_color(palette.muted)
                                    .child(SharedString::from(count)),
                            );
                        }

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
            .child(SharedString::from(self.version_label.clone()));

        div()
            .w(px(SETTINGS_RAIL_WIDTH_PX))
            .flex_shrink_0()
            .h_full()
            .py(px(14.0))
            .px(px(8.0))
            .bg(palette.dark_tint(0.014, palette.bg_sidebar))
            .border_r_1()
            .border_color(palette.border)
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
    connected_accounts: usize,
    skills_count: usize,
    machines_count: usize,
    version_label: String,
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
            view.connected_accounts = self.connected_accounts;
            view.skills_count = self.skills_count;
            view.machines_count = self.machines_count;
            view.version_label = self.version_label;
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
        .pb(px(12.0))
        .bg(palette.sheet)
        .border_b_1()
        .border_color(palette.border)
        .flex()
        .items_center()
        .justify_between()
        .gap(px(12.0))
        .child(
            div()
                .min_w_0()
                .flex()
                .items_baseline()
                .gap(px(10.0))
                .child(
                    div()
                        .flex_shrink_0()
                        .font_family(sans_font())
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_size(px(15.0))
                        .text_color(palette.fg)
                        .child(active_section.label()),
                )
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .font_family(sans_font())
                        .font_weight(FontWeight::NORMAL)
                        .text_size(px(12.0))
                        .text_color(palette.muted)
                        .child(active_section.subtitle()),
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
) -> AnyElement {
    let content = match state.active_section {
        SettingsSection::General => render_general_section(state, palette, handlers),
        SettingsSection::Accounts => render_accounts_section(state, palette, handlers),
        SettingsSection::Credentials => div().children(credentials).into_any_element(),
        SettingsSection::Providers => render_providers_section(state, palette, handlers),
        SettingsSection::Instructions => render_instructions_section(state, palette, handlers),
        SettingsSection::Skills => render_skills_section(state, palette, handlers),
        SettingsSection::Voice => render_voice_section(state, palette, handlers),
        SettingsSection::Mesh => render_mesh_section(state, palette, handlers),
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

fn render_general_section(
    state: &SettingsState,
    palette: &BeepPalette,
    handlers: &SettingsHandlers,
) -> AnyElement {
    let restore_cb: SettingsToggleCallback = handlers
        .on_toggle_window_restoration
        .clone()
        .unwrap_or_else(|| Rc::new(|_, _, _| {}));

    let appearance_rows = [
        render_look_row(state, palette, Rc::clone(&handlers.on_set_look)),
        render_switch_row(
            "settings-hide-sidebar",
            "Hide sidebar in conversations",
            "A conversation has the whole window. The button beside its title brings the left column back.",
            state.hide_sidebar_in_chats,
            palette,
            Rc::clone(&handlers.on_toggle_hide_sidebar),
        ),
        render_panel_row(state.panel, palette, Rc::clone(&handlers.on_set_panel)),
    ];

    let mut report = div()
        .id("report-problem")
        .text_color(palette.accent)
        .child("Review diagnostics");
    if let Some(open) = handlers.on_report.clone() {
        report = report
            .cursor_pointer()
            .on_click(move |_, window, cx| open(window, cx));
    }
    let report_rows = [render_row_shell(
        "Report a problem",
        "Inspect diagnostic files before sending them to Beep.",
        report.into_any_element(),
        palette,
    )];
    let startup_rows = [
        render_switch_row(
            "settings-launch-at-login",
            "Launch at login",
            "Keep Beep in the tray after a restart.",
            state.launch_at_login,
            palette,
            Rc::clone(&handlers.on_toggle_launch_at_login),
        ),
        render_switch_row(
            "settings-window-restoration",
            "Window restoration",
            "Restore open projects, conversations and window positions on launch.",
            state.window_restoration,
            palette,
            restore_cb,
        ),
    ];

    let notification_rows = [
        render_switch_row(
            "settings-agent-notifications",
            "Coding agent notifications",
            if state.agent_notifications {
                "When a coding agent asks something or finishes a turn."
            } else {
                "Coding agents only show under Waiting."
            },
            state.agent_notifications,
            palette,
            Rc::clone(&handlers.on_toggle_notifications),
        ),
        render_switch_row(
            "settings-forge-notifications",
            "Pull request notifications",
            if state.forge_notifications {
                "When someone asks for your review or assigns you a pull request or issue."
            } else {
                "Review requests and assignments only show on Home."
            },
            state.forge_notifications,
            palette,
            Rc::clone(&handlers.on_toggle_forge_notifications),
        ),
    ];

    let update_rows = [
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
    ];

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(16.0))
        .child(render_st_group(
            "Appearance",
            setting_rows(appearance_rows, palette),
            palette,
        ))
        .child(render_st_group(
            "Support",
            setting_rows(report_rows, palette),
            palette,
        ))
        .child(render_st_group(
            "Startup",
            setting_rows(startup_rows, palette),
            palette,
        ))
        .child(render_st_group(
            "Notifications",
            setting_rows(notification_rows, palette),
            palette,
        ))
        .child(render_st_group(
            "Updates",
            setting_rows(update_rows, palette),
            palette,
        ))
        .into_any_element()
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
            div()
                .id("machine-sign-in")
                .cursor_pointer()
                .text_color(palette.accent)
                .child("Sign in")
                .on_click(move |_, window, cx| open(window, cx))
                .into_any_element(),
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

    render_st_group(
        "Coding agent accounts",
        setting_rows(rows, palette),
        palette,
    )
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

    let priority_control = if state.quantizations.is_empty() {
        render_mono_pill("Default", palette)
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
        render_static_value_row(
            "Provider sorting",
            "How Flsh sorts OpenRouter providers.",
            &state.api_routing_mode,
            false,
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
            div()
                .id("edit-routing")
                .cursor_pointer()
                .text_color(palette.accent)
                .child("Edit")
                .on_click(move |_, window, cx| open(window, cx))
                .into_any_element(),
            palette,
        ));
    }
    render_st_group("OpenRouter & routing", setting_rows(rows, palette), palette)
}

fn render_instructions_section(
    state: &SettingsState,
    palette: &BeepPalette,
    handlers: &SettingsHandlers,
) -> AnyElement {
    let mut edit = div()
        .id("edit-instructions")
        .text_color(palette.accent)
        .child("Edit and view history");
    if let Some(open) = handlers.on_edit_instructions.clone() {
        edit = edit
            .cursor_pointer()
            .on_click(move |_, window, cx| open(window, cx));
    }
    let path_rows = [render_row_shell(
        "Global instructions",
        "Shared with agents alongside repository rules.",
        edit.into_any_element(),
        palette,
    )];

    let preview_box = div()
        .w_full()
        .p(px(12.0))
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
            setting_rows(path_rows, palette),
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
    let sync_cb: SettingsToggleCallback = handlers
        .on_toggle_skills_sync
        .clone()
        .unwrap_or_else(|| Rc::new(|_, _, _| {}));

    let sync_rows = [render_switch_row(
        "settings-skills-sync",
        "Sync coding agent skills",
        if state.skills_sync_enabled {
            "Keep your coding agent skills in sync across your machines."
        } else {
            "Skill syncing is paused on all your machines. Existing files stay in place."
        },
        state.skills_sync_enabled,
        palette,
        sync_cb,
    )];

    let mut skill_rows = Vec::new();
    if let Some(open) = handlers.on_manage.clone() {
        skill_rows.push(render_row_shell(
            "Manage libraries",
            "Add repositories and choose which skills to install.",
            div()
                .id("manage-skills")
                .cursor_pointer()
                .text_color(palette.accent)
                .child("Manage")
                .on_click(move |_, window, cx| open(window, cx))
                .into_any_element(),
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

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(16.0))
        .child(render_st_group(
            "Skill sync",
            setting_rows(sync_rows, palette),
            palette,
        ))
        .child(render_st_group(
            "Skill libraries",
            setting_rows(skill_rows, palette),
            palette,
        ))
        .into_any_element()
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

    render_st_group("Dictation", setting_rows(dictation_rows, palette), palette)
}

fn render_mesh_section(
    state: &SettingsState,
    palette: &BeepPalette,
    handlers: &SettingsHandlers,
) -> AnyElement {
    let machines_value = if state.machines_count == 1 {
        "1 paired machine".to_owned()
    } else {
        format!("{} paired machines", state.machines_count)
    };

    let mesh_rows = [
        render_path_row(
            "settings-open-data-folder",
            "Data folder",
            "Local mesh keys, replicated state store, and cached logs.",
            &state.data_folder,
            palette,
            handlers.on_open_data_folder.clone(),
        ),
        render_static_value_row(
            "Local node status",
            "Signed iroh mesh membership and embedded desktop agent host.",
            &state.local_node_status,
            false,
            palette,
        ),
        render_row_shell(
            "Mesh machines",
            "Paired desktops, phones, and Linux/macOS compute nodes.",
            render_mono_pill(&machines_value, palette),
            palette,
        ),
    ];

    let mut runtime_rows = vec![
        render_row_shell(
            "GPUI backend",
            "Native GPU renderer and component kit version.",
            render_mono_pill(&state.gpui_backend, palette),
            palette,
        ),
        render_static_value_row(
            "Plugin UI policy",
            "Declarative extension rendering policy.",
            &state.plugin_ui_policy,
            false,
            palette,
        ),
    ];

    if let Some(open) = handlers.on_plugins.clone() {
        runtime_rows.push(render_row_shell(
            "Plugins",
            "Review and install a local plugin or open an installed view.",
            div()
                .id("manage-plugins")
                .cursor_pointer()
                .text_color(palette.accent)
                .child("Manage")
                .on_click(move |_, window, cx| open(window, cx))
                .into_any_element(),
            palette,
        ));
    }
    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(16.0))
        .child(render_st_group(
            "Mesh & storage",
            setting_rows(mesh_rows, palette),
            palette,
        ))
        .child(render_st_group(
            "Runtime",
            setting_rows(runtime_rows, palette),
            palette,
        ))
        .into_any_element()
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

fn setting_rows(rows: impl IntoIterator<Item = AnyElement>, palette: &BeepPalette) -> AnyElement {
    let mut list = div().w_full().flex().flex_col();
    for (index, row) in rows.into_iter().enumerate() {
        if index != 0 {
            list = list.child(div().w_full().h(px(1.0)).flex_shrink_0().bg(palette.border));
        }
        list = list.child(row);
    }
    list.into_any_element()
}

fn render_st_group(title: &str, body: AnyElement, palette: &BeepPalette) -> AnyElement {
    let mut card = div()
        .w_full()
        .rounded(px(RADIUS_SM))
        .bg(palette.bg_surface)
        .border_1()
        .border_color(palette.card_border())
        .overflow_hidden();

    if palette.dark {
        card = card.child(
            div()
                .w_full()
                .h(px(1.0))
                .bg(Hsla::from(rgb(0xFFFFFF)).opacity(0.045)),
        );
    }

    card = card.child(body);

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(6.0))
        .child(
            div()
                .px(px(2.0))
                .font_family(chrome_font())
                .font_weight(FontWeight::MEDIUM)
                .text_size(px(label_size()))
                .text_color(palette.dim)
                .child(label(title)),
        )
        .child(card)
        .into_any_element()
}

fn render_look_row(
    state: &SettingsState,
    palette: &BeepPalette,
    on_set_look: SettingsLookCallback,
) -> AnyElement {
    let dark = Skin::ALL.map(|skin| (skin.name(), skin, true));
    let choices = dark.into_iter().chain([("Light", state.skin, false)]);
    let control = render_segments(
        palette,
        choices.map(|(name, skin, dark)| {
            let active = state.dark_theme == dark && (!dark || state.skin == skin);
            let select = Rc::clone(&on_set_look);
            let pick: SettingsAction = Rc::new(move |window, cx| select(skin, dark, window, cx));
            (name, active, pick)
        }),
    );

    render_row_shell(
        "Theme",
        "Calm is quiet and neutral. Linear is the look before it, with small capitals.",
        control,
        palette,
    )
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
        .py(px(10.0))
        .px(px(14.0))
        .hover(move |s| s.bg(palette.dark_tint(0.02, palette.bg_hover)))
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
    fn lists_all_eight_sections_and_five_harnesses() {
        assert_eq!(SettingsSection::ALL.len(), 8);
        assert_eq!(
            SettingsSection::ALL.map(SettingsSection::label),
            [
                "General",
                "Accounts",
                "Credentials",
                "Providers",
                "Instructions",
                "Skills",
                "Voice",
                "Mesh",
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
        assert_eq!(all.len(), 8);

        let zdr = filter_settings_nav_entries("zdr");
        assert!(zdr.contains(&SettingsNavEntry::SettingRow {
            section: SettingsSection::Providers,
            title: "Flsh · Zero Data Retention (ZDR)",
        }));
        assert!(zdr.contains(&SettingsNavEntry::Section(SettingsSection::Providers)));

        let whisper = filter_settings_nav_entries("dictation model");
        assert!(whisper.contains(&SettingsNavEntry::SettingRow {
            section: SettingsSection::Voice,
            title: "Dictation model",
        }));

        assert!(filter_settings_nav_entries("nonexistent-xyz").is_empty());
    }
}
