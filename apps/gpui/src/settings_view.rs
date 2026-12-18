//! Multi-section Beep Settings shell ported from `screens/settings/settings-shell-view.tsx`,
//! `general-view.tsx`, `agentaccounts-view.tsx`, `providers-view.tsx`, `instructions.tsx`,
//! `skills-view.tsx`, and `voice.tsx`.
//!
//! Renders a `42px` header above a `200px` left category rail (`General`, `Accounts`, `Providers`,
//! `Instructions`, `Skills`, `Voice`, `Mesh`) and a scrollable right configuration pane.

use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Instant;

use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::{
    AnyElement, App, ElementId, FontWeight, Hsla, InteractiveElement as _, IntoElement,
    ParentElement as _, RenderOnce, SharedString, StatefulInteractiveElement as _, Styled as _,
    Window, div, px, rgb,
};

use crate::icons::{self, UiGlyph};
use crate::theme::{BeepPalette, RADIUS_SM, RADIUS_XS, mono_font, sans_font};

/// Fixed height of the Settings top page header (`42px`).
pub const SETTINGS_HEADER_HEIGHT_PX: f32 = 42.0;

/// Fixed width of the left Settings category rail (`200px`).
pub const SETTINGS_RAIL_WIDTH_PX: f32 = 200.0;

/// Maximum width of the right Settings content column.
pub const SETTINGS_MAX_WIDTH_PX: f32 = 760.0;

/// Default GPUI backend identifier displayed in Mesh settings.
pub const DEFAULT_GPUI_BACKEND: &str = "gpui-pre (0.3.0)";

/// Default plugin UI policy displayed in Mesh settings.
pub const DEFAULT_PLUGIN_UI_POLICY: &str = "OpenUI declarative trees";

/// Default local Whisper voice model summary.
pub const DEFAULT_VOICE_MODEL_LABEL: &str = "whisper-large-v3-turbo (local)";

/// Settings category displayed in the `200px` left navigation rail.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum SettingsSection {
    #[default]
    General,
    Accounts,
    Providers,
    Instructions,
    Skills,
    Voice,
    Mesh,
}

