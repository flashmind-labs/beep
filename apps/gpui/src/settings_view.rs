//! Uniform Calm Settings screen with `1px` hairline-separated rows, pure achromatic
//! toggles, and monospace paths and runtime identifiers.

use std::path::{Path, PathBuf};
use std::rc::Rc;

use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::{
    AnyElement, App, FontWeight, InteractiveElement as _, IntoElement as _, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, Window, div, px,
};

use crate::theme::{BeepPalette, RADIUS_MD, RADIUS_SM, mono_font, sans_font};

/// Fixed height of the Settings top page header.
pub const SETTINGS_HEADER_HEIGHT_PX: f32 = 40.0;

/// Maximum width of the centered Settings column.
pub const SETTINGS_MAX_WIDTH_PX: f32 = 760.0;

/// Default GPUI backend identifier displayed in Phase 1.
pub const DEFAULT_GPUI_BACKEND: &str = "gpui-pre (0.3.0)";

/// Default plugin UI policy displayed in Settings.
pub const DEFAULT_PLUGIN_UI_POLICY: &str = "OpenUI declarative trees";

/// Snapshot state rendered by the Calm Settings view.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SettingsState {
    pub dark_theme: bool,
    pub launch_at_login: bool,
    pub agent_notifications: bool,
    pub data_folder: PathBuf,
    pub gpui_backend: String,
    pub plugin_ui_policy: String,
}

impl SettingsState {
    /// Creates a `SettingsState` with Phase 1 GPUI backend and OpenUI plugin defaults.
    pub fn new(dark_theme: bool, data_folder: PathBuf) -> Self {
        Self {
            dark_theme,
            launch_at_login: false,
            agent_notifications: true,
            data_folder,
            gpui_backend: DEFAULT_GPUI_BACKEND.to_owned(),
            plugin_ui_policy: DEFAULT_PLUGIN_UI_POLICY.to_owned(),
        }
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

/// Callback invoked when the user flips a boolean setting.
pub type SettingsToggleCallback = Rc<dyn Fn(bool, &mut Window, &mut App)>;

/// Callback invoked when the user switches between Dark and Light themes.
pub type SettingsThemeCallback = Rc<dyn Fn(bool, &mut Window, &mut App)>;

/// Callback invoked when the user opens the local data folder.
pub type SettingsOpenPathCallback = Rc<dyn Fn(PathBuf, &mut Window, &mut App)>;

/// Interactive callbacks emitted by [`render_settings_view`].
pub struct SettingsHandlers {
    pub on_set_dark_theme: SettingsThemeCallback,
    pub on_toggle_launch_at_login: SettingsToggleCallback,
    pub on_toggle_notifications: SettingsToggleCallback,
    pub on_open_data_folder: Option<SettingsOpenPathCallback>,
}

impl SettingsHandlers {
    /// No-op callbacks for read-only previews and unit tests.
    pub fn noop() -> Self {
        Self {
            on_set_dark_theme: Rc::new(|_, _, _| {}),
            on_toggle_launch_at_login: Rc::new(|_, _, _| {}),
            on_toggle_notifications: Rc::new(|_, _, _| {}),
            on_open_data_folder: None,
        }
    }
}

/// Props required to render the Calm Settings view.
pub struct SettingsViewProps<'a> {
    pub state: &'a SettingsState,
    pub palette: &'a BeepPalette,
    pub handlers: SettingsHandlers,
}

/// Renders the uniform Calm Settings screen.
pub fn render_settings_view(props: SettingsViewProps<'_>) -> AnyElement {
    let palette = *props.palette;
    let state = props.state;

    let header = div()
        .h(px(SETTINGS_HEADER_HEIGHT_PX))
        .flex_shrink_0()
        .w_full()
        .px(px(20.0))
        .bg(palette.sheet)
        .border_b_1()
        .border_color(palette.border)
        .flex()
        .items_center()
        .child(
            div()
                .font_family(sans_font())
                .font_weight(FontWeight::NORMAL)
                .text_size(px(14.5))
                .text_color(palette.fg)
                .child("Settings"),
        );

    let general_rows = div()
        .w_full()
        .border_t_1()
        .border_color(palette.border)
        .flex()
        .flex_col()
        .child(render_theme_row(
            state.dark_theme,
            &palette,
            Rc::clone(&props.handlers.on_set_dark_theme),
        ))
        .child(render_switch_row(
            "settings-launch-at-login",
            "Launch at login",
            "Start Beep quietly when you sign in to this computer.",
            state.launch_at_login,
            &palette,
            Rc::clone(&props.handlers.on_toggle_launch_at_login),
        ))
        .child(render_switch_row(
            "settings-agent-notifications",
            "Agent notifications",
            "Desktop alert when a session needs your answer or finishes.",
            state.agent_notifications,
            &palette,
            Rc::clone(&props.handlers.on_toggle_notifications),
        ));

    let runtime_rows = div()
        .w_full()
        .border_t_1()
        .border_color(palette.border)
        .flex()
        .flex_col()
        .child(render_data_folder_row(
            &state.data_folder,
            &palette,
            props.handlers.on_open_data_folder.clone(),
        ))
        .child(render_static_value_row(
            "GPUI backend",
            "Native GPU renderer and component kit version.",
            &state.gpui_backend,
            true,
            &palette,
        ))
        .child(render_static_value_row(
            "Plugin UIs",
            "Declarative extension rendering policy.",
            &state.plugin_ui_policy,
            false,
            &palette,
        ));

    let column = div()
        .w_full()
        .max_w(px(SETTINGS_MAX_WIDTH_PX))
        .mx_auto()
        .px(px(24.0))
        .py(px(22.0))
        .flex()
        .flex_col()
        .gap(px(28.0))
        .child(render_section(
            "Preferences",
            general_rows.into_any_element(),
            &palette,
        ))
        .child(render_section(
            "Runtime",
            runtime_rows.into_any_element(),
            &palette,
        ));

    let scroll = div()
        .flex_1()
        .min_h_0()
        .w_full()
        .overflow_y_scrollbar()
        .id("settings-view-scroll")
        .child(column);

    div()
        .flex_1()
        .min_w_0()
        .h_full()
        .bg(palette.sheet)
        .flex()
        .flex_col()
        .child(header)
        .child(scroll)
        .into_any_element()
}

fn render_section(title: &str, list: AnyElement, palette: &BeepPalette) -> AnyElement {
    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(10.0))
        .child(
            div()
                .font_family(sans_font())
                .font_weight(FontWeight::NORMAL)
                .text_size(px(13.5))
                .text_color(palette.fg)
                .child(SharedString::from(title.to_owned())),
        )
        .child(list)
        .into_any_element()
}