impl SettingsSection {
    /// All settings sections in left-rail display order.
    pub const ALL: [Self; 7] = [
        Self::General,
        Self::Accounts,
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
            Self::Providers => "Providers",
            Self::Instructions => "Instructions",
            Self::Skills => "Skills",
            Self::Voice => "Voice",
            Self::Mesh => "Mesh",
        }
    }

    /// Descriptive subtitle displayed at the top of each section's detail pane.
    pub const fn subtitle(self) -> &'static str {
        match self {
            Self::General => "Appearance, startup behavior, notifications, and window restoration.",
            Self::Accounts => {
                "Connected coding agent harnesses and their default model selections."
            }
            Self::Providers => {
                "API routing, OpenRouter Zero Data Retention policy, and provider priority."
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
}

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

/// Snapshot state rendered by the multi-section Beep Settings view.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SettingsState {
    pub active_section: SettingsSection,
    pub dark_theme: bool,
    pub launch_at_login: bool,
    pub agent_notifications: bool,
    pub window_restoration: bool,
    pub accounts: Vec<HarnessAccountSummary>,
    pub api_routing_mode: String,
    pub openrouter_zdr_only: bool,
    pub provider_priority: Vec<String>,
    pub instructions_path: PathBuf,
    pub instructions_preview: String,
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
        let instructions_path = data_folder.join("instructions.md");

        Self {
            active_section: SettingsSection::General,
            dark_theme,
            launch_at_login: false,
            agent_notifications: true,
            window_restoration: true,
            accounts: Self::default_accounts(),
            api_routing_mode: "Direct provider keys with OpenRouter fallback".to_owned(),
            openrouter_zdr_only: true,
            provider_priority: vec![
                "Anthropic".to_owned(),
                "OpenAI".to_owned(),
                "Google Vertex".to_owned(),
                "OpenRouter (ZDR)".to_owned(),
            ],
            instructions_path,
            instructions_preview: "Write plainly and directly.\nRun scoped checks before committing.\nWork inside repository worktrees under .worktrees/.".to_owned(),
            skills_sync_enabled: true,
            skills: Self::default_skills(),
            voice_model_label: DEFAULT_VOICE_MODEL_LABEL.to_owned(),
            voice_model_ready: true,
            push_to_talk: true,
            push_to_talk_shortcut: "Hold Right Option".to_owned(),
            data_folder,
            local_node_status: "Embedded desktop node · online".to_owned(),
            machines_count: 1,
            gpui_backend: DEFAULT_GPUI_BACKEND.to_owned(),
            plugin_ui_policy: DEFAULT_PLUGIN_UI_POLICY.to_owned(),
        }
    }

    /// Default coding agent harnesses (`Claude`, `Codex`, `Antigravity`, `Hermes`, `Pi`, `Flsh`).
    pub fn default_accounts() -> Vec<HarnessAccountSummary> {
        vec![
            HarnessAccountSummary {
                id: "claude".to_owned(),
                name: "Claude".to_owned(),
                connected: true,
                status_label: "Connected · setup-token".to_owned(),
                default_model: "claude-sonnet-4-6".to_owned(),
            },
            HarnessAccountSummary {
                id: "codex".to_owned(),
                name: "Codex".to_owned(),
                connected: true,
                status_label: "Connected · API key shared".to_owned(),
                default_model: "gpt-5.4".to_owned(),
            },
            HarnessAccountSummary {
                id: "agy".to_owned(),
                name: "Antigravity".to_owned(),
                connected: true,
                status_label: "Connected · local CLI".to_owned(),
                default_model: "gemini-3.1-pro".to_owned(),
            },
            HarnessAccountSummary {
                id: "hermes".to_owned(),
                name: "Hermes".to_owned(),
                connected: true,
                status_label: "Connected · local runtime".to_owned(),
                default_model: "hermes-3".to_owned(),
            },
            HarnessAccountSummary {
                id: "pi".to_owned(),
                name: "Pi".to_owned(),
                connected: true,
                status_label: "Connected · OpenRouter".to_owned(),
                default_model: "claude-sonnet-4-6".to_owned(),
            },
            HarnessAccountSummary {
                id: "flsh".to_owned(),
                name: "Flsh".to_owned(),
                connected: true,
                status_label: "Connected · mesh harness".to_owned(),
                default_model: "flsh-coder".to_owned(),
            },
        ]
    }

    /// Default installed Beep and local coding skills summary.
    pub fn default_skills() -> Vec<SkillPackSummary> {
        vec![
            SkillPackSummary {
                name: "report".to_owned(),
                scope: "Beep built-in".to_owned(),
                description: "Concise outcome-first task completion reports.".to_owned(),
            },
            SkillPackSummary {
                name: "openui".to_owned(),
                scope: "Beep built-in".to_owned(),
                description: "Declarative interactive cards, tables, and charts in chat."
                    .to_owned(),
            },
            SkillPackSummary {
                name: "github".to_owned(),
                scope: "Beep built-in".to_owned(),
                description: "Pull requests, issues, and CI checks via gh.".to_owned(),
            },
            SkillPackSummary {
                name: "forgejo".to_owned(),
                scope: "Beep built-in".to_owned(),
                description: "Forgejo and Gitea repositories, issues, and actions.".to_owned(),
            },
            SkillPackSummary {
                name: "beep_settings".to_owned(),
                scope: "Beep built-in".to_owned(),
                description: "Inspect and update ZDR, routing, and harness options.".to_owned(),
            },
            SkillPackSummary {
                name: "simplify-code".to_owned(),
                scope: "Local global".to_owned(),
                description: "Architecture audits, ownership boundaries, and simplifications."
                    .to_owned(),
            },
        ]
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
pub type SettingsThemeCallback = Rc<dyn Fn(bool, &mut Window, &mut App)>;

/// Callback invoked when the user opens a local folder or file path.
pub type SettingsOpenPathCallback = Rc<dyn Fn(PathBuf, &mut Window, &mut App)>;

/// Interactive callbacks emitted by [`render_settings_view`].
pub struct SettingsHandlers {
    pub on_select_section: SelectSettingsSectionCallback,
    pub on_set_dark_theme: SettingsThemeCallback,
    pub on_toggle_launch_at_login: SettingsToggleCallback,
    pub on_toggle_notifications: SettingsToggleCallback,
    pub on_toggle_window_restoration: Option<SettingsToggleCallback>,
    pub on_toggle_zdr_only: Option<SettingsToggleCallback>,
    pub on_toggle_skills_sync: Option<SettingsToggleCallback>,
    pub on_toggle_push_to_talk: Option<SettingsToggleCallback>,
    pub on_open_data_folder: Option<SettingsOpenPathCallback>,
    pub on_open_instructions_path: Option<SettingsOpenPathCallback>,
}

impl SettingsHandlers {
    /// No-op callbacks for read-only previews and unit tests.
    pub fn noop() -> Self {
        Self {
            on_select_section: Rc::new(|_, _, _| {}),
            on_set_dark_theme: Rc::new(|_, _, _| {}),
            on_toggle_launch_at_login: Rc::new(|_, _, _| {}),
            on_toggle_notifications: Rc::new(|_, _, _| {}),
            on_toggle_window_restoration: None,
            on_toggle_zdr_only: None,
            on_toggle_skills_sync: None,
            on_toggle_push_to_talk: None,
            on_open_data_folder: None,
            on_open_instructions_path: None,
        }
    }
}

/// Props required to render the multi-section Beep Settings shell.
pub struct SettingsViewProps<'a> {
    pub state: &'a SettingsState,
    pub palette: &'a BeepPalette,
    pub handlers: SettingsHandlers,
}

/// Renders the multi-section Beep Settings shell (`200px` left category rail + section content).
pub fn render_settings_view(props: SettingsViewProps<'_>) -> AnyElement {
    let palette = *props.palette;
    let state = props.state;

    let header = render_header(state.active_section, &palette);
    let left_rail = render_category_rail(
        state,
        &palette,
        Rc::clone(&props.handlers.on_select_section),
    );
    let section_body = render_active_section_pane(state, &palette, &props.handlers);

    let split = div()
        .flex_1()
        .min_h_0()
        .w_full()
        .flex()
        .child(left_rail)
        .child(section_body);

    div()
        .flex_1()
        .min_w_0()
        .h_full()
        .bg(palette.sheet)
        .flex()
        .flex_col()
        .child(header)
        .child(split)
        .into_any_element()
}

fn render_header(active_section: SettingsSection, palette: &BeepPalette) -> AnyElement {
    div()
        .h(px(SETTINGS_HEADER_HEIGHT_PX))
        .flex_shrink_0()
        .w_full()
        .px(px(20.0))
        .bg(palette.sheet)
        .border_b_1()
        .border_color(palette.border)
        .flex()
        .items_center()
        .gap(px(8.0))
        .child(
            div()
                .font_family(sans_font())
                .font_weight(FontWeight::NORMAL)
                .text_size(px(12.0))
                .text_color(palette.muted)
                .child("Settings"),
        )
        .child(
            div()
                .font_family(mono_font())
                .text_size(px(12.0))
                .text_color(palette.dim)
                .child("/"),
        )
        .child(
            div()
                .font_family(sans_font())
                .font_weight(FontWeight::SEMIBOLD)
                .text_size(px(14.0))
                .text_color(palette.fg)
                .child(active_section.label()),
        )
        .into_any_element()
}