fn render_theme_row(
    dark_theme: bool,
    palette: &BeepPalette,
    on_set_dark: SettingsThemeCallback,
) -> AnyElement {
    let palette = *palette;
    let on_dark = Rc::clone(&on_set_dark);
    let on_light = on_set_dark;

    let dark_segment = div()
        .id("settings-theme-dark")
        .h(px(28.0))
        .px(px(12.0))
        .rounded(px(RADIUS_SM))
        .bg(if dark_theme {
            palette.active_pill
        } else {
            palette.sheet.opacity(0.0)
        })
        .cursor_pointer()
        .hover(move |s| if dark_theme { s } else { s.bg(palette.hover) })
        .flex()
        .items_center()
        .font_family(sans_font())
        .font_weight(FontWeight::NORMAL)
        .text_size(px(12.5))
        .text_color(if dark_theme {
            palette.fg
        } else {
            palette.muted
        })
        .on_click(move |_, window, cx| {
            if !dark_theme {
                on_dark(true, window, cx);
            }
        })
        .child("Dark");

    let light_segment = div()
        .id("settings-theme-light")
        .h(px(28.0))
        .px(px(12.0))
        .rounded(px(RADIUS_SM))
        .bg(if !dark_theme {
            palette.active_pill
        } else {
            palette.sheet.opacity(0.0)
        })
        .cursor_pointer()
        .hover(move |s| if !dark_theme { s } else { s.bg(palette.hover) })
        .flex()
        .items_center()
        .font_family(sans_font())
        .font_weight(FontWeight::NORMAL)
        .text_size(px(12.5))
        .text_color(if !dark_theme {
            palette.fg
        } else {
            palette.muted
        })
        .on_click(move |_, window, cx| {
            if dark_theme {
                on_light(false, window, cx);
            }
        })
        .child("Light");

    let control = div()
        .p(px(2.0))
        .rounded(px(RADIUS_MD))
        .bg(palette.elevated)
        .border_1()
        .border_color(palette.border)
        .flex()
        .items_center()
        .gap(px(2.0))
        .child(dark_segment)
        .child(light_segment);

    render_row_shell(
        "Theme",
        "Pure achromatic dark or light surface ladder.",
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
    let palette = *palette;

    let switch = div()
        .id(id)
        .h(px(32.0))
        .px(px(12.0))
        .rounded(px(RADIUS_MD))
        .bg(if enabled {
            palette.active_pill
        } else {
            palette.elevated
        })
        .border_1()
        .border_color(if enabled {
            palette.border_strong
        } else {
            palette.border
        })
        .cursor_pointer()
        .hover(move |s| s.border_color(palette.border_strong))
        .flex()
        .items_center()
        .gap(px(8.0))
        .on_click(move |_, window, cx| on_toggle(!enabled, window, cx))
        .child(div().w(px(7.0)).h(px(7.0)).rounded_full().bg(if enabled {
            palette.fg
        } else {
            palette.dim
        }))
        .child(
            div()
                .font_family(sans_font())
                .font_weight(FontWeight::NORMAL)
                .text_size(px(12.5))
                .text_color(if enabled { palette.fg } else { palette.muted })
                .child(if enabled { "On" } else { "Off" }),
        );

    render_row_shell(label, description, switch.into_any_element(), &palette)
}

fn render_data_folder_row(
    data_folder: &Path,
    palette: &BeepPalette,
    on_open: Option<SettingsOpenPathCallback>,
) -> AnyElement {
    let palette = *palette;
    let display_path = data_folder.display().to_string();

    let mut trailing = div().flex().items_center().gap(px(10.0)).min_w_0().child(
        div()
            .max_w(px(340.0))
            .truncate()
            .font_family(mono_font())
            .text_size(px(12.0))
            .text_color(palette.muted)
            .child(SharedString::from(display_path)),
    );

    if let Some(open_cb) = on_open {
        let folder = data_folder.to_path_buf();
        trailing = trailing.child(
            div()
                .id("settings-open-data-folder")
                .h(px(28.0))
                .px(px(10.0))
                .rounded(px(RADIUS_SM))
                .bg(palette.elevated)
                .border_1()
                .border_color(palette.border)
                .cursor_pointer()
                .hover(move |s| s.bg(palette.active_pill))
                .flex()
                .items_center()
                .font_family(sans_font())
                .text_size(px(12.0))
                .text_color(palette.fg)
                .on_click(move |_, window, cx| open_cb(folder.clone(), window, cx))
                .child("Open"),
        );
    }

    render_row_shell(
        "Data folder",
        "Local mesh keys, state store, and cached logs.",
        trailing.into_any_element(),
        &palette,
    )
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
        .text_size(px(12.5))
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
        .py(px(14.0))
        .border_b_1()
        .border_color(palette.border)
        .flex()
        .items_center()
        .justify_between()
        .gap(px(20.0))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(3.0))
                .child(
                    div()
                        .font_family(sans_font())
                        .font_weight(FontWeight::NORMAL)
                        .text_size(px(14.5))
                        .text_color(palette.fg)
                        .child(SharedString::from(label.to_owned())),
                )
                .child(
                    div()
                        .font_family(sans_font())
                        .text_size(px(12.5))
                        .text_color(palette.muted)
                        .child(SharedString::from(description.to_owned())),
                ),
        )
        .child(div().flex_shrink_0().child(control))
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::{DEFAULT_GPUI_BACKEND, DEFAULT_PLUGIN_UI_POLICY, SettingsState};
    use std::path::PathBuf;

    #[test]
    fn initializes_phase_one_runtime_defaults() {
        let state = SettingsState::new(true, PathBuf::from("/srv/project/data"));
        assert_eq!(state.theme_label(), "Dark");
        assert!(!state.launch_at_login);
        assert!(state.agent_notifications);
        assert_eq!(state.gpui_backend, DEFAULT_GPUI_BACKEND);
        assert_eq!(DEFAULT_PLUGIN_UI_POLICY, "OpenUI declarative trees");
        assert_eq!(state.plugin_ui_policy, DEFAULT_PLUGIN_UI_POLICY);

        let light = SettingsState::new(false, PathBuf::from("/srv/project/data"));
        assert_eq!(light.theme_label(), "Light");
    }
}