fn render_category_rail(
    state: &SettingsState,
    palette: &BeepPalette,
    on_select: SelectSettingsSectionCallback,
) -> AnyElement {
    let palette = *palette;
    let connected_accounts = state.accounts.iter().filter(|a| a.connected).count();

    let mut nav = div().w_full().p(px(8.0)).flex().flex_col().gap(px(2.0));

    for section in SettingsSection::ALL {
        let active = section == state.active_section;
        let cb = Rc::clone(&on_select);
        let item_id = ElementId::Name(SharedString::from(format!(
            "settings-nav-{}",
            section.label().to_ascii_lowercase()
        )));

        let badge: Option<String> = match section {
            SettingsSection::Accounts if connected_accounts > 0 => {
                Some(connected_accounts.to_string())
            }
            SettingsSection::Skills if !state.skills.is_empty() => {
                Some(state.skills.len().to_string())
            }
            SettingsSection::Mesh if state.machines_count > 0 => {
                Some(state.machines_count.to_string())
            }
            _ => None,
        };

        let glyph = match section {
            SettingsSection::General => UiGlyph::Settings,
            SettingsSection::Accounts => UiGlyph::Subagents,
            SettingsSection::Providers => UiGlyph::Terminals,
            SettingsSection::Instructions => UiGlyph::File,
            SettingsSection::Skills => UiGlyph::Artifacts,
            SettingsSection::Voice => UiGlyph::Mic,
            SettingsSection::Mesh => UiGlyph::Changes,
        };
        let text = if active { palette.fg } else { palette.muted };

        let mut row = div()
            .id(item_id)
            .w_full()
            .h(px(28.0))
            .px(px(8.0))
            .rounded(px(RADIUS_SM))
            .bg(if active {
                palette.dark_tint(0.075, palette.bg_selected)
            } else {
                palette.frame.opacity(0.0)
            })
            .cursor_pointer()
            .hover(move |s| if active { s } else { s.bg(palette.bg_hover) })
            .flex()
            .items_center()
            .gap(px(8.0))
            .on_click(move |_, window, cx| cb(section, window, cx))
            .child(icons::render_glyph(glyph, 14.0, text))
            .child(
                div()
                    .flex_1()
                    .font_family(sans_font())
                    .font_weight(FontWeight::NORMAL)
                    .text_size(px(13.0))
                    .text_color(text)
                    .child(section.label()),
            );

        if let Some(count) = badge {
            row = row.child(
                div()
                    .font_family(mono_font())
                    .text_size(px(11.5))
                    .text_color(palette.dim)
                    .child(SharedString::from(count)),
            );
        }

        nav = nav.child(row);
    }

    let footer = div()
        .w_full()
        .px(px(14.0))
        .py(px(10.0))
        .border_t_1()
        .border_color(palette.border)
        .font_family(mono_font())
        .text_size(px(11.5))
        .text_color(palette.dim)
        .child(SharedString::from(format!("Beep · {}", state.gpui_backend)));

    div()
        .w(px(SETTINGS_RAIL_WIDTH_PX))
        .flex_shrink_0()
        .h_full()
        .bg(palette.frame.opacity(0.6))
        .border_r_1()
        .border_color(palette.border)
        .flex()
        .flex_col()
        .justify_between()
        .child(
            div()
                .flex_1()
                .min_h_0()
                .overflow_y_scrollbar()
                .id("settings-rail")
                .child(nav),
        )
        .child(footer)
        .into_any_element()
}

fn render_active_section_pane(
    state: &SettingsState,
    palette: &BeepPalette,
    handlers: &SettingsHandlers,
) -> AnyElement {
    let section_heading = div()
        .font_family(sans_font())
        .text_size(px(12.0))
        .line_height(px(17.0))
        .text_color(palette.muted)
        .child(state.active_section.subtitle());

    let content = match state.active_section {
        SettingsSection::General => render_general_section(state, palette, handlers),
        SettingsSection::Accounts => render_accounts_section(state, palette),
        SettingsSection::Providers => render_providers_section(state, palette, handlers),
        SettingsSection::Instructions => render_instructions_section(state, palette, handlers),
        SettingsSection::Skills => render_skills_section(state, palette, handlers),
        SettingsSection::Voice => render_voice_section(state, palette, handlers),
        SettingsSection::Mesh => render_mesh_section(state, palette, handlers),
    };

    let column = div()
        .w_full()
        .max_w(px(SETTINGS_MAX_WIDTH_PX))
        .mx_auto()
        .px(px(24.0))
        .py(px(18.0))
        .flex()
        .flex_col()
        .gap(px(18.0))
        .child(section_heading)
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

    let rows = [
        render_theme_row(
            state.dark_theme,
            palette,
            Rc::clone(&handlers.on_set_dark_theme),
        ),
        render_switch_row(
            "settings-launch-at-login",
            "Launch at login",
            "Keep Beep ready in the menu bar after signing in to this computer.",
            state.launch_at_login,
            palette,
            Rc::clone(&handlers.on_toggle_launch_at_login),
        ),
        render_switch_row(
            "settings-agent-notifications",
            "Agent notifications",
            "Desktop alert when a coding agent asks a question or finishes a turn.",
            state.agent_notifications,
            palette,
            Rc::clone(&handlers.on_toggle_notifications),
        ),
        render_switch_row(
            "settings-window-restoration",
            "Window restoration",
            "Reopen your last active project, session, and window bounds on launch.",
            state.window_restoration,
            palette,
            restore_cb,
        ),
    ];

    render_section("Preferences", setting_rows(rows, palette), palette)
}

fn render_accounts_section(state: &SettingsState, palette: &BeepPalette) -> AnyElement {
    let mut rows = Vec::new();

    for account in &state.accounts {
        let dot_color = if account.connected {
            palette.ok
        } else {
            palette.dim
        };

        let badge = div()
            .flex()
            .items_center()
            .gap(px(12.0))
            .child(
                div()
                    .font_family(mono_font())
                    .font_weight(FontWeight::NORMAL)
                    .text_size(px(11.5))
                    .text_color(palette.muted)
                    .child(SharedString::from(account.default_model.clone())),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .child(div().w(px(6.0)).h(px(6.0)).rounded_full().bg(dot_color))
                    .child(
                        div()
                            .font_family(sans_font())
                            .font_weight(FontWeight::NORMAL)
                            .text_size(px(12.0))
                            .text_color(if account.connected {
                                palette.fg
                            } else {
                                palette.muted
                            })
                            .child(if account.connected {
                                "Ready"
                            } else {
                                "Not signed in"
                            }),
                    ),
            );

        rows.push(render_row_shell(
            &account.name,
            &account.status_label,
            badge.into_any_element(),
            palette,
        ));
    }

    render_section("Coding harnesses", setting_rows(rows, palette), palette)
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

    let priority_chain = if state.provider_priority.is_empty() {
        "Default".to_owned()
    } else {
        state.provider_priority.join(" -> ")
    };

    let rows = [
        render_static_value_row(
            "API routing",
            "How model requests route across direct provider keys and mesh proxies.",
            &state.api_routing_mode,
            false,
            palette,
        ),
        render_switch_row(
            "settings-openrouter-zdr",
            "Zero Data Retention (ZDR)",
            "Restrict OpenRouter fallback routes to endpoints with zero prompt retention.",
            state.openrouter_zdr_only,
            palette,
            zdr_cb,
        ),
        render_static_value_row(
            "Provider priority",
            "Preferred upstream order when multiple providers serve the selected model.",
            &priority_chain,
            true,
            palette,
        ),
    ];

    render_section("Routing & privacy", setting_rows(rows, palette), palette)
}

fn render_instructions_section(
    state: &SettingsState,
    palette: &BeepPalette,
    handlers: &SettingsHandlers,
) -> AnyElement {
    let path_rows = [render_path_row(
        "settings-open-instructions",
        "Instructions file",
        "Layered between each harness's local AGENTS.md and repository rules.",
        &state.instructions_path,
        palette,
        handlers.on_open_instructions_path.clone(),
    )];

    let preview_box = div()
        .w_full()
        .p(px(12.0))
        .font_family(mono_font())
        .font_weight(FontWeight::NORMAL)
        .text_size(px(11.5))
        .line_height(px(18.0))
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
        .gap(px(18.0))
        .child(render_section(
            "Location",
            setting_rows(path_rows, palette),
            palette,
        ))
        .child(render_section(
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
        "Keep global SKILL.md libraries synchronized across paired machines.",
        state.skills_sync_enabled,
        palette,
        sync_cb,
    )];

    let mut skill_rows = Vec::new();

    for skill in &state.skills {
        let scope_label = div()
            .font_family(mono_font())
            .font_weight(FontWeight::NORMAL)
            .text_size(px(11.5))
            .text_color(palette.dim)
            .child(SharedString::from(skill.scope.clone()));

        skill_rows.push(render_row_shell(
            &skill.name,
            &skill.description,
            scope_label.into_any_element(),
            palette,
        ));
    }

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(18.0))
        .child(render_section(
            "Synchronization",
            setting_rows(sync_rows, palette),
            palette,
        ))
        .child(render_section(
            "Installed skills",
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
        .flex()
        .items_center()
        .gap(px(7.0))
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
                .font_family(mono_font())
                .font_weight(FontWeight::NORMAL)
                .text_size(px(11.5))
                .text_color(palette.fg)
                .child(SharedString::from(state.voice_model_label.clone())),
        );

    let rows = [
        render_row_shell(
            "Local Whisper model",
            "On-device dictation engine used for composer voice input.",
            model_status.into_any_element(),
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
        render_static_value_row(
            "Push-to-talk key",
            "Keyboard shortcut monitored while Beep is focused.",
            &state.push_to_talk_shortcut,
            true,
            palette,
        ),
    ];

    render_section("Dictation & Whisper", setting_rows(rows, palette), palette)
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

    let rows = [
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
        render_static_value_row(
            "Mesh machines",
            "Paired desktops, phones, and Linux/macOS compute nodes.",
            &machines_value,
            true,
            palette,
        ),
        render_static_value_row(
            "GPUI backend",
            "Native GPU renderer and component kit version.",
            &state.gpui_backend,
            true,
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

    render_section("Mesh & runtime", setting_rows(rows, palette), palette)
}

fn setting_rows(rows: impl IntoIterator<Item = AnyElement>, palette: &BeepPalette) -> AnyElement {
    let mut list = div().w_full().flex().flex_col();
    for (index, row) in rows.into_iter().enumerate() {
        if index != 0 {
            list = list.child(
                div()
                    .mx(px(14.0))
                    .h(px(1.0))
                    .flex_shrink_0()
                    .bg(palette.dark_tint(0.05, palette.border)),
            );
        }
        list = list.child(row);
    }
    list.into_any_element()
}

fn render_section(title: &str, list: AnyElement, palette: &BeepPalette) -> AnyElement {
    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(6.0))
        .child(
            div()
                .font_family(mono_font())
                .font_weight(FontWeight::MEDIUM)
                .text_size(px(10.0))
                .text_color(palette.muted)
                .child(SharedString::from(title.to_ascii_uppercase())),
        )
        .child(
            div()
                .w_full()
                .rounded(px(9.0))
                .bg(if palette.dark {
                    Hsla::from(rgb(0x141519)).opacity(0.86)
                } else {
                    palette.bg_surface
                })
                .border_1()
                .border_color(palette.border)
                .overflow_hidden()
                .child(list),
        )
        .into_any_element()
}

fn render_theme_row(
    dark_theme: bool,
    palette: &BeepPalette,
    on_set_dark: SettingsThemeCallback,
) -> AnyElement {
    let palette = *palette;
    let mut control = div()
        .p(px(2.0))
        .rounded(px(RADIUS_SM))
        .bg(palette.dark_tint(0.025, palette.bg_surface))
        .border_1()
        .border_color(palette.border)
        .flex()
        .items_center()
        .gap(px(2.0));

    for (id, label, dark) in [
        ("settings-theme-dark", "Dark", true),
        ("settings-theme-light", "Light", false),
    ] {
        let active = dark_theme == dark;
        let select = Rc::clone(&on_set_dark);
        let mut segment = div()
            .id(id)
            .h(px(22.0))
            .px(px(10.0))
            .rounded(px(RADIUS_XS))
            .flex()
            .items_center()
            .font_family(sans_font())
            .text_size(px(12.0))
            .child(label);
        segment = if active {
            segment
                .bg(palette.dark_tint(0.085, palette.bg_selected))
                .text_color(palette.fg)
        } else {
            segment
                .text_color(palette.muted)
                .cursor_pointer()
                .hover(move |s| s.bg(palette.bg_hover))
                .on_click(move |_, window, cx| select(dark, window, cx))
        };
        control = control.child(segment);
    }

    render_row_shell(
        "Theme",
        "Choose a dark or light appearance.",
        control.into_any_element(),
        &palette,
    )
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
            .relative()
            .rounded_full()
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
                    .bg(Hsla::from(rgb(0xFFFFFF))),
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

    let mut trailing = div().flex().items_center().gap(px(10.0)).min_w_0().child(
        div()
            .min_w_0()
            .max_w(px(320.0))
            .px(px(8.0))
            .rounded(px(RADIUS_SM))
            .bg(palette.code_background())
            .border_1()
            .border_color(palette.border)
            .line_height(px(24.0))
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
                .h(px(26.0))
                .px(px(10.0))
                .rounded(px(RADIUS_SM))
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
        .font_family(if mono { mono_font() } else { sans_font() })
        .font_weight(FontWeight::NORMAL)
        .text_size(px(if mono { 11.5 } else { 12.0 }))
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
    div()
        .w_full()
        .py(px(10.0))
        .px(px(14.0))
        .flex()
        .items_center()
        .justify_between()
        .gap(px(16.0))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(2.0))
                .child(
                    div()
                        .font_family(sans_font())
                        .font_weight(FontWeight::MEDIUM)
                        .text_size(px(13.5))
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
                .min_w_0()
                .max_w(gpui_kit::relative(0.55))
                .child(control),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::{
        DEFAULT_GPUI_BACKEND, DEFAULT_PLUGIN_UI_POLICY, DEFAULT_VOICE_MODEL_LABEL, SettingsSection,
        SettingsState,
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
        assert_eq!(
            state.instructions_path,
            PathBuf::from("/srv/project/data/instructions.md")
        );

        let light = SettingsState::new(false, PathBuf::from("/srv/project/data"));
        assert_eq!(light.theme_label(), "Light");
    }

    #[test]
    fn lists_all_seven_sections_and_six_harnesses() {
        assert_eq!(SettingsSection::ALL.len(), 7);
        assert_eq!(
            SettingsSection::ALL.map(SettingsSection::label),
            [
                "General",
                "Accounts",
                "Providers",
                "Instructions",
                "Skills",
                "Voice",
                "Mesh",
            ]
        );

        let state = SettingsState::default();
        let names: Vec<&str> = state.accounts.iter().map(|a| a.name.as_str()).collect();
        assert_eq!(
            names,
            vec!["Claude", "Codex", "Antigravity", "Hermes", "Pi", "Flsh"]
        );
        assert!(state.openrouter_zdr_only);
        assert!(!state.skills.is_empty());
    }
}
