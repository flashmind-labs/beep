//! Root 3-pane GPUI workspace (`Sidebar | MainScreen | optional RightDock`)
//! plus instant `Cmd+K` / `Ctrl+K` Command Palette overlay.
//!
//! Subscribes to `AppController` events through an async channel and only calls
//! `cx.notify()` when state actually changes (0 fps while idle).

use std::borrow::Cow;
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::io::Read as _;
use std::path::{Component, Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use beep_controller::diff::parse_unified_diff;
use beep_controller::state::{
    FileBrowserAction, MeshBanner, SendPromptRequest, SessionImageState, StartSessionRequest,
};
use beep_controller::{
    AppEvent, ChatEntry, ControllerHandle, DesktopSetting, DeviceAction, DiffScope, ForgeNotice,
    Note, NoteKind, NoteTarget, PendingQuestion, ProjectSource, ProjectSummary, RowStatus,
    SessionDetail, SessionMoveAction, SessionMoveStatus, SessionRow, SideChat, VoiceState,
    VoiceStatus, WorktreeDiff, WorktreeSummary,
};
use gpui_kit::component::Sizable as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{
    Backspace as InputBackspace, Escape as InputEscape, Input, InputEvent, InputState,
    SelectAll as InputSelectAll, Textarea, TextareaState,
};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::{
    AnyElement, AnyView, AppContext as _, ClipboardItem, Context, ElementId, Entity, FocusHandle,
    Focusable, FontWeight, Hsla, InteractiveElement as _, IntoElement, KeyDownEvent, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, ParentElement as _, Pixels, Point, Render,
    RenderImage, ScrollHandle, SharedString, StatefulInteractiveElement as _, Styled as _,
    Subscription, Window, WindowControlArea, div, img, point, px, rgb,
};
use serde::{Deserialize, Serialize};
use tokio::sync::mpsc::UnboundedReceiver;

use crate::artifact_router::{
    ArtifactKind, classify_artifact_path, extract_artifact_links, strip_artifact_anchor,
};
use crate::chat_pane::{
    CHAT_COLUMN_MAX_WIDTH_PX, ChatImageOpenCallback, ChatImageResolver, ChatImageStatus,
    ChatPaneHandlers, ChatPaneProps, MAX_INITIAL_VISIBLE_ENTRIES, SESSION_TOP_BAR_HEIGHT_PX,
    SessionTopBarProps, StartScreen, ToolFoldOverride, chat_entry_matches_query, context_percent,
    context_size_label, infer_worktree_branch, render_chat_pane, render_session_top_bar,
};
use crate::composer::{Composer, ComposerEvent, ComposerTarget, is_supported_image_ext};
use crate::credential_settings::CredentialSettings;
use crate::device_view::{
    DeviceMirrorPane, DevicePaneEvent, DevicePaneItem, decode_frame_render_image,
    fit_screenshot_dimensions,
};
use crate::diff_view::{DiffPane, DiffPaneEvent};
use crate::draw_view::{DrawEvent, DrawView};
use crate::file_tree::{
    FileNode, FileTreeEvent, FileTreePane, file_name_error, is_previewable_path, join_rel_path,
    parent_rel_path, selection_roots,
};
use crate::home_view::{HomeTab, HomeView, HomeViewData, HomeViewEvent};
use crate::icons;
use crate::machines_view::{MachinesViewProps, render_machines_view};
use crate::openui_view::OpenUiAction;
use crate::page::{SHEET_INSET_PX, sheet};
use crate::palette_view::{CommandPalette, PaletteCommand, PaletteEvent};
use crate::pdf_view::PdfPreviewPane;
use crate::platform::{
    Autostart, SavedWindowBounds,
    editors::{self, Editor},
    open_external, open_external_url, send_notification,
};
use crate::project_menu::{ProjectAction, ProjectMenus};
use crate::project_routines::ProjectRoutinesView;
use crate::project_sheets::{ProjectHarnesses, RemoveProject, RenameProject};
use crate::project_skills::{PanelEvent, ProjectSkillsView};
use crate::projects_view::{
    GroupAction, GroupActionCallback, ProjectRailProps, ProjectTab, ProjectsView,
    ProjectsViewProps, is_open_conversation, render_project_rail,
};
use crate::session_intro::next_intro;
use crate::settings_view::{
    PanelDock, SettingsHandlers, SettingsSection, SettingsState, SettingsViewProps,
    SkillPackSummary, render_settings_view,
};
use crate::sheet_view::{SheetSource, SheetView};
use crate::shortcuts::{
    ShortcutContext, ShortcutsSheet, ShortcutsSheetEvent, WorkspaceShortcut,
    resolve_workspace_shortcut,
};
pub use crate::sidebar::MainScreen;
use crate::sidebar::{
    MACOS_TITLEBAR_SPACER_PX, ProjectTreeNode, SIDEBAR_WIDTH_PX, SidebarHandlers, SidebarProps,
    group_project_refs_tree, render_sidebar, split_pinned_projects,
};
use crate::status::render_status_indicator;
use crate::svg_view::{SvgPreviewPane, qr_render_image};
use crate::terminal::{TerminalPane, TerminalPaneEvent};
use crate::terminals_view::{TerminalsViewHandlers, TerminalsViewProps, render_terminals_view};
use crate::theme::{
    BeepPalette, RADIUS_MD, RADIUS_SM, RADIUS_XS, Skin, apply_beep_theme, chrome_font, label,
    mono_font, sans_font,
};
use crate::timeline_view::{
    TimelineKeyOutcome, TimelineLayoutInput, TimelineSplit, TimelineViewHandlers,
    TimelineViewProps, TimelineViewState, build_timeline_layout, handle_timeline_key_down,
    render_timeline_view,
};
pub use crate::top_bar_popovers::TopBarPopover;
use crate::top_bar_popovers::{
    PopoverAction, PopoverHandler, TopBarAction, TopBarCluster, UsagePopoverState,
    notification_items, render_notifications_popover, render_usage_popover,
};
use crate::viewer_3d::{Viewer3dPane, load_gltf_bytes, load_obj_bytes, load_stl_bytes};
use crate::webview::LazyHtmlPreview;
use gpui_kit::component::menu::{ContextMenuExt as _, DropdownMenu as _, PopupMenuItem};
use gpui_kit::prelude::FluentBuilder as _;

/// Default width of the optional right dock (`Files`, `Changes`, `Artifacts`, `Subagents`, `Terminal`, `Devices`, or previews).
pub const RIGHT_DOCK_WIDTH_PX: f32 = 496.0;

/// Minimum clamped width of the left navigation sidebar (`180px`).
pub const SIDEBAR_MIN_WIDTH_PX: f32 = 180.0;

/// Maximum clamped width of the left navigation sidebar (`420px`).
pub const SIDEBAR_MAX_WIDTH_PX: f32 = 420.0;

/// Minimum clamped width of the right dock (`280px`).
pub const RIGHT_DOCK_MIN_WIDTH_PX: f32 = 280.0;

/// Minimum horizontal space reserved outside the right dock (`360px`).
pub const RIGHT_DOCK_CENTER_RESERVE_PX: f32 = 360.0;

/// Default height of the bottom split pane inside the right dock (`300px`).
pub const DEFAULT_RIGHT_BOTTOM_HEIGHT_PX: f32 = 300.0;

/// Minimum clamped height of the bottom split pane inside the right dock (`150px`).
pub const RIGHT_BOTTOM_MIN_HEIGHT_PX: f32 = 150.0;

/// Minimum vertical space reserved above the bottom split pane (`200px`).
pub const RIGHT_BOTTOM_TOP_RESERVE_PX: f32 = 200.0;

/// Interactive thickness (`6px`) of resize splitters around a centered `1px` line.
const RESIZE_SPLITTER_THICKNESS_PX: f32 = 6.0;

/// Local JSON file under `AppPaths::root()` persisting dock widths, split height, and tab order.
const DOCK_LAYOUT_FILENAME: &str = "dock-layout.json";

/// Fixed height of the Right Dock top tab bar (`36px`).
pub const RIGHT_DOCK_TAB_BAR_HEIGHT_PX: f32 = 36.0;

/// Fixed height of the inline Find in Conversation bar (`34px`).
pub const CHAT_FIND_BAR_HEIGHT_PX: f32 = 34.0;

/// Default UI zoom scale factor (`1.0` -> `16px` rem).
pub const UI_ZOOM_DEFAULT: f32 = 1.0;

/// Minimum clamped UI zoom scale factor (`0.75`).
pub const UI_ZOOM_MIN: f32 = 0.75;

/// Maximum clamped UI zoom scale factor (`1.50`).
pub const UI_ZOOM_MAX: f32 = 1.50;

/// Step size per `ZoomIn` / `ZoomOut` shortcut (`0.08`).
pub const UI_ZOOM_STEP: f32 = 0.08;

/// Width of the collapsed sidebar rail on non-macOS platforms.
const COLLAPSED_SIDEBAR_RAIL_PX: f32 = 38.0;

/// Raster resolution (2x `148px` slot) used for crisp HiDPI mesh pairing QR codes.
const PAIRING_QR_RASTER_PX: u32 = 296;

/// Byte cap when loading local code or patch files into the native right-dock preview.
const MAX_LOCAL_PREVIEW_BYTES: usize = 256 * 1024;

/// Line cap when rendering local source code files in the native right-dock preview.
const MAX_LOCAL_CODE_LINES: usize = 1_000;

/// Maximum number of entries retained in the back/forward navigation stack.
pub const MAX_NAV_HISTORY: usize = 50;

/// Ordered primary Right Dock tabs cycled via `Ctrl+Tab` / `Ctrl+Shift+Tab`.
const DOCK_CYCLE_TABS: [RightDockMode; 5] = [
    RightDockMode::Files,
    RightDockMode::Diff,
    RightDockMode::Artifacts,
    RightDockMode::Subagents,
    RightDockMode::Terminal,
];

/// Destination recorded in the lightweight back/forward navigation stack (`Cmd+[` / `Cmd+]`).
/// A message on its way back to the field of its conversation.
enum Returned {
    /// The machine did not take it.
    Refused(SendPromptRequest),
    /// Taken out of the queue to edit.
    Taken(SendPromptRequest),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NavEntry {
    Home(HomeTab),
    Terminals,
    Timeline,
    Projects {
        project_id: Option<String>,
        tab: ProjectTab,
    },
    Machines {
        machine_id: Option<String>,
    },
    Settings(SettingsSection),
    Session {
        machine_id: String,
        session_id: String,
    },
    NewSession {
        project_id: Option<String>,
    },
}

/// Active panel mounted in the optional right dock.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RightDockMode {
    Document(u64),
    #[default]
    Closed,
    Diff,
    Files,
    Artifacts,
    Subagents,
    Devices,
    Terminal,
    HtmlPreview,
    PdfPreview,
    Model3dPreview,
    SvgPreview,
    FilePreview,
}

impl RightDockMode {
    /// Alias matching original Beep's `Changes` dock tab name.
    #[allow(non_upper_case_globals)]
    pub const Changes: Self = Self::Diff;

    /// Alias for native image preview hosted in [`Self::FilePreview`].
    #[allow(non_upper_case_globals)]
    pub const ImagePreview: Self = Self::FilePreview;

    /// True when the right dock is displaying any artifact or file preview surface.
    pub const fn is_preview(self) -> bool {
        matches!(
            self,
            Self::HtmlPreview
                | Self::PdfPreview
                | Self::Model3dPreview
                | Self::SvgPreview
                | Self::FilePreview
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ResizeAxis {
    Sidebar,
    RightDock,
    ArtifactList,
    RightBottomSplit,
    BelowSplit,
}

#[derive(Debug, Clone, Copy)]
struct ActivePaneResize {
    axis: ResizeAxis,
    start_x: f32,
    start_y: f32,
    start_size: f32,
}

/// Movable and splittable tab kind in the Right Dock (`Top` and optional `Bottom` split).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum DockTabKind {
    Document(u64),
    Files,
    Changes,
    Artifacts,
    Agents,
    Terminal,
    Devices,
}

impl DockTabKind {
    /// Alias matching `Diff` naming in review shortcuts.
    #[allow(non_upper_case_globals)]
    pub const Diff: Self = Self::Changes;

    /// Default ordered tabs mounted in the Top right dock on first launch.
    pub const DEFAULT_TOP: [Self; 4] = [Self::Files, Self::Changes, Self::Artifacts, Self::Agents];

    /// Label rendered inside the dock tab bar and drag ghost pill.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Document(_) => "Tab",
            Self::Files => "Files",
            Self::Changes => "Changes",
            Self::Artifacts => "Artifacts",
            Self::Agents => "Agents",
            Self::Terminal => "Terminal",
            Self::Devices => "Devices",
        }
    }

    const fn element_id(self, slot: DockSlot) -> &'static str {
        match (slot, self) {
            (_, Self::Document(_)) => "document",
            (DockSlot::Below, Self::Files) => "below-files",
            (DockSlot::Below, Self::Changes) => "below-changes",
            (DockSlot::Below, Self::Artifacts) => "below-artifacts",
            (DockSlot::Below, Self::Agents) => "below-agents",
            (DockSlot::Below, Self::Terminal) => "below-terminal",
            (DockSlot::Below, Self::Devices) => "below-devices",
            (DockSlot::Top, Self::Files) => "right-dock-tab-files",
            (DockSlot::Top, Self::Changes) => "right-dock-tab-changes",
            (DockSlot::Top, Self::Artifacts) => "right-dock-tab-artifacts",
            (DockSlot::Top, Self::Agents) => "right-dock-tab-subagents",
            (DockSlot::Top, Self::Terminal) => "right-dock-tab-terminal",
            (DockSlot::Top, Self::Devices) => "right-dock-tab-devices",
            (DockSlot::Bottom, Self::Files) => "right-bottom-dock-tab-files",
            (DockSlot::Bottom, Self::Changes) => "right-bottom-dock-tab-changes",
            (DockSlot::Bottom, Self::Artifacts) => "right-bottom-dock-tab-artifacts",
            (DockSlot::Bottom, Self::Agents) => "right-bottom-dock-tab-subagents",
            (DockSlot::Bottom, Self::Terminal) => "right-bottom-dock-tab-terminal",
            (DockSlot::Bottom, Self::Devices) => "right-bottom-dock-tab-devices",
        }
    }

    /// Maps a dock tab identifier to its corresponding [`RightDockMode`].
    pub const fn to_dock_mode(self) -> RightDockMode {
        match self {
            Self::Document(id) => RightDockMode::Document(id),
            Self::Files => RightDockMode::Files,
            Self::Changes => RightDockMode::Diff,
            Self::Artifacts => RightDockMode::Artifacts,
            Self::Agents => RightDockMode::Subagents,
            Self::Terminal => RightDockMode::Terminal,
            Self::Devices => RightDockMode::Devices,
        }
    }

    /// Resolves which tab corresponds to `mode`, mapping active previews back to `preview_origin`.
    pub const fn from_dock_mode(
        mode: RightDockMode,
        preview_origin: RightDockMode,
    ) -> Option<Self> {
        match mode {
            RightDockMode::Document(id) => Some(Self::Document(id)),
            RightDockMode::Files => Some(Self::Files),
            RightDockMode::Diff => Some(Self::Changes),
            RightDockMode::Artifacts => Some(Self::Artifacts),
            RightDockMode::Subagents => Some(Self::Agents),
            RightDockMode::Terminal => Some(Self::Terminal),
            RightDockMode::Devices => Some(Self::Devices),
            RightDockMode::HtmlPreview
            | RightDockMode::PdfPreview
            | RightDockMode::Model3dPreview
            | RightDockMode::SvgPreview
            | RightDockMode::FilePreview => match preview_origin {
                RightDockMode::Artifacts => Some(Self::Artifacts),
                _ => Some(Self::Files),
            },
            RightDockMode::Closed => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
enum DockSlot {
    Below,
    Top,
    Bottom,
}

#[derive(Default)]
struct DockTabScroll {
    handle: ScrollHandle,
    selected: Cell<Option<(RightDockMode, usize)>>,
}

impl DockTabScroll {
    // Reveal keyboard selections and reordered tabs without undoing manual scrolling.
    fn reveal(&self, mode: RightDockMode, index: usize) {
        let selection = Some((mode, index));
        if self.selected.replace(selection) != selection {
            self.handle.scroll_to_item(index);
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct DraggedDockTab {
    tab: DockTabKind,
    from: DockSlot,
}

#[derive(Clone, Copy)]
enum DockDrop {
    Place(DockSlot),
    KeepTop,
    PushDown,
    RightEdge,
}

struct DragDockTabGhost {
    label: SharedString,
    source: Rc<Cell<Option<DockSlot>>>,
}

impl Drop for DragDockTabGhost {
    fn drop(&mut self) {
        self.source.set(None);
    }
}

impl Render for DragDockTabGhost {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = BeepPalette::current(cx);
        div()
            .px(px(10.0))
            .py(px(4.0))
            .rounded(px(RADIUS_SM))
            .bg(palette.bg_elevated)
            .border_1()
            .border_color(palette.accent)
            .shadow_md()
            .font_family(chrome_font())
            .font_weight(FontWeight::MEDIUM)
            .text_size(px(11.0))
            .text_color(palette.fg)
            .whitespace_nowrap()
            .child(self.label.clone())
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct SavedDockLayout {
    sidebar_width_px: f32,
    right_dock_width_px: f32,
    right_bottom_height_px: f32,
    top_tabs: Vec<DockTabKind>,
    #[serde(default)]
    bottom_tabs: Vec<DockTabKind>,
    #[serde(default)]
    below_tabs: Vec<DockTabKind>,
    #[serde(default)]
    below_height: f32,
    /// The right pane is folded to its strip. Layouts from before it waited to be asked for
    /// start folded.
    #[serde(default = "folded_at_first")]
    folded: bool,
}

const fn folded_at_first() -> bool {
    true
}

impl Default for SavedDockLayout {
    fn default() -> Self {
        Self {
            sidebar_width_px: SIDEBAR_WIDTH_PX,
            right_dock_width_px: RIGHT_DOCK_WIDTH_PX,
            right_bottom_height_px: DEFAULT_RIGHT_BOTTOM_HEIGHT_PX,
            top_tabs: DockTabKind::DEFAULT_TOP.to_vec(),
            bottom_tabs: Vec::new(),
            below_tabs: vec![],
            below_height: DEFAULT_RIGHT_BOTTOM_HEIGHT_PX,
            folded: folded_at_first(),
        }
    }
}

impl SavedDockLayout {
    fn sanitized(mut self) -> Self {
        for tabs in [
            &mut self.top_tabs,
            &mut self.bottom_tabs,
            &mut self.below_tabs,
        ] {
            tabs.retain(|t| !matches!(t, DockTabKind::Document(_)));
        }
        let sidebar_width_px = clamp_sidebar_width(if self.sidebar_width_px.is_finite() {
            self.sidebar_width_px
        } else {
            SIDEBAR_WIDTH_PX
        });
        let right_dock_width_px = if self.right_dock_width_px.is_finite() {
            self.right_dock_width_px.max(RIGHT_DOCK_MIN_WIDTH_PX)
        } else {
            RIGHT_DOCK_WIDTH_PX
        };
        let right_bottom_height_px = if self.right_bottom_height_px.is_finite() {
            self.right_bottom_height_px.max(RIGHT_BOTTOM_MIN_HEIGHT_PX)
        } else {
            DEFAULT_RIGHT_BOTTOM_HEIGHT_PX
        };
        let (mut top_tabs, mut bottom_tabs) =
            sanitize_dock_tab_lists(self.top_tabs, self.bottom_tabs);
        let mut below_tabs = Vec::new();
        for tab in self.below_tabs {
            if below_tabs.contains(&tab) {
                continue;
            }
            top_tabs.retain(|t| *t != tab);
            bottom_tabs.retain(|t| *t != tab);
            below_tabs.push(tab);
        }
        Self {
            sidebar_width_px,
            right_dock_width_px,
            right_bottom_height_px,
            top_tabs,
            bottom_tabs,
            below_tabs,
            below_height: if self.below_height >= RIGHT_BOTTOM_MIN_HEIGHT_PX {
                self.below_height
            } else {
                DEFAULT_RIGHT_BOTTOM_HEIGHT_PX
            },
            folded: self.folded,
        }
    }

    fn load(root_dir: &Path) -> Self {
        let path = root_dir.join(DOCK_LAYOUT_FILENAME);
        std::fs::read(&path)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Self>(&bytes).ok())
            .map(Self::sanitized)
            .unwrap_or_default()
    }

    fn save(&self, root_dir: &Path) {
        if let Ok(bytes) = serde_json::to_vec_pretty(self) {
            let _ = std::fs::write(root_dir.join(DOCK_LAYOUT_FILENAME), bytes);
        }
    }
}

/// Extracted artifact item from the active session's transcript for the `ARTIFACTS` dock tab.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionArtifactItem {
    pub raw_path: PathBuf,
    pub resolved_path: PathBuf,
    pub display_name: String,
    pub display_rel: String,
    pub kind: ArtifactKind,
    pub turn_number: usize,
    pub timestamp_label: Option<String>,
}

enum LocalFilePreview {
    Code {
        title: String,
        machine_id: String,
        root: String,
        rel_path: String,
        text: String,
        lines: Vec<String>,
        truncated: bool,
        binary: bool,
    },
    Image {
        title: String,
        bytes: Arc<[u8]>,
        image: Arc<RenderImage>,
    },
}

const FILE_CONTEXT_MENU_WIDTH_PX: f32 = 232.0;
const FILE_CONTEXT_MENU_MARGIN_PX: f32 = 8.0;
const FILE_DIALOG_WIDTH_PX: f32 = 388.0;

/// Width of a panel that holds a list or an editor.
const PANEL_WIDTH_PX: f32 = 780.0;
const SESSION_IMAGE_CACHE_CAPACITY: usize = 128;

#[derive(Debug, Clone, PartialEq)]
struct FileContextMenuState {
    target_path: Option<String>,
    target_is_dir: bool,
    selected_paths: Vec<String>,
    position: Point<Pixels>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FileNamePromptKind {
    NewFile,
    NewFolder,
    Rename,
}

type SessionImageKey = (String, String);
type SessionImageMap = HashMap<SessionImageKey, Arc<RenderImage>>;
type SessionImageCache = Rc<RefCell<SessionImageMap>>;
type FileContextMenuAction =
    Box<dyn Fn(&mut BeepWorkspace, &mut Window, &mut Context<BeepWorkspace>)>;

#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, PartialEq, Eq)]
#[serde(default)]
pub struct DesktopPreferences {
    pub dark: bool,
    pub window_restoration: bool,
    /// Coding agents' questions and turns show as system notifications.
    pub notifications: bool,
    /// Review requests and assignments make notes.
    forge_notifications: bool,
    /// Machines running an older beep-node update themselves when seen online. `None` in a
    /// file from before it was kept here.
    node_auto_update: Option<bool>,
    /// Developer mode: updates to every release, patches included.
    developer: Option<bool>,
    push_to_talk: bool,
    pub skin: Skin,
    hide_sidebar_in_chats: bool,
    panel: PanelDock,
    #[serde(default)]
    save_folder: Option<PathBuf>,
    #[serde(default)]
    use_computer: Option<bool>,
}

impl Default for DesktopPreferences {
    fn default() -> Self {
        Self {
            dark: true,
            window_restoration: true,
            notifications: true,
            forge_notifications: true,
            node_auto_update: None,
            developer: None,
            push_to_talk: false,
            skin: Skin::default(),
            hide_sidebar_in_chats: true,
            panel: PanelDock::default(),
            save_folder: None,
            use_computer: None,
        }
    }
}

impl DesktopPreferences {
    pub fn load(root: &Path) -> Self {
        let read = |name: &str| std::fs::read(root.join(name)).ok();
        let mut prefs: Self = read("desktop-preferences.json")
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default();

        // What the user chose in the desktop app before this one, so an update they turned off
        // stays off.
        let before = read("state.json")
            .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok());
        let chosen = |key: &str| before.as_ref()?.get(key)?.as_bool();
        prefs.node_auto_update = prefs
            .node_auto_update
            .or_else(|| chosen("node_auto_update"));
        prefs.developer = prefs.developer.or_else(|| chosen("developer"));
        prefs.use_computer = prefs.use_computer.or_else(|| chosen("use_mac"));
        if prefs.save_folder.is_none() {
            prefs.save_folder = before
                .as_ref()
                .and_then(|v| v.get("save_folder"))
                .and_then(|v| v.as_str())
                .filter(|s| !s.trim().is_empty())
                .map(PathBuf::from);
        }

        prefs
    }

    /// Saves what changed from `before` to this over what the file says now, which another
    /// window can have changed since. The preferences as saved.
    fn save_over(&self, before: &Self, root: &Path) -> anyhow::Result<Self> {
        let mut saved = serde_json::to_value(Self::load(root))?;
        let (before, now) = (serde_json::to_value(before)?, serde_json::to_value(self)?);
        for (name, value) in now.as_object().into_iter().flatten() {
            if before.get(name) != Some(value) {
                saved[name] = value.clone();
            }
        }

        let saved: Self = serde_json::from_value(saved)?;
        saved.save(root)?;
        Ok(saved)
    }

    fn save(&self, root: &Path) -> anyhow::Result<()> {
        std::fs::create_dir_all(root)?;
        let temp = root.join(format!(".desktop-preferences-{}.tmp", std::process::id()));
        std::fs::write(&temp, serde_json::to_vec(self)?)?;
        std::fs::rename(temp, root.join("desktop-preferences.json"))?;
        Ok(())
    }
}

#[derive(Default)]
struct FileTab {
    file_preview: Option<LocalFilePreview>,
    file_edit_active: bool,
    file_edit_dirty: bool,
    file_edit_saving: bool,
    file_edit_status: Option<String>,
    file_edit_textarea: Option<Entity<TextareaState>>,
    file_edit_sub: Option<Subscription>,
    file_edit_save_seq: u64,
    origin: RightDockMode,
}
/// The file tabs of a session, kept for the next launch.
const SESSION_TABS_FILENAME: &str = "session-tabs.json";
/// The sessions whose tabs are kept.
const KEPT_SESSION_TABS: usize = 200;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct SavedTab {
    path: PathBuf,
    slot: DockSlot,
    position: usize,
    selected: bool,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct SavedSessionTabs(Vec<((String, String), Vec<SavedTab>)>);

impl SavedSessionTabs {
    fn load(root: &Path) -> Self {
        std::fs::read(root.join(SESSION_TABS_FILENAME))
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default()
    }

    /// Keeps `tabs` as the newest entry; whether anything changed.
    fn keep(&mut self, key: (String, String), tabs: Vec<SavedTab>) -> bool {
        let before = self.of(&key).unwrap_or_default();
        if before == tabs {
            return false;
        }

        self.0.retain(|(kept, _)| *kept != key);
        if !tabs.is_empty() {
            self.0.push((key, tabs));
        }
        let extra = self.0.len().saturating_sub(KEPT_SESSION_TABS);
        self.0.drain(..extra);
        true
    }

    fn of(&self, key: &(String, String)) -> Option<Vec<SavedTab>> {
        self.0
            .iter()
            .find(|(kept, _)| kept == key)
            .map(|(_, tabs)| tabs.clone())
    }

    fn save(&self, root: &Path) {
        if let Ok(bytes) = serde_json::to_vec(self) {
            let _ = std::fs::write(root.join(SESSION_TABS_FILENAME), bytes);
        }
    }
}

struct ParkedTab {
    id: u64,
    slot: DockSlot,
    position: usize,
    selected: bool,
}

struct ViewerTab {
    title: String,
    view: gpui_kit::AnyView,
    html: Option<Entity<LazyHtmlPreview>>,
    sheet: Option<Entity<SheetView>>,
    _subscription: Subscription,
}

struct DockConversation {
    row: SessionRow,
    input: Entity<InputState>,
    shown: SideChat,
    /// The live follow, while the tab shows a session other than the one on screen.
    follow: Option<gpui_kit::Task<()>>,
    _subscription: gpui_kit::Subscription,
}

fn panel_entry(
    panel: impl IntoElement + gpui_kit::Styled + 'static,
    id: &'static str,
    cx: &gpui_kit::App,
) -> AnyElement {
    use gpui_kit::{Animation, AnimationExt as _};
    if crate::status::still_animations_enabled() || cx.reduce_motion() {
        return panel.into_any_element();
    }
    panel
        .with_animation(
            id,
            Animation::new(std::time::Duration::from_millis(140))
                .with_easing(gpui_kit::base::animation::cubic_bezier(0.23, 1., 0.32, 1.)),
            |panel, t| panel.opacity(t),
        )
        .into_any_element()
}

const SIDEBAR_SLIDE: std::time::Duration = std::time::Duration::from_millis(200);

/// The left column on its way in or out.
#[derive(Clone, Copy)]
struct SidebarSlide {
    showing: bool,
    started: std::time::Instant,
}

enum WorkspaceDialog {
    Continue {
        row: Box<SessionRow>,
        agent: Option<String>,
        model: Option<String>,
    },
    Question {
        machine: String,
        session: String,
        question: PendingQuestion,
        input: Entity<InputState>,
    },
    Panel {
        title: SharedString,
        view: gpui_kit::AnyView,
        width: f32,
    },
    /// The drawing page, over the message field `target` had when it opened.
    Draw {
        view: Entity<DrawView>,
        target: ComposerTarget,
    },
    History(Entity<crate::git_history::HistoryView>),
    Move {
        row: Box<SessionRow>,
        busy: bool,
        status: SessionMoveStatus,
    },
    AddProject {
        browser: Option<Entity<crate::folder_picker::FolderPicker>>,
        source: ProjectSource,
        machine: String,
        name: Entity<InputState>,
        path: Entity<InputState>,
        saving: bool,
        error: Option<String>,
    },
    Instructions {
        input: Entity<TextareaState>,
        history: Vec<(u32, String)>,
        saving: bool,
        error: Option<String>,
    },
    Project {
        action: GroupAction,
        id: Option<String>,
        input: Entity<InputState>,
        selected: HashSet<String>,
    },
    NamePrompt {
        kind: FileNamePromptKind,
        dir_rel: String,
        from_rel: Option<String>,
        input: Entity<InputState>,
        error: Option<String>,
    },
    ConfirmDelete {
        paths: Vec<String>,
    },
}

use crate::platform::window_state::WindowTarget;

pub enum WorkspaceWindowEvent {
    Open(WindowTarget),
    Bounds(SavedWindowBounds),
    Restore(bool),
    /// This window saved the preferences.
    Preferences,
}
impl gpui_kit::EventEmitter<WorkspaceWindowEvent> for BeepWorkspace {}

/// Root 3-pane Beep workspace view.
pub struct BeepWorkspace {
    detached: bool,
    project_scope: Option<String>,
    pending_window: Option<WindowTarget>,
    controller: ControllerHandle,
    screen: MainScreen,
    home_view: Entity<HomeView>,
    pub top_bar_popover: Option<TopBarPopover>,
    pub usage_popover_state: UsagePopoverState,
    /// The preferences as this window last read or saved them.
    saved_preferences: DesktopPreferences,
    /// Messages their machines did not take, until their conversation shows again.
    returned: Vec<Returned>,
    /// The notes that were unread when the bell's pane opened.
    fresh_notes: HashSet<String>,
    projects_view_selection: Option<String>,
    project_tab: ProjectTab,
    project_show_subagents: bool,
    project_rail_filter_input: Entity<InputState>,
    selected_machine_id: Option<String>,
    selected_terminal_id: Option<String>,
    timeline_state: TimelineViewState,
    collapsed_groups: HashSet<String>,
    project_index: ProjectsView,
    seen_project_groups: HashSet<String>,
    sidebar_collapsed: bool,
    sidebar_was_hidden: Option<bool>,
    sidebar_slide: Option<SidebarSlide>,
    /// The page and project of the left column last drawn, for the slide that takes it out.
    sidebar_shown: Option<(MainScreen, Option<String>)>,
    /// What the start screen asks, until it opens again.
    start_question: SharedString,
    /// The left column was brought back beside a conversation that has the whole window.
    chat_sidebar: bool,
    show_global_sidebar_in_session: bool,
    sidebar_width_px: f32,
    right_dock_width_px: f32,
    artifact_height: f32,
    artifact_collapsed: bool,
    right_bottom_height_px: f32,
    active_resize: Option<ActivePaneResize>,
    top_dock_tabs: Vec<DockTabKind>,
    bottom_dock_tabs: Vec<DockTabKind>,
    below_tabs: Vec<DockTabKind>,
    below_mode: Option<RightDockMode>,
    below_height: f32,
    drag_source: Rc<Cell<Option<DockSlot>>>,
    below_scroll: DockTabScroll,
    top_tab_scroll: DockTabScroll,
    bottom_tab_scroll: DockTabScroll,
    right_bottom_dock: Option<RightDockMode>,
    machine_id: Option<String>,
    session_id: Option<String>,
    project_id: Option<String>,
    right_dock: RightDockMode,
    dock_prefix: Option<std::time::Instant>,
    collapsed_below: Option<RightDockMode>,
    extra_terminals: HashMap<u64, Entity<TerminalPane>>,
    collapsed_tab: Option<DockTabKind>,
    right_dock_dismissed: bool,
    right_dock_zoomed: bool,
    selected_artifact: Option<PathBuf>,
    preview_origin: RightDockMode,
    file_tree: Entity<FileTreePane>,
    diff_pane: Entity<DiffPane>,
    device_pane: Entity<DeviceMirrorPane>,
    device_stream: Option<DeviceStream>,
    conversations: HashMap<u64, DockConversation>,
    parked_tabs: HashMap<(String, String), Vec<ParkedTab>>,
    saved_tabs: SavedSessionTabs,
    /// The file each document tab shows.
    document_paths: HashMap<u64, PathBuf>,
    /// The file being opened, for the tab it is about to get.
    opening: Option<PathBuf>,
    /// Tabs of the last launch still to open in this session.
    reopening: Vec<SavedTab>,
    reopen_due: bool,
    next_document: u64,
    files: HashMap<u64, FileTab>,
    viewers: HashMap<u64, ViewerTab>,
    pick_conversation: bool,
    hidden_children: HashSet<(String, String)>,
    attached_terminal: Option<Entity<TerminalPane>>,
    terminal: Entity<TerminalPane>,
    preview: Entity<LazyHtmlPreview>,
    diff_scope: DiffScope,
    custom_diff: Option<Arc<WorktreeDiff>>,
    custom_diff_rev: u64,

    file_context_menu: Option<FileContextMenuState>,
    first_run: Option<Entity<crate::first_run::FirstRun>>,
    workspace_dialog: Option<WorkspaceDialog>,
    /// Settings, Credentials, while it shows.
    credential_settings: Option<Entity<CredentialSettings>>,
    settings_routines: Option<Entity<ProjectRoutinesView>>,
    settings_usage: Option<Entity<crate::usage_view::UsagePageView>>,
    /// Keeps the drawing while its page is closed.
    draw_view: Option<Entity<DrawView>>,
    workspace_dialog_sub: Option<Subscription>,
    session_image_cache: SessionImageCache,
    pending_image_tab: Option<u64>,
    pending_preview_image: Option<(String, String, String)>,
    worktree_menu_open: bool,
    remote_file_seq: u64,
    synced_home_snapshot_rev: u64,
    home_view_dirty: bool,
    cached_artifacts_rev: u64,
    cached_artifacts_project_id: Option<String>,
    cached_artifacts: Vec<SessionArtifactItem>,
    cached_attention_rev: Option<u64>,
    cached_attention_count: usize,
    cached_subagents_revs: (u64, u64),
    cached_subagents_count: usize,
    palette_modal: Entity<CommandPalette>,
    shortcuts_sheet: Entity<ShortcutsSheet>,
    nav_history: Vec<NavEntry>,
    nav_history_idx: usize,
    applying_nav_history: bool,
    unconsumed_input_backspace: Cell<bool>,
    composer: Entity<Composer>,
    chat_scroll: ScrollHandle,
    chat_pin_next_transcript: bool,
    focus_handle: FocusHandle,
    pairing_target: beep_controller::PairingTarget,
    pairing_seq: u64,
    pairing_ticket: Option<String>,
    pairing_qr: Option<Arc<RenderImage>>,
    holding_dictation: bool,
    settings: SettingsState,
    settings_section: SettingsSection,
    /// The screen Settings was opened from.
    settings_over: MainScreen,
    autostart: Option<Autostart>,
    ui_zoom: f32,
    chat_find_open: bool,
    chat_find_input: Entity<InputState>,
    chat_find_match_idx: usize,
    todos_expanded: bool,
    tool_fold_gen: u64,
    tool_fold_state: Option<(u64, ToolFoldOverride)>,
    show_all_entries: bool,
    dark: bool,
    new_session_mode: bool,
    last_error: Option<String>,
    _subscriptions: Vec<Subscription>,
}

impl Focusable for BeepWorkspace {
    fn focus_handle(&self, _cx: &gpui_kit::App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl BeepWorkspace {
    /// Creates the root workspace, wiring push notifications from `events_rx` so the UI
    /// redraws strictly on controller updates with zero polling.
    pub fn new(
        controller: ControllerHandle,
        mut events_rx: UnboundedReceiver<AppEvent>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let initial_snapshot_rev = controller.snapshot_revision();
        let initial_banner = controller.banner();
        let initial_machines = controller.machines_arc();
        let initial_projects = controller.projects_arc();
        let initial_sessions = controller.sessions_arc();
        let initial_usage = controller.usage_arc();
        let initial_forge_notices = controller.forge_notices_arc();

        let initial_open = controller.open_session_arc();
        let initial_screen = MainScreen::Home;
        let initial_machine = initial_open.as_ref().map(|d| d.row.machine_id.clone());
        let initial_session = initial_open.as_ref().map(|d| d.row.id.clone());
        let initial_project = initial_open
            .as_ref()
            .and_then(|d| d.row.project_id.clone())
            .or_else(|| initial_projects.first().map(|p| p.id.clone()));

        let initial_cwd = initial_open
            .as_deref()
            .and_then(active_session_root)
            .filter(|p| p.exists())
            .or_else(|| project_cwd(&controller, initial_project.as_deref()));

        let initial_target = match (&initial_machine, &initial_session) {
            (Some(machine_id), Some(session_id)) => ComposerTarget::Existing {
                machine_id: machine_id.clone(),
                session_id: session_id.clone(),
            },
            _ => ComposerTarget::NewDraft {
                project_id: initial_project.clone(),
                cwd: project_cwd(&controller, initial_project.as_deref()),
            },
        };

        let dark = BeepPalette::current(cx).dark;
        let autostart = match Autostart::new() {
            Ok(auto) => Some(auto),
            Err(err) => {
                tracing::debug!("autostart unavailable: {err:#}");
                None
            }
        };
        let mut settings = SettingsState::new(dark, controller.paths().root().to_path_buf());
        let prefs = DesktopPreferences::load(controller.paths().root());
        settings.agent_notifications = prefs.notifications;
        settings.forge_notifications = prefs.forge_notifications;
        controller.set_forge_notes(prefs.forge_notifications);
        settings.window_restoration = prefs.window_restoration;
        settings.node_auto_update = prefs.node_auto_update.unwrap_or(true);
        settings.developer = prefs.developer.unwrap_or(false);
        controller.set_node_updates(settings.node_auto_update, settings.developer);
        settings.push_to_talk = prefs.push_to_talk;
        settings.skin = prefs.skin;
        settings.hide_sidebar_in_chats = prefs.hide_sidebar_in_chats;
        settings.panel = prefs.panel;
        settings.save_folder_picked = prefs.save_folder.is_some();
        settings.save_folder = prefs.save_folder.clone().or_else(dirs::download_dir);
        settings.use_computer = prefs.use_computer.unwrap_or(true);
        if let Some(ref auto) = autostart
            && let Ok(enabled) = auto.is_enabled()
        {
            settings.launch_at_login = enabled;
        }
        settings.machines_count = initial_machines.len();
        settings.local_node_status = format_local_node_status(&initial_banner);
        apply_mesh_settings(&mut settings, &controller);
        apply_voice_to_settings(&mut settings, &controller.voice_state());

        let mut collapsed_groups = HashSet::new();
        let project_index = ProjectsView::from_controller(&controller, Self::group_callback(cx));
        let mut seen_project_groups = HashSet::new();
        populate_default_collapsed_groups(
            &initial_projects,
            &mut collapsed_groups,
            &mut seen_project_groups,
        );

        let initial_devices: Vec<DevicePaneItem> = controller
            .devices()
            .into_iter()
            .map(DevicePaneItem::from)
            .collect();

        let initial_home_data = HomeViewData {
            banner: initial_banner,
            machines: initial_machines,
            projects: initial_projects,
            sessions: Arc::clone(&initial_sessions),
            usage: initial_usage,
            forge_notices: Arc::clone(&initial_forge_notices),
            pairing_qr: None,
            pairing_ticket: None,
        };
        let home_view = cx.new(|cx| {
            let mut view = HomeView::new(window, cx);
            view.set_unread_notes(note_ids(&controller.notes(), Note::unread).len(), cx);
            view.sync_data(initial_home_data, cx);
            view
        });
        let file_tree = cx.new(|cx| FileTreePane::new(window, cx));
        let diff_pane = cx.new(|cx| DiffPane::new(window, cx));
        let device_pane = cx.new(|cx| {
            let mut pane = DeviceMirrorPane::new();
            pane.set_devices(initial_devices, cx);
            pane
        });
        let terminal = cx.new(|cx| TerminalPane::new_idle(initial_cwd, cx));
        let preview = cx.new(|_| LazyHtmlPreview::new());
        let palette_modal = cx.new(|cx| CommandPalette::new(window, cx));
        let shortcuts_sheet = cx.new(|cx| ShortcutsSheet::new(window, cx));
        let composer = cx.new(|cx| Composer::new(controller.clone(), initial_target, window, cx));
        let project_rail_filter_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("Filter sessions"));
        let chat_find_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("Find in conversation..."));
        let focus_handle = cx.focus_handle();
        focus_handle.focus(window, cx);

        let mut subscriptions = Vec::new();

        subscriptions.push(cx.subscribe(
            &chat_find_input,
            |this, _state, event: &InputEvent, cx| match event {
                InputEvent::Change => {
                    this.chat_find_match_idx = 0;
                    this.scroll_to_current_chat_find_match(cx);
                    cx.notify();
                }
                InputEvent::PressEnter { shift, .. } => {
                    this.step_chat_find(!*shift, cx);
                }
                InputEvent::Focus | InputEvent::Blur => {}
            },
        ));

        subscriptions.push(cx.subscribe(
            &project_rail_filter_input,
            |_this, _state, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    cx.notify();
                }
            },
        ));

        subscriptions.push(cx.subscribe_in(
            &home_view,
            window,
            |this, _hv, event: &HomeViewEvent, window, cx| {
                this.handle_home_view_event(event, window, cx);
            },
        ));

        subscriptions.push(cx.subscribe_in(
            &composer,
            window,
            |this, _composer, event: &ComposerEvent, window, cx| match event {
                ComposerEvent::Submitted => {
                    this.sync_current_nav_substate(cx);
                    if this.screen != MainScreen::Timeline {
                        this.set_screen(MainScreen::Session);
                    }
                    this.new_session_mode = false;
                    this.ensure_default_files_dock(cx);
                    this.sync_selection_from_controller(cx);
                    this.record_current_nav(cx);
                    this.chat_pin_next_transcript = true;
                    this.pin_chat_scroll_to_bottom();
                    let handle = this.chat_scroll.clone();
                    window.on_next_frame(move |window, _| {
                        handle.set_offset(point(px(0.0), px(-1_000_000_000.0)));
                        handle.scroll_to_bottom();
                        window.refresh();
                    });
                    cx.notify();
                }
                ComposerEvent::AttachFiles => {
                    this.open_files_dock(cx);
                }
                ComposerEvent::Draw => this.open_drawing(window, cx),
                ComposerEvent::Harnesses(project) => {
                    this.run_project_action(project, ProjectAction::Harnesses, window, cx);
                }
            },
        ));

        subscriptions.push(cx.subscribe_in(
            &palette_modal,
            window,
            |this, _palette, event: &PaletteEvent, window, cx| match event {
                PaletteEvent::Execute(command) => {
                    this.execute_palette_command(command.clone(), window, cx);
                }
                PaletteEvent::Dismissed => {
                    this.focus_handle.focus(window, cx);
                    cx.notify();
                }
            },
        ));

        subscriptions.push(cx.subscribe_in(
            &shortcuts_sheet,
            window,
            |this, _sheet, event: &ShortcutsSheetEvent, window, cx| match event {
                ShortcutsSheetEvent::Dismissed => {
                    this.focus_handle.focus(window, cx);
                    cx.notify();
                }
            },
        ));

        subscriptions.push(cx.subscribe_in(
            &file_tree,
            window,
            |this, _tree, event: &FileTreeEvent, window, cx| {
                this.handle_file_tree_event(event, window, cx);
            },
        ));

        subscriptions.push(cx.subscribe(
            &device_pane,
            |this, _pane, event: &DevicePaneEvent, cx| {
                match event {
                    DevicePaneEvent::SelectionChanged => cx.notify(),
                    DevicePaneEvent::Refresh => {
                        this.device_stream = None;
                        cx.notify();
                        this.controller.refresh_devices();
                    }
                    DevicePaneEvent::Shutdown(id) => {
                        this.dispatch_device_action(id, DeviceAction::Shutdown, cx)
                    }
                    DevicePaneEvent::Swipe {
                        device_id,
                        start,
                        end,
                    } => this.dispatch_device_action(
                        device_id,
                        DeviceAction::Swipe {
                            x1: start.0,
                            y1: start.1,
                            x2: end.0,
                            y2: end.1,
                        },
                        cx,
                    ),
                    DevicePaneEvent::Boot(device_id) => {
                        this.dispatch_device_action(device_id, DeviceAction::Boot, cx);
                    }
                    DevicePaneEvent::Screenshot(device_id) => {
                        this.dispatch_device_action(device_id, DeviceAction::Screenshot, cx);
                    }
                    DevicePaneEvent::Tap { device_id, nx, ny } => {
                        this.dispatch_device_action(
                            device_id,
                            DeviceAction::Tap { x: *nx, y: *ny },
                            cx,
                        );
                    }
                    DevicePaneEvent::Paste {
                        machine_id,
                        device_id,
                    } => {
                        if let Some(text) = cx
                            .read_from_clipboard()
                            .and_then(|item| item.text())
                            .filter(|s| !s.is_empty())
                        {
                            this.controller.run_device_action(
                                machine_id.clone(),
                                device_id.clone(),
                                DeviceAction::Text(text),
                            );
                        } else {
                            this.last_error = Some("The clipboard has no text.".into());
                            cx.notify();
                        }
                    }
                    DevicePaneEvent::PressHome(device_id) => {
                        this.dispatch_device_action(device_id, DeviceAction::PressHome, cx);
                    }
                    DevicePaneEvent::PressBack(device_id) => {
                        this.dispatch_device_action(device_id, DeviceAction::PressBack, cx);
                    }
                    DevicePaneEvent::Close => {
                        this.close_dock_mode(RightDockMode::Devices, cx);
                    }
                }
            },
        ));

        subscriptions.push(
            cx.subscribe(
                &diff_pane,
                |this, _pane, event: &DiffPaneEvent, cx| match event {
                    DiffPaneEvent::SendReview {
                        machine,
                        session,
                        text,
                    } => {
                        if !this.new_session_mode
                            && this.controller.open_session_arc().is_some_and(|detail| {
                                detail.row.machine_id == *machine && detail.row.id == *session
                            })
                        {
                            this.controller.send_prompt(SendPromptRequest {
                                machine_id: machine.clone(),
                                session_id: session.clone(),
                                text: text.clone(),
                                images: Vec::new(),
                            });
                            this.diff_pane.update(cx, |pane, cx| {
                                pane.clear_review(machine.clone(), session.clone(), cx)
                            });
                            this.chat_pin_next_transcript = true;
                            cx.notify();
                        }
                    }
                    DiffPaneEvent::SetScope(scope) => {
                        this.set_diff_scope(*scope, cx);
                    }
                    DiffPaneEvent::Refresh => {
                        this.refresh_active_diff(cx);
                    }
                    DiffPaneEvent::LoadFile(path) => {
                        this.controller.load_diff_file(path.clone());
                    }
                },
            ),
        );

        subscriptions.push(cx.subscribe(
            &terminal,
            |this, _term, event: &TerminalPaneEvent, cx| match event {
                TerminalPaneEvent::Closed | TerminalPaneEvent::Exited(_) => {
                    this.close_tab(DockTabKind::Terminal, cx);
                }
                TerminalPaneEvent::Restarted => {
                    cx.notify();
                }
            },
        ));

        subscriptions.push(cx.observe(&preview, |this, preview, cx| {
            if !preview.read(cx).is_open() {
                this.close_preview_slot_if_matching(RightDockMode::HtmlPreview, cx);
            }
        }));

        subscriptions.push(cx.observe_window_visibility(window, |this, _, window, cx| {
            this.sync_device_stream(window, cx);
        }));
        subscriptions.push(cx.observe_window_activation(window, |this, window, _| {
            this.sync_on_screen(window);
            if !window.is_window_active() {
                this.dock_prefix = None;
            }
            if !window.is_window_active() && std::mem::take(&mut this.holding_dictation) {
                this.controller.cancel_voice_dictation();
            }
        }));
        subscriptions.push(cx.observe_window_bounds(window, |_, window, cx| {
            cx.emit(WorkspaceWindowEvent::Bounds(SavedWindowBounds::from_gpui(
                window.window_bounds(),
            )));
        }));

        // Event-driven wakeup loop: suspends completely when no controller events arrive.
        cx.spawn(async move |weak, cx| {
            let mut batch = Vec::new();
            while let Some(first) = events_rx.recv().await {
                batch.clear();
                batch.push(first);
                while let Ok(next) = events_rx.try_recv() {
                    batch.push(next);
                }
                let alive = weak
                    .update(cx, |this, cx| {
                        this.handle_controller_events(&batch, cx);
                    })
                    .is_ok();
                if !alive {
                    break;
                }
            }
        })
        .detach();

        let saved_layout = SavedDockLayout::load(controller.paths().root());
        let initial_top_dock = if saved_layout.folded {
            RightDockMode::Closed
        } else if saved_layout.top_tabs.contains(&DockTabKind::Files) {
            RightDockMode::Files
        } else {
            saved_layout
                .top_tabs
                .first()
                .map_or(RightDockMode::Closed, |tab| tab.to_dock_mode())
        };
        let initial_bottom_dock = saved_layout
            .bottom_tabs
            .first()
            .map(|tab| tab.to_dock_mode());

        let saved_tabs = SavedSessionTabs::load(controller.paths().root());
        let reopening = initial_machine
            .clone()
            .zip(initial_session.clone())
            .and_then(|key| saved_tabs.of(&key))
            .unwrap_or_default();
        // The page's "Open in" shows once the editors are found.
        let finding = cx.background_spawn(async { editors::find() });
        cx.spawn(async move |weak, cx| {
            finding.await;
            let _ = weak.update(cx, |_, cx| cx.notify());
        })
        .detach();

        let mut workspace = Self {
            detached: false,
            project_scope: None,
            pending_window: None,
            controller,
            screen: initial_screen,
            home_view,
            top_bar_popover: None,
            usage_popover_state: UsagePopoverState::default(),
            saved_preferences: DesktopPreferences {
                dark,
                node_auto_update: Some(prefs.node_auto_update.unwrap_or(true)),
                developer: Some(prefs.developer.unwrap_or(false)),
                ..prefs
            },
            returned: Vec::new(),
            fresh_notes: HashSet::new(),
            projects_view_selection: None,
            project_tab: ProjectTab::Overview,
            project_show_subagents: false,
            project_rail_filter_input,
            selected_machine_id: None,
            selected_terminal_id: None,
            timeline_state: TimelineViewState::new(cx),
            collapsed_groups,
            project_index,
            seen_project_groups,
            sidebar_collapsed: false,
            sidebar_was_hidden: None,
            sidebar_slide: None,
            sidebar_shown: None,
            start_question: next_intro(),
            chat_sidebar: false,
            show_global_sidebar_in_session: false,
            sidebar_width_px: saved_layout.sidebar_width_px,
            right_dock_width_px: saved_layout.right_dock_width_px,
            artifact_height: default_pane_size(ResizeAxis::ArtifactList),
            artifact_collapsed: false,
            right_bottom_height_px: saved_layout.right_bottom_height_px,
            active_resize: None,
            top_dock_tabs: saved_layout.top_tabs,
            bottom_dock_tabs: saved_layout.bottom_tabs,
            below_mode: saved_layout
                .below_tabs
                .first()
                .map(|tab| tab.to_dock_mode()),
            below_tabs: saved_layout.below_tabs,
            below_height: saved_layout.below_height,
            drag_source: Default::default(),
            below_scroll: DockTabScroll::default(),
            top_tab_scroll: DockTabScroll::default(),
            bottom_tab_scroll: DockTabScroll::default(),
            right_bottom_dock: initial_bottom_dock,
            machine_id: initial_machine,
            session_id: initial_session,
            project_id: initial_project,
            right_dock: initial_top_dock,
            dock_prefix: None,
            collapsed_below: None,
            extra_terminals: HashMap::new(),
            collapsed_tab: None,
            right_dock_dismissed: saved_layout.folded,
            right_dock_zoomed: false,
            selected_artifact: None,
            preview_origin: RightDockMode::Files,
            file_tree,
            diff_pane,
            device_pane,
            device_stream: None,
            conversations: HashMap::new(),
            parked_tabs: HashMap::new(),
            saved_tabs,
            document_paths: HashMap::new(),
            opening: None,
            reopen_due: !reopening.is_empty(),
            reopening,
            next_document: 0,
            files: HashMap::new(),
            viewers: HashMap::new(),
            pick_conversation: false,
            hidden_children: HashSet::new(),
            attached_terminal: None,
            terminal,
            preview,
            diff_scope: DiffScope::Branch,
            custom_diff: None,
            custom_diff_rev: 0,

            file_context_menu: None,
            first_run: None,
            workspace_dialog: None,
            credential_settings: None,
            settings_routines: None,
            settings_usage: None,
            draw_view: None,
            workspace_dialog_sub: None,
            session_image_cache: Rc::new(RefCell::new(HashMap::new())),
            pending_image_tab: None,
            pending_preview_image: None,
            worktree_menu_open: false,
            remote_file_seq: 0,
            synced_home_snapshot_rev: initial_snapshot_rev,
            home_view_dirty: false,
            cached_artifacts_rev: 0,
            cached_artifacts_project_id: None,
            cached_artifacts: Vec::new(),
            cached_attention_rev: Some(initial_snapshot_rev),
            cached_attention_count: compute_attention_count(
                &initial_sessions,
                &initial_forge_notices,
            ),
            cached_subagents_revs: (0, 0),
            cached_subagents_count: 0,
            palette_modal,
            shortcuts_sheet,
            nav_history: vec![NavEntry::Home(HomeTab::Board)],
            nav_history_idx: 0,
            applying_nav_history: false,
            unconsumed_input_backspace: Cell::new(false),
            composer,
            chat_scroll: ScrollHandle::new(),
            chat_pin_next_transcript: false,
            focus_handle,
            pairing_target: beep_controller::PairingTarget::Phone,
            pairing_seq: 0,
            pairing_ticket: None,
            pairing_qr: None,
            holding_dictation: false,
            settings,
            settings_section: SettingsSection::General,
            settings_over: MainScreen::Home,
            autostart,
            ui_zoom: UI_ZOOM_DEFAULT,
            chat_find_open: false,
            chat_find_input,
            chat_find_match_idx: 0,
            todos_expanded: false,
            tool_fold_gen: 0,
            tool_fold_state: None,
            show_all_entries: false,
            dark,
            new_session_mode: initial_open.is_none(),
            last_error: None,
            _subscriptions: subscriptions,
        };
        if matches!(workspace.screen, MainScreen::Session | MainScreen::Timeline) {
            workspace.hydrate_dock_mode(initial_top_dock, cx);
            if let Some(mode) = workspace.below_mode {
                workspace.hydrate_dock_mode(mode, cx);
            }
            if let Some(bottom_mode) = initial_bottom_dock {
                workspace.hydrate_dock_mode(bottom_mode, cx);
            }
        }
        workspace.sync_diff_pane(cx);
        workspace
    }

    /// Active primary screen (`Home`, `Terminals`, `Timeline`, `Projects`, `Machines`, `Settings`, or `Session`).
    pub const fn active_screen(&self) -> MainScreen {
        self.screen
    }

    /// Active optional right dock mode.
    pub const fn right_dock_mode(&self) -> RightDockMode {
        self.right_dock
    }

    /// True when the Right Dock is open in any mode.
    pub const fn right_dock_open(&self) -> bool {
        !matches!(self.right_dock, RightDockMode::Closed)
    }

    /// True when the Right Dock is zoomed to fill the session content area (`Shift+Esc`).
    pub const fn is_right_dock_zoomed(&self) -> bool {
        self.right_dock_zoomed
    }

    /// Current UI zoom scale factor (`0.75..=1.50`, default `1.0`).
    pub const fn ui_zoom(&self) -> f32 {
        self.ui_zoom
    }

    /// Active tab in the top Right Dock slot (mapping previews back to their origin tab).
    pub const fn active_top_dock_tab(&self) -> Option<DockTabKind> {
        DockTabKind::from_dock_mode(self.right_dock, self.preview_origin)
    }

    /// Active tab in the optional bottom split Right Dock slot.
    pub fn active_bottom_dock_tab(&self) -> Option<DockTabKind> {
        if !self.right_dock_open() || self.bottom_dock_tabs.is_empty() {
            return None;
        }
        let mode = self
            .right_bottom_dock
            .filter(|m| *m != RightDockMode::Closed && *m != self.right_dock)
            .or_else(|| {
                self.bottom_dock_tabs
                    .iter()
                    .copied()
                    .map(DockTabKind::to_dock_mode)
                    .find(|m| *m != self.right_dock)
            })?;
        DockTabKind::from_dock_mode(mode, self.preview_origin)
    }

    pub fn window_project(&self) -> Option<String> {
        let id = self.project_id.as_ref()?;
        self.controller
            .projects_arc()
            .iter()
            .find(|p| &p.id == id)
            .map(|p| p.name.clone())
    }

    pub fn window_target(&self) -> WindowTarget {
        if let Some(target) = &self.pending_window {
            return target.clone();
        }
        if self.screen == MainScreen::Session
            && !self.new_session_mode
            && let (Some(machine), Some(session)) = (&self.machine_id, &self.session_id)
        {
            return WindowTarget::Session {
                machine: machine.clone(),
                session: session.clone(),
            };
        }
        let id = match self.screen {
            MainScreen::Projects => self.projects_view_selection.as_ref(),
            MainScreen::Session => self.project_id.as_ref(),
            _ => None,
        };
        id.and_then(|id| {
            self.controller
                .projects_arc()
                .iter()
                .find(|p| &p.id == id)
                .map(|p| WindowTarget::Project(p.name.clone()))
        })
        .unwrap_or_default()
    }

    pub fn set_detached(&mut self, detached: bool) {
        self.detached = detached;
    }
    pub fn restore_window(&mut self, target: WindowTarget, cx: &mut Context<Self>) {
        self.pending_window = Some(target);
        self.resolve_pending_window(cx);
    }

    fn resolve_pending_window(&mut self, cx: &mut Context<Self>) {
        let Some(target) = self.pending_window.take() else {
            return;
        };
        match &target {
            WindowTarget::Home => (),
            WindowTarget::Project(name) => {
                if let Some(project) = self
                    .controller
                    .projects_arc()
                    .iter()
                    .find(|p| &p.name == name)
                {
                    if self.detached {
                        self.project_scope = Some(project.id.clone());
                    }
                    self.open_project_view(project.id.clone(), cx);
                } else {
                    self.pending_window = Some(target);
                }
            }
            WindowTarget::Session { machine, session } => {
                // Closed and older chats may never appear in the startup catalog.
                // Fetch the transcript directly as soon as its host is available.
                if matches!(self.controller.banner(), MeshBanner::Ready { .. })
                    && (self
                        .controller
                        .machines_arc()
                        .iter()
                        .any(|m| &m.id == machine && m.online)
                        || self
                            .controller
                            .sessions_arc()
                            .iter()
                            .any(|row| &row.id == session && &row.machine_id == machine))
                {
                    self.select_session(machine.clone(), session.clone(), cx);
                } else {
                    self.pending_window = Some(target);
                }
            }
        }
    }
    pub fn set_restore_windows(&mut self, enabled: bool, cx: &mut Context<Self>) {
        self.settings.window_restoration = enabled;
        cx.notify();
    }

    fn select_or_detach(&mut self, id: String, window: &Window, cx: &mut Context<Self>) {
        let m = window.modifiers();
        if (m.platform || m.control)
            && let Some(project) = self.controller.projects_arc().iter().find(|p| p.id == id)
        {
            cx.emit(WorkspaceWindowEvent::Open(WindowTarget::Project(
                project.name.clone(),
            )));
        } else {
            self.open_project_view(id, cx);
        }
    }

    fn set_screen(&mut self, next: MainScreen) {
        self.pending_window = None;
        if self.screen != next {
            if next == MainScreen::Settings {
                self.settings_over = self.screen;
            }
            if std::mem::take(&mut self.holding_dictation) {
                self.controller.cancel_voice_dictation();
            }
            if next == MainScreen::Timeline {
                self.controller.refresh_turn_history();
            }
            self.right_dock_zoomed = false;
            self.chat_sidebar = false;
            if next != MainScreen::Session {
                self.show_global_sidebar_in_session = false;
            }
        }
        self.screen = next;
    }

    /// Switches to a top-level `MainScreen`.
    pub fn navigate(&mut self, screen: MainScreen, cx: &mut Context<Self>) {
        if matches!(screen, MainScreen::Home | MainScreen::Projects)
            && let Some(id) = self.project_scope.clone()
        {
            self.open_project_view(id, cx);
            return;
        }
        self.worktree_menu_open = false;
        self.sync_current_nav_substate(cx);
        if screen == MainScreen::Machines {
            self.selected_machine_id = None;
        }
        if screen == MainScreen::Projects {
            self.projects_view_selection = None;
            self.project_tab = ProjectTab::Overview;
        } else if screen == MainScreen::Terminals {
            self.prepare_terminals_screen(cx);
        } else if screen == MainScreen::Timeline
            && self.new_session_mode
            && let Some(open) = self.controller.open_session_arc()
        {
            self.new_session_mode = false;
            let machine_id = open.row.machine_id.clone();
            let session_id = open.row.id.clone();
            self.composer.update(cx, |composer, cx| {
                composer.set_target(
                    ComposerTarget::Existing {
                        machine_id,
                        session_id,
                    },
                    cx,
                );
            });
            self.sync_diff_pane(cx);
        }
        if matches!(screen, MainScreen::Session | MainScreen::Timeline) {
            self.ensure_default_files_dock(cx);
        }
        self.set_screen(screen);
        if screen == MainScreen::Home {
            self.sync_home_view(self.home_view_dirty, cx);
        }
        self.record_current_nav(cx);
        cx.notify();
    }

    /// Switches to `MainScreen::Terminals`, auto-opening and focusing the local terminal pane.
    pub fn open_terminals_view(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.sync_current_nav_substate(cx);
        self.prepare_terminals_screen(cx);
        self.set_screen(MainScreen::Terminals);
        self.record_current_nav(cx);
        self.active_terminal()
            .update(cx, |term, cx| term.focus(window, cx));
        cx.notify();
    }

    fn active_terminal(&self) -> &Entity<TerminalPane> {
        if self.screen == MainScreen::Terminals
            && let Some(pane) = &self.attached_terminal
        {
            return pane;
        }
        &self.terminal
    }

    fn attach_terminal(
        &mut self,
        row: beep_controller::TerminalSummary,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.selected_terminal_id = Some(row.id.clone());
        let pane = cx.new(|cx| TerminalPane::attached(&self.controller, row, cx));
        cx.subscribe(&pane, |this, _, event, cx| {
            if matches!(event, TerminalPaneEvent::Closed) {
                this.attached_terminal = None;
                this.selected_terminal_id = None;
                cx.notify();
            }
        })
        .detach();
        pane.update(cx, |term, cx| term.focus(window, cx));
        self.attached_terminal = Some(pane);
        cx.notify();
    }

    fn prepare_terminals_screen(&mut self, cx: &mut Context<Self>) {
        if self.right_dock == RightDockMode::Terminal {
            self.right_dock = self
                .top_dock_tabs
                .iter()
                .copied()
                .find(|tab| *tab != DockTabKind::Terminal)
                .map_or(RightDockMode::Closed, DockTabKind::to_dock_mode);
        }
        if self.right_bottom_dock == Some(RightDockMode::Terminal) {
            self.right_bottom_dock = self
                .bottom_dock_tabs
                .iter()
                .copied()
                .find(|tab| *tab != DockTabKind::Terminal)
                .map(DockTabKind::to_dock_mode);
        }
        if self.attached_terminal.is_some() {
            return;
        }
        if !self.terminal.read(cx).is_open() {
            let cwd = self.active_session_cwd();
            self.terminal.update(cx, |term, cx| term.open(cwd, cx));
        }
    }

    /// Opens the local interactive shell inside the Terminals screen and focuses it.
    pub fn open_local_terminal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.selected_terminal_id = None;
        self.attached_terminal = None;
        if self.right_dock == RightDockMode::Terminal {
            self.right_dock = self
                .top_dock_tabs
                .iter()
                .copied()
                .find(|tab| *tab != DockTabKind::Terminal)
                .map_or(RightDockMode::Closed, DockTabKind::to_dock_mode);
        }
        if self.right_bottom_dock == Some(RightDockMode::Terminal) {
            self.right_bottom_dock = self
                .bottom_dock_tabs
                .iter()
                .copied()
                .find(|tab| *tab != DockTabKind::Terminal)
                .map(DockTabKind::to_dock_mode);
        }
        let cwd = self.active_session_cwd();
        self.terminal.update(cx, |term, cx| {
            if !term.is_running() || !term.is_open() {
                term.open(cwd, cx);
            }
            term.focus(window, cx);
        });
        cx.notify();
    }

    fn group_callback(cx: &Context<Self>) -> GroupActionCallback {
        let weak = cx.weak_entity();
        Rc::new(move |name, action, window, cx| {
            let _ = weak.update(cx, |this, cx| {
                let group = this
                    .controller
                    .project_index()
                    .project_groups
                    .into_iter()
                    .find(|group| group.name == name);
                if group.is_none() && !matches!(action, GroupAction::Create | GroupAction::JoinTeam)
                {
                    this.last_error = Some("Group no longer exists".into());
                    cx.notify();
                    return;
                }
                let input = cx.new(|cx| {
                    InputState::new(window, cx)
                        .placeholder(if action == GroupAction::JoinTeam {
                            "Team invitation"
                        } else {
                            "Group name"
                        })
                        .default_value(name.clone())
                });
                if action != GroupAction::Remove {
                    input.update(cx, |state, cx| state.focus(window, cx));
                }
                let (id, selected) = group.map_or_else(
                    || (None, HashSet::new()),
                    |group| (Some(group.id), group.projects.into_iter().collect()),
                );
                this.workspace_dialog = Some(WorkspaceDialog::Project {
                    action,
                    id,
                    input,
                    selected,
                });
                cx.notify();
            });
        })
    }

    fn add_project(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let machines = self.controller.machines_arc();
        let machine = machines
            .iter()
            .filter(|m| m.online)
            .max_by_key(|m| m.is_local)
            .map(|m| m.id.clone())
            .unwrap_or_default();
        let name =
            cx.new(|cx| InputState::new(window, cx).placeholder("Repository or project name"));
        let path =
            cx.new(|cx| InputState::new(window, cx).placeholder("Folder on the selected machine"));
        name.update(cx, |state, cx| state.focus(window, cx));
        self.workspace_dialog = Some(WorkspaceDialog::AddProject {
            browser: None,
            source: ProjectSource::Clone,
            machine,
            name,
            path,
            saving: false,
            error: None,
        });
        cx.notify();
    }

    fn pick_local_checkouts(&mut self, cx: &mut Context<Self>) {
        let response = cx.prompt_for_paths(gpui_kit::PathPromptOptions {
            files: false,
            directories: true,
            multiple: true,
            prompt: Some("Add Git checkouts".into()),
        });
        cx.spawn(async move |weak, cx| {
            let Ok(result) = response.await else { return };
            let _ = weak.update(cx, |this, cx| {
                match result {
                    Ok(Some(paths)) => {
                        for path in paths {
                            this.controller.import_local_checkout(path);
                        }
                    }
                    Ok(None) => return,
                    Err(error) => this.last_error = Some(format!("{error:#}")),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Opens a single project's workspace view inside `MainScreen::Projects`.
    pub fn open_project_view(&mut self, project_id: String, cx: &mut Context<Self>) {
        self.sync_current_nav_substate(cx);
        if self
            .project_scope
            .as_ref()
            .is_some_and(|id| id != &project_id)
        {
            return;
        }
        if self.projects_view_selection.as_deref() != Some(project_id.as_str()) {
            self.project_tab = ProjectTab::Overview;
        }
        self.project_id = Some(project_id.clone());
        self.projects_view_selection = Some(project_id);
        self.set_screen(MainScreen::Projects);
        self.record_current_nav(cx);
        cx.notify();
    }

    /// Opens a specific sub-tab (`PullRequests`, `Issues`, `Sessions`, `Machines`, or `Overview`)
    /// for `project_id` inside `MainScreen::Projects`.
    pub fn open_project_tab_view(
        &mut self,
        project_id: String,
        tab: ProjectTab,
        cx: &mut Context<Self>,
    ) {
        if self
            .project_scope
            .as_ref()
            .is_some_and(|id| id != &project_id)
        {
            return;
        }
        self.sync_current_nav_substate(cx);
        self.project_id = Some(project_id.clone());
        self.projects_view_selection = Some(project_id);
        self.project_tab = tab;
        self.set_screen(MainScreen::Projects);
        self.record_current_nav(cx);
        cx.notify();
    }

    pub fn open_settings_section(&mut self, section: SettingsSection, cx: &mut Context<Self>) {
        self.sync_current_nav_substate(cx);
        self.settings_section = section;
        self.settings.active_section = section;
        self.set_screen(MainScreen::Settings);
        self.record_current_nav(cx);
        cx.notify();
    }

    /// Selects a machine in the sidebar or Home strip and switches to `MainScreen::Machines`.
    pub fn open_machine_view(&mut self, machine_id: String, cx: &mut Context<Self>) {
        self.sync_current_nav_substate(cx);
        self.selected_machine_id = Some(machine_id);
        self.set_screen(MainScreen::Machines);
        self.record_current_nav(cx);
        cx.notify();
    }

    /// Toggles the left navigation sidebar collapsed or expanded.
    pub fn toggle_sidebar(&mut self, cx: &mut Context<Self>) {
        if self.chat_has_window() {
            self.chat_sidebar = !self.chat_sidebar;
        } else {
            self.sidebar_collapsed = !self.sidebar_collapsed;
        }
        if self.sidebar_hidden() {
            self.show_global_sidebar_in_session = false;
        }
        cx.notify();
    }

    /// Starts the slide of the left column when it comes or goes, unless motion is reduced.
    fn slide_sidebar(&mut self, hidden: bool, cx: &mut Context<Self>) {
        let before = self.sidebar_was_hidden.replace(hidden);
        if before.is_none_or(|before| before == hidden) {
            return;
        }

        let still = crate::status::still_animations_enabled() || cx.reduce_motion();
        self.sidebar_slide = (!still).then(|| SidebarSlide {
            showing: !hidden,
            started: cx.background_executor().now(),
        });
    }

    /// Whether the slide under way brings the column in, and how far it got, from 0 to 1.
    fn sidebar_slide_at(&self, cx: &gpui_kit::App) -> Option<(bool, f32)> {
        let slide = self.sidebar_slide?;
        let elapsed = cx.background_executor().now() - slide.started;
        let ease = gpui_kit::base::animation::cubic_bezier(0.23, 1., 0.32, 1.);

        (elapsed < SIDEBAR_SLIDE).then(|| {
            let t = elapsed.as_secs_f32() / SIDEBAR_SLIDE.as_secs_f32();
            (slide.showing, ease(t))
        })
    }

    /// Whether the conversation on screen takes the whole window, with the left column shown
    /// only when asked for. A project's own window keeps its sessions beside it.
    fn chat_has_window(&self) -> bool {
        self.screen == MainScreen::Session
            && self.settings.hide_sidebar_in_chats
            && self.project_scope.is_none()
    }

    fn sidebar_hidden(&self) -> bool {
        if self.chat_has_window() {
            !self.chat_sidebar
        } else {
            self.sidebar_collapsed
        }
    }

    /// Leaves the conversation for the page it was opened from.
    fn leave_chat(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.nav_back(window, cx) {
            self.navigate(MainScreen::Home, cx);
        }
    }

    fn toggle_sidebar_for_shortcut(&mut self, cx: &mut Context<Self>) {
        if self.project_scope.is_some() || self.chat_has_window() {
            self.toggle_sidebar(cx);
            return;
        }
        if self.screen == MainScreen::Session && self.has_resolved_session_project() {
            if self.sidebar_collapsed {
                self.sidebar_collapsed = false;
                self.show_global_sidebar_in_session = false;
            } else {
                self.show_global_sidebar_in_session = !self.show_global_sidebar_in_session;
            }
            cx.notify();
            return;
        }
        self.toggle_sidebar(cx);
    }

    fn has_resolved_session_project(&self) -> bool {
        let projects = self.controller.projects_arc();
        let open_session = self.controller.open_session_arc();
        resolve_session_project(
            &projects,
            open_session.as_deref(),
            self.session_id.as_deref(),
            self.project_id.as_deref(),
            self.new_session_mode,
        )
        .is_some()
    }

    /// Toggles a collapsible `PROJECTS` folder group key in the sidebar.
    pub fn toggle_project_group(&mut self, group_key: String, cx: &mut Context<Self>) {
        let with_slash = format!("{group_key}/");
        let was_collapsed =
            self.collapsed_groups.remove(&group_key) | self.collapsed_groups.remove(&with_slash);
        if !was_collapsed {
            self.collapsed_groups.insert(group_key);
        }
        cx.notify();
    }

    fn handle_home_view_event(
        &mut self,
        event: &HomeViewEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            HomeViewEvent::TogglePopover(popover) => self.toggle_top_bar_popover(*popover, cx),
            HomeViewEvent::OpenSession {
                machine_id,
                session_id,
            } => {
                self.select_session(machine_id.clone(), session_id.clone(), cx);
                self.focus_chat_composer(window, cx);
            }
            HomeViewEvent::OpenMachine(machine_id) => {
                self.open_machine_view(machine_id.clone(), cx);
            }
            HomeViewEvent::OpenProject { project_id } => {
                self.open_project_view(project_id.clone(), cx);
            }
            HomeViewEvent::NewSession { project_id } => {
                self.enter_new_session_mode(project_id.clone(), cx);
                self.focus_chat_composer(window, cx);
            }
            HomeViewEvent::ReviewQuestion { machine, session } => {
                if let Some(question) = self.controller.pending_question(machine, session) {
                    let input = cx.new(|cx| InputState::new(window, cx).placeholder("Reply"));
                    if question.allow_free_text {
                        input.update(cx, |field, cx| field.focus(window, cx));
                    }
                    self.workspace_dialog = Some(WorkspaceDialog::Question {
                        machine: machine.clone(),
                        session: session.clone(),
                        question,
                        input,
                    });
                    cx.notify();
                } else {
                    self.select_session(machine.clone(), session.clone(), cx);
                }
            }
            HomeViewEvent::NoticeAction {
                url,
                machine_id,
                session_id,
                ..
            } => {
                if let (Some(m), Some(s)) = (
                    machine_id.as_deref().filter(|s| !s.is_empty()),
                    session_id.as_deref().filter(|s| !s.is_empty()),
                ) {
                    self.select_session(m.to_owned(), s.to_owned(), cx);
                    self.focus_chat_composer(window, cx);
                } else if let Some(target_url) =
                    url.as_deref().map(str::trim).filter(|u| !u.is_empty())
                {
                    if let Err(err) = open_external_url(target_url) {
                        self.last_error = Some(format!("{err}"));
                        cx.notify();
                    }
                } else {
                    self.enter_new_session_mode(None, cx);
                    self.focus_chat_composer(window, cx);
                }
            }
            HomeViewEvent::StartTask {
                project_id,
                title,
                prompt,
            } => {
                // A project window stays on its project.
                if self
                    .project_scope
                    .as_ref()
                    .is_none_or(|scope| scope == project_id)
                {
                    self.review_or_start(
                        project_id.clone(),
                        title.clone(),
                        prompt.clone(),
                        window,
                        cx,
                    );
                }
            }
            HomeViewEvent::Compose {
                session,
                project_id,
                prompt,
            } => {
                // A project window stays on its project.
                if self
                    .project_scope
                    .as_ref()
                    .is_some_and(|scope| project_id.as_ref() != Some(scope))
                {
                    return;
                }
                match session {
                    Some((machine, id)) => self.select_session(machine.clone(), id.clone(), cx),
                    None => self.enter_new_session_mode(project_id.clone(), cx),
                }
                self.focus_chat_composer(window, cx);
                self.composer.update(cx, |composer, cx| {
                    composer.insert_dictated_text(prompt, window, cx)
                });
            }
            HomeViewEvent::CloseSession {
                machine_id,
                session_id,
            } => {
                let reply = window.prompt(
                    gpui_kit::PromptLevel::Warning,
                    "Close this session?",
                    Some("This stops the agent. The transcript stays in history."),
                    &["Cancel", "Close session"],
                    cx,
                );
                let machine = machine_id.clone();
                let session = session_id.clone();
                cx.spawn(async move |weak, cx| {
                    if matches!(reply.await, Ok(1)) {
                        let _ = weak.update(cx, |this, cx| {
                            this.close_conversation(machine, session, cx);
                        });
                    }
                })
                .detach();
            }
            HomeViewEvent::QuickReply {
                machine_id,
                session_id,
                text,
            } => {
                self.controller.quick_reply_session(
                    machine_id.clone(),
                    session_id.clone(),
                    text.clone(),
                );
            }
            HomeViewEvent::RequestPairing => {
                self.request_pairing_qr(cx);
            }
        }
    }

    /// Toggles the instant `Cmd+K` / `Ctrl+K` Command Palette overlay.
    pub fn toggle_command_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.set_top_bar_popover(None, cx);
        if self.shortcuts_sheet.read(cx).is_open() {
            self.shortcuts_sheet.update(cx, |sheet, cx| sheet.close(cx));
        }
        let closing = self.palette_modal.read(cx).is_open();
        if closing {
            self.palette_modal
                .update(cx, |palette, cx| palette.close(cx));
            self.focus_handle.focus(window, cx);
        } else {
            let projects = (*self.controller.projects_arc()).to_vec();
            let sessions = (*self.controller.sessions_arc()).to_vec();
            self.palette_modal.update(cx, |palette, cx| {
                let files = self
                    .file_tree
                    .read(cx)
                    .nodes()
                    .iter()
                    .filter(|n| self.screen == MainScreen::Session && !n.is_dir())
                    .map(|n| n.rel_path.clone());
                palette.set_targets(&self.controller.machines_arc(), files);
                palette.toggle(projects, sessions, window, cx);
            });
        }
        cx.notify();
    }

    /// Toggles the instant `Cmd+/` / `Ctrl+/` Keyboard Shortcuts sheet overlay.
    pub fn toggle_shortcuts_sheet(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.set_top_bar_popover(None, cx);
        if self.palette_modal.read(cx).is_open() {
            self.palette_modal
                .update(cx, |palette, cx| palette.close(cx));
        }
        let closing = self.shortcuts_sheet.read(cx).is_open();
        self.shortcuts_sheet
            .update(cx, |sheet, cx| sheet.toggle(window, cx));
        if closing {
            self.focus_handle.focus(window, cx);
        }
        cx.notify();
    }

    /// Executes any [`PaletteCommand`] emitted by [`CommandPalette`].
    pub fn execute_palette_command(
        &mut self,
        command: PaletteCommand,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match command {
            PaletteCommand::NewSession => {
                self.enter_new_session_mode(None, cx);
                self.focus_chat_composer(window, cx);
            }
            PaletteCommand::ToggleTheme => {
                self.toggle_theme(cx);
                self.focus_handle.focus(window, cx);
            }
            PaletteCommand::OpenHome => {
                self.navigate(MainScreen::Home, cx);
                self.focus_handle.focus(window, cx);
            }
            PaletteCommand::OpenTerminals => {
                self.open_terminals_view(window, cx);
            }
            PaletteCommand::OpenTimeline => {
                self.navigate(MainScreen::Timeline, cx);
                self.focus_handle.focus(window, cx);
            }
            PaletteCommand::OpenProjects => {
                self.projects_view_selection = None;
                self.navigate(MainScreen::Projects, cx);
                self.focus_handle.focus(window, cx);
            }
            PaletteCommand::OpenMachines => {
                self.navigate(MainScreen::Machines, cx);
                self.focus_handle.focus(window, cx);
            }
            PaletteCommand::Setting(section) => {
                self.apply_nav_entry(NavEntry::Settings(section), window, cx)
            }
            PaletteCommand::Machine(id) => self.open_machine_view(id, cx),
            PaletteCommand::File(path) => self.open_file_tree_preview(&path, window, cx),
            PaletteCommand::OpenSettings => {
                self.navigate(MainScreen::Settings, cx);
                self.focus_handle.focus(window, cx);
            }
            PaletteCommand::ToggleTerminal => {
                self.open_or_toggle_contextual_terminal(window, cx);
            }
            PaletteCommand::ToggleChanges => {
                self.toggle_diff(cx);
                self.focus_handle.focus(window, cx);
            }
            PaletteCommand::ToggleFiles => {
                self.toggle_files(cx);
                self.focus_handle.focus(window, cx);
            }
            PaletteCommand::ToggleDevices => {
                self.toggle_devices(cx);
                self.focus_handle.focus(window, cx);
            }
            PaletteCommand::SelectProject { project_id } => {
                self.open_project_view(project_id, cx);
                self.focus_handle.focus(window, cx);
            }
            PaletteCommand::SelectSession {
                machine_id,
                session_id,
            } => {
                self.select_session(machine_id, session_id, cx);
                self.focus_chat_composer(window, cx);
            }
        }
    }

    /// Selects an existing session and loads its transcript and diff asynchronously.
    pub fn select_session(
        &mut self,
        machine_id: String,
        session_id: String,
        cx: &mut Context<Self>,
    ) {
        if let Some(scope) = &self.project_scope
            && self
                .controller
                .sessions_arc()
                .iter()
                .find(|row| row.machine_id == machine_id && row.id == session_id)
                .and_then(|row| row.project_id.as_ref())
                .is_some_and(|id| id != scope)
        {
            return;
        }
        self.selected_artifact = None;
        self.worktree_menu_open = false;
        self.sync_current_nav_substate(cx);
        self.set_screen(MainScreen::Session);
        self.show_global_sidebar_in_session = false;
        self.new_session_mode = false;
        self.show_all_entries = false;
        self.todos_expanded = false;
        self.tool_fold_state = None;
        self.chat_find_match_idx = 0;
        self.switch_session_tabs(&machine_id, &session_id, cx);

        let mut session_cwd = None;
        if let Some(row) = self
            .controller
            .sessions_arc()
            .iter()
            .find(|s| s.machine_id == machine_id && s.id == session_id)
        {
            self.project_id = row.project_id.clone().or_else(|| {
                let projects = self.controller.projects_arc();
                row.cwd.as_deref().and_then(|cwd| {
                    projects
                        .iter()
                        .find(|p| p.local_path.as_deref().is_some_and(|lp| in_folder(cwd, lp)))
                        .map(|p| p.id.clone())
                })
            });
            if self.detached && self.project_scope.is_none() {
                self.project_scope.clone_from(&self.project_id);
            }
            session_cwd = row.cwd.clone();
        }

        self.custom_diff = None;
        self.controller
            .select_session(machine_id.clone(), session_id.clone());

        let session_root = self
            .controller
            .open_session_arc()
            .as_deref()
            .and_then(active_session_root)
            .or(session_cwd);

        if let Some(local_dir) = session_root.clone().filter(|p| p.exists()) {
            self.terminal
                .update(cx, |term, _| term.set_cwd(Some(local_dir)));
        }

        if !self.right_dock_dismissed && self.right_dock == RightDockMode::Closed {
            self.restore_default_open_dock(cx);
        }
        if self.is_dock_mode_open(RightDockMode::Files) {
            self.sync_files_dock_for_active_root(true, cx);
        } else {
            self.ensure_default_files_dock(cx);
        }

        if self.is_dock_mode_open(RightDockMode::Diff)
            && self.controller.open_diff_arc().is_none()
            && let Some((mid, sid, diff_cwd)) = self.active_diff_target()
        {
            self.controller
                .refresh_session_diff(mid, sid, diff_cwd, self.diff_scope);
        }
        self.sync_diff_pane(cx);
        self.composer.update(cx, |composer, cx| {
            composer.set_target(
                ComposerTarget::Existing {
                    machine_id,
                    session_id,
                },
                cx,
            );
        });
        self.record_current_nav(cx);
        self.chat_pin_next_transcript = true;
        self.pin_chat_scroll_to_bottom();
        cx.notify();
    }

    /// Enters new-session draft mode targeted at the currently selected project.
    pub fn enter_new_session_mode(&mut self, project_id: Option<String>, cx: &mut Context<Self>) {
        self.worktree_menu_open = false;
        self.sync_current_nav_substate(cx);
        if project_id.is_some() {
            self.project_id = project_id;
        } else if self.project_id.is_none() {
            self.project_id = self.controller.projects_arc().first().map(|p| p.id.clone());
        }

        self.set_screen(MainScreen::Session);
        self.show_global_sidebar_in_session = false;
        self.start_question = next_intro();
        self.new_session_mode = true;
        self.tool_fold_state = None;
        self.chat_find_match_idx = 0;
        self.custom_diff = None;
        let target_project = self.project_id.clone();
        let cwd = project_cwd(&self.controller, target_project.as_deref());
        if let Some(ref dir) = cwd
            && dir.exists()
        {
            self.terminal
                .update(cx, |term, _| term.set_cwd(Some(dir.clone())));
        }
        // The start page keeps its panes away until one is asked for.
        self.set_dock_slot_mode(DockSlot::Top, RightDockMode::Closed, cx);
        self.sync_diff_pane(cx);
        self.composer.update(cx, |composer, cx| {
            composer.set_target(
                ComposerTarget::NewDraft {
                    project_id: target_project,
                    cwd,
                },
                cx,
            );
        });
        self.record_current_nav(cx);
        cx.notify();
    }

    /// Starts a new session directly from the floating Quick Bar prompt and switches to it.
    pub fn start_prompt_from_quick_bar(&mut self, prompt: String, cx: &mut Context<Self>) {
        let trimmed = prompt.trim().to_owned();
        if trimmed.is_empty() {
            return;
        }
        if self.project_id.is_none() {
            self.project_id = self.controller.projects_arc().first().map(|p| p.id.clone());
        }

        self.start_task(self.project_id.clone(), trimmed, None, cx);
    }

    /// Opens the session already saved under `title` on any machine, and starts the task only
    /// when there is none.
    fn review_or_start(
        &mut self,
        project_id: String,
        title: String,
        prompt: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // None while the lookup of an earlier click still runs.
        let Some(found) = self
            .controller
            .find_task_session(project_id.clone(), title.clone())
        else {
            return;
        };
        cx.spawn_in(window, async move |this, cx| {
            let found = found.await.ok().flatten();
            let _ = this.update_in(cx, |this, window, cx| match found {
                Some(row) => {
                    this.select_session(row.machine_id, row.id, cx);
                    this.focus_chat_composer(window, cx);
                }
                None => this.start_task(Some(project_id), prompt, Some(title), cx),
            });
        })
        .detach();
    }

    /// Starts an agent on `prompt` with the machine and model picked last, and opens it.
    fn start_task(
        &mut self,
        project_id: Option<String>,
        prompt: String,
        title: Option<String>,
        cx: &mut Context<Self>,
    ) {
        self.sync_current_nav_substate(cx);
        let cwd = project_cwd(&self.controller, project_id.as_deref());
        let (machine_id, agent, model) = self.composer.read(cx).new_session_defaults();

        self.controller.start_session(StartSessionRequest {
            machine_id,
            project_id,
            cwd,
            agent,
            model,
            prompt,
            images: Vec::new(),
            title,
        });

        self.set_screen(MainScreen::Session);
        self.show_global_sidebar_in_session = false;
        self.new_session_mode = false;
        self.tool_fold_state = None;
        self.worktree_menu_open = false;
        self.ensure_default_files_dock(cx);
        self.sync_selection_from_controller(cx);
        self.record_current_nav(cx);
        self.chat_pin_next_transcript = true;
        self.pin_chat_scroll_to_bottom();
        cx.notify();
    }

    /// Answers the open session's pending approval or question card.
    pub fn answer_active_question(
        &mut self,
        question_id: String,
        answer: String,
        cx: &mut Context<Self>,
    ) {
        let Some(open) = self.controller.open_session_arc() else {
            return;
        };
        self.controller.answer_question(
            open.row.machine_id.clone(),
            open.row.id.clone(),
            question_id,
            answer,
        );
        self.chat_pin_next_transcript = true;
        self.pin_chat_scroll_to_bottom();
        cx.notify();
    }

    fn pin_chat_scroll_to_bottom(&self) {
        // gpui-fast treats scroll_to_bottom() as a quiet no-op when offset.y <= -max_offset.y
        // before new content or shrunk viewport (Working row / Steer bar) lays out. Setting a
        // sentinel offset bumps the scroll handle's state version so clamp_scroll_position
        // always clamps to the new -scroll_max.y on prepaint.
        self.chat_scroll
            .set_offset(point(px(0.0), px(-1_000_000_000.0)));
        self.chat_scroll.scroll_to_bottom();
    }

    fn is_chat_near_bottom(&self) -> bool {
        let max_y = f32::from(self.chat_scroll.max_offset().y);
        let off_y = f32::from(self.chat_scroll.offset().y);
        max_y <= 1.0 || (max_y + off_y) <= 48.0
    }

    fn ensure_default_files_dock(&mut self, cx: &mut Context<Self>) {
        if self.right_dock_dismissed {
            return;
        }
        if self.right_dock == RightDockMode::Closed {
            self.restore_default_open_dock(cx);
        } else {
            self.hydrate_dock_mode(self.right_dock, cx);
            if let Some(bottom_mode) = self.right_bottom_dock {
                self.hydrate_dock_mode(bottom_mode, cx);
            }
        }
    }

    fn is_remote_machine(&self, machine_id: &str) -> bool {
        self.controller
            .machines_arc()
            .iter()
            .find(|m| m.id == machine_id)
            .is_some_and(|m| !m.is_local)
    }

    fn refresh_remote_files_if_needed(&self) {
        if self.new_session_mode {
            return;
        }
        let Some(detail) = self.controller.open_session_arc() else {
            return;
        };
        let Some(root) = active_session_root(&detail) else {
            return;
        };
        if self.is_remote_machine(&detail.row.machine_id) || !root.is_dir() {
            self.controller
                .refresh_files(detail.row.machine_id.clone(), root);
        }
    }

    fn sync_files_dock_for_active_root(
        &mut self,
        trigger_remote_refresh: bool,
        cx: &mut Context<Self>,
    ) {
        if !self.new_session_mode
            && let Some(detail) = self.controller.open_session_arc()
            && let Some(root) = active_session_root(&detail)
        {
            let is_remote = self.is_remote_machine(&detail.row.machine_id) || !root.is_dir();
            if is_remote {
                let cached_matches = self
                    .controller
                    .open_files_root()
                    .as_deref()
                    .is_some_and(|cached_root| paths_match_ui(cached_root, &root));
                let cached_entries = if cached_matches {
                    self.controller.open_files()
                } else {
                    Vec::new()
                };

                if !cached_entries.is_empty() {
                    let root_clone = root.clone();
                    self.file_tree.update(cx, |pane, cx| {
                        pane.set_remote_entries(root_clone, &cached_entries, cx);
                    });
                } else if root.is_dir() {
                    let root_clone = root.clone();
                    self.file_tree
                        .update(cx, |pane, cx| pane.open_root(root_clone, cx));
                } else {
                    let root_clone = root.clone();
                    self.file_tree.update(cx, |pane, cx| {
                        pane.set_remote_entries(root_clone, &[], cx);
                    });
                }

                if trigger_remote_refresh {
                    self.controller
                        .refresh_files(detail.row.machine_id.clone(), root);
                }
            } else {
                self.file_tree
                    .update(cx, |pane, cx| pane.open_root(root, cx));
            }
            return;
        }

        let root = self.active_workspace_root();
        self.file_tree
            .update(cx, |pane, cx| pane.open_root(root, cx));
    }

    /// Explicitly closes the Right Dock until the user reopens a dock tab.
    pub fn close_right_dock(&mut self, cx: &mut Context<Self>) {
        self.collapsed_tab = self.active_top_dock_tab();
        self.worktree_menu_open = false;
        self.pending_preview_image = None;
        self.right_dock_dismissed = true;
        self.right_dock_zoomed = false;
        self.switch_right_dock(RightDockMode::Closed, cx);
        self.save_dock_layout();
        cx.notify();
    }

    /// Restore the selected tab if it still belongs to this session.
    pub fn reopen_right_dock(&mut self, cx: &mut Context<Self>) {
        self.unfold_right_dock();
        if let Some(tab) = self
            .collapsed_tab
            .take()
            .filter(|tab| self.top_dock_tabs.contains(tab))
        {
            let mode = tab.to_dock_mode();
            self.set_dock_slot_mode(DockSlot::Top, mode, cx);
            self.hydrate_dock_mode(mode, cx);
        } else {
            self.restore_default_open_dock(cx);
        }
    }

    /// Activates the `Files` tab in whichever dock slot (`Top` or `Bottom`) hosts `Files`.
    pub fn open_files_dock(&mut self, cx: &mut Context<Self>) {
        self.unfold_right_dock();
        let slot = self
            .slot_for_tab(DockTabKind::Files)
            .unwrap_or(DockSlot::Top);
        self.set_dock_slot_mode(slot, RightDockMode::Files, cx);
        self.sync_files_dock_for_active_root(true, cx);
        cx.notify();
    }

    /// Activates the `Changes` (`Diff`) tab immediately, refreshing only when no diff is loaded.
    pub fn open_diff_dock(&mut self, cx: &mut Context<Self>) {
        self.unfold_right_dock();
        let had_custom_diff = self.custom_diff.take().is_some();
        let slot = self
            .slot_for_tab(DockTabKind::Changes)
            .unwrap_or(DockSlot::Top);
        self.set_dock_slot_mode(slot, RightDockMode::Diff, cx);
        self.sync_diff_pane(cx);
        if had_custom_diff || self.controller.open_diff_arc().is_none() {
            self.refresh_active_diff(cx);
        } else {
            cx.notify();
        }
    }

    /// Switches the Changes pane between full-branch and uncommitted-only scope and refreshes.
    pub fn set_diff_scope(&mut self, scope: DiffScope, cx: &mut Context<Self>) {
        if self.diff_scope == scope && self.custom_diff.is_none() {
            return;
        }
        self.diff_scope = scope;
        self.custom_diff = None;
        self.refresh_active_diff(cx);
    }

    /// Manually refreshes the active session's Changes diff.
    pub fn trigger_diff_refresh(&mut self, cx: &mut Context<Self>) {
        self.refresh_active_diff(cx);
    }

    /// Activates the `Artifacts` tab in whichever dock slot hosts `Artifacts`.
    pub fn open_artifacts_dock(&mut self, cx: &mut Context<Self>) {
        self.unfold_right_dock();
        let slot = self
            .slot_for_tab(DockTabKind::Artifacts)
            .unwrap_or(DockSlot::Top);
        self.set_dock_slot_mode(slot, RightDockMode::Artifacts, cx);
        cx.notify();
    }

    /// Activates the `Subagents` (`Agents`) tab in whichever dock slot hosts `Agents`.
    pub fn open_subagents_dock(&mut self, cx: &mut Context<Self>) {
        self.unfold_right_dock();
        let slot = self
            .slot_for_tab(DockTabKind::Agents)
            .unwrap_or(DockSlot::Top);
        self.set_dock_slot_mode(slot, RightDockMode::Subagents, cx);
        cx.notify();
    }

    /// Activates the `Devices` tab in the Right Dock without toggling it closed if already open.
    pub fn open_devices_dock(&mut self, cx: &mut Context<Self>) {
        self.unfold_right_dock();
        if !self.has_dock_tab(DockTabKind::Devices) {
            self.new_tab_slot().push(DockTabKind::Devices);
            self.save_dock_layout();
        }
        let slot = self
            .slot_for_tab(DockTabKind::Devices)
            .unwrap_or(DockSlot::Top);
        let items: Vec<DevicePaneItem> = self
            .controller
            .devices()
            .into_iter()
            .map(DevicePaneItem::from)
            .collect();
        self.set_dock_slot_mode(slot, RightDockMode::Devices, cx);
        self.device_pane.update(cx, |pane, cx| {
            pane.set_devices(items, cx);
            pane.open(cx);
        });
        self.controller.refresh_devices();
        cx.notify();
    }

    fn new_dock_terminal(&mut self, slot: DockSlot, window: &mut Window, cx: &mut Context<Self>) {
        if !self.has_dock_tab(DockTabKind::Terminal) && !self.terminal.read(cx).is_open() {
            match slot {
                DockSlot::Top => &mut self.top_dock_tabs,
                DockSlot::Bottom => &mut self.bottom_dock_tabs,
                DockSlot::Below => &mut self.below_tabs,
            }
            .push(DockTabKind::Terminal);
            self.open_terminal_dock(window, cx);
            self.save_dock_layout();
            return;
        }
        self.next_document += 1;
        let id = self.next_document;
        let cwd = self.active_session_cwd();
        let pane = cx.new(|cx| TerminalPane::new_idle(cwd, cx));
        cx.subscribe(&pane, move |this, _, event, cx| {
            if matches!(
                event,
                TerminalPaneEvent::Exited(_) | TerminalPaneEvent::Closed
            ) {
                for parked in this.parked_tabs.values_mut() {
                    parked.retain(|tab| tab.id != id);
                }
                this.close_tab(DockTabKind::Document(id), cx);
            }
        })
        .detach();
        pane.update(cx, |term, cx| {
            term.open(None, cx);
            term.focus(window, cx);
        });
        self.extra_terminals.insert(id, pane);
        match slot {
            DockSlot::Top => &mut self.top_dock_tabs,
            DockSlot::Bottom => &mut self.bottom_dock_tabs,
            DockSlot::Below => &mut self.below_tabs,
        }
        .push(DockTabKind::Document(id));
        self.set_dock_slot_mode(slot, RightDockMode::Document(id), cx);
        cx.notify();
    }

    pub fn open_terminal_dock(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.unfold_right_dock();
        if !self.has_dock_tab(DockTabKind::Terminal) {
            self.new_tab_slot().push(DockTabKind::Terminal);
            self.save_dock_layout();
        }
        let slot = self
            .slot_for_tab(DockTabKind::Terminal)
            .unwrap_or(DockSlot::Top);
        let cwd = self.active_session_cwd();
        self.set_dock_slot_mode(slot, RightDockMode::Terminal, cx);
        self.terminal.update(cx, |term, cx| {
            if !term.is_open() {
                term.open(cwd, cx);
            } else if let Some(dir) = cwd {
                term.set_cwd(Some(dir));
            }
            term.focus(window, cx);
        });
        cx.notify();
    }

    /// Toggles the `Artifacts` tab (`Cmd+4`) in the Right Dock.
    pub fn toggle_artifacts(&mut self, cx: &mut Context<Self>) {
        if self.is_dock_mode_open(RightDockMode::Artifacts) {
            self.close_right_dock(cx);
        } else {
            self.open_artifacts_dock(cx);
        }
    }

    /// Toggles the `Subagents` tab in the Right Dock.
    pub fn toggle_subagents(&mut self, cx: &mut Context<Self>) {
        if self.is_dock_mode_open(RightDockMode::Subagents) {
            self.close_right_dock(cx);
        } else {
            self.open_subagents_dock(cx);
        }
    }

    /// Toggles the right Diff pane, dropping any open child webview first.
    pub fn toggle_diff(&mut self, cx: &mut Context<Self>) {
        self.custom_diff = None;
        if self.is_dock_mode_open(RightDockMode::Diff) {
            self.close_right_dock(cx);
        } else {
            self.open_diff_dock(cx);
        }
    }

    /// Toggles the project file explorer (`FileTreePane`) in the right dock.
    pub fn toggle_files(&mut self, cx: &mut Context<Self>) {
        if self.is_dock_mode_open(RightDockMode::Files) {
            self.close_right_dock(cx);
            return;
        }
        self.open_files_dock(cx);
    }

    /// Toggles the mobile simulator and emulator mirror (`DeviceMirrorPane`) in the right dock.
    pub fn toggle_devices(&mut self, cx: &mut Context<Self>) {
        if self.is_dock_mode_open(RightDockMode::Devices) {
            self.close_dock_mode(RightDockMode::Devices, cx);
            return;
        }
        self.open_devices_dock(cx);
    }

    /// Toggles the right Diff pane for a specific session clicked via its sidebar Changes chip.
    pub fn toggle_diff_for_session(
        &mut self,
        machine_id: String,
        session_id: String,
        cx: &mut Context<Self>,
    ) {
        let same_session = self.screen == MainScreen::Session
            && !self.new_session_mode
            && self.machine_id.as_deref() == Some(machine_id.as_str())
            && self.session_id.as_deref() == Some(session_id.as_str());

        if same_session {
            self.toggle_diff(cx);
            return;
        }

        self.switch_right_dock(RightDockMode::Closed, cx);
        self.select_session(machine_id, session_id, cx);
        self.open_diff_dock(cx);
    }

    /// Toggles the native terminal pane (`Ghostty VT` on macOS, `Alacritty VT` on Linux),
    /// targeting the open session's working directory when available.
    pub fn toggle_terminal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.screen == MainScreen::Terminals {
            if self.terminal.read(cx).is_open() {
                self.terminal.update(cx, |term, cx| term.close(cx));
                self.focus_handle.focus(window, cx);
                cx.notify();
            } else {
                self.open_local_terminal(window, cx);
            }
            return;
        }

        if self.is_dock_mode_open(RightDockMode::Terminal) {
            self.close_dock_mode(RightDockMode::Terminal, cx);
            self.focus_handle.focus(window, cx);
            return;
        }

        self.open_terminal_dock(window, cx);
    }

    /// Toggles the active preview pane. Closing drops any open native webview immediately.
    pub fn toggle_preview(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.right_dock != RightDockMode::Closed
            && (self.right_dock.is_preview()
                || self
                    .right_bottom_dock
                    .is_some_and(RightDockMode::is_preview))
        {
            if self
                .right_bottom_dock
                .is_some_and(RightDockMode::is_preview)
            {
                let prev = self.right_bottom_dock;
                self.right_bottom_dock = self
                    .bottom_dock_tabs
                    .first()
                    .copied()
                    .map(DockTabKind::to_dock_mode);
                if let Some(p) = prev {
                    self.close_unmounted_dock_mode(p, cx);
                }
            } else {
                self.switch_right_dock(RightDockMode::Closed, cx);
            }
            cx.notify();
            return;
        }

        if let Some(artifact) = self.latest_existing_session_artifact() {
            self.open_artifact_path(&artifact, false, window, cx);
            return;
        }

        self.switch_right_dock(RightDockMode::HtmlPreview, cx);
        self.preview.update(cx, |preview, cx| {
            preview.open_empty(cx);
        });
        cx.notify();
    }

    /// Opens a `.pdf` document in the native zero-webview `PdfPreviewPane`.
    pub fn open_pdf_preview(&mut self, path: impl AsRef<Path>, cx: &mut Context<Self>) {
        let path_buf = path.as_ref().to_path_buf();
        let label = path_buf
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        let pane = cx.new(|_| PdfPreviewPane::new());
        pane.update(cx, |pane, cx| pane.open_file(path_buf, cx));
        self.mount_viewer(label, pane.clone(), PdfPreviewPane::is_open, None, cx);
        cx.notify();
    }

    /// Opens a `.glb`, `.gltf`, `.obj`, or `.stl` mesh in the native `Viewer3dPane`.
    pub fn open_model_3d_preview(&mut self, path: impl AsRef<Path>, cx: &mut Context<Self>) {
        let path_buf = path.as_ref().to_path_buf();
        let label = path_buf
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        let pane = cx.new(|_| Viewer3dPane::new());
        pane.update(cx, |pane, cx| pane.open_file(path_buf, cx));
        self.mount_viewer(label, pane.clone(), Viewer3dPane::is_open, None, cx);
        cx.notify();
    }

    /// Opens an `.svg` vector document in the native zero-webview `SvgPreviewPane`.
    pub fn open_svg_preview(&mut self, path: impl AsRef<Path>, cx: &mut Context<Self>) {
        let path_buf = path.as_ref().to_path_buf();
        let label = path_buf
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        let pane = cx.new(|_| SvgPreviewPane::new());
        pane.update(cx, |pane, cx| pane.open_file(path_buf, cx));
        self.mount_viewer(label, pane.clone(), SvgPreviewPane::is_open, None, cx);
        cx.notify();
    }

    /// Routes a clicked Markdown hyperlink or relative artifact path to the appropriate native
    /// preview dock (`PdfPreview`, `Model3dPreview`, `SvgPreview`, `HtmlPreview`), `beep://`
    /// session link, or external OS handler.
    /// Opens a link of the open session in the browser. A server an agent started on another
    /// machine is reached through a port forwarded here.
    fn open_session_url(&mut self, url: &str, cx: &mut Context<Self>) {
        let machine = self
            .active_remote_file_machine_id()
            .filter(|machine| self.is_remote_machine(machine));
        let Some((machine, port)) = machine.zip(loopback_port(url)) else {
            if let Err(err) = open_external(url) {
                self.last_error = Some(format!("{err}"));
                cx.notify();
            }
            return;
        };

        let forward = self.controller.forward_port(machine, port);
        let url = url.to_owned();
        cx.spawn(async move |weak, cx| {
            let opened = match forward.await {
                Ok(Ok(local)) => open_external(&with_loopback_port(&url, local)),
                Ok(Err(error)) => Err(error),
                Err(_) => return,
            };
            if let Err(error) = opened {
                let _ = weak.update(cx, |this, cx| {
                    this.last_error = Some(format!("{error:#}"));
                    cx.notify();
                });
            }
        })
        .detach();
    }

    pub fn open_markdown_link(
        &mut self,
        raw_link: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let trimmed = raw_link.trim();
        if trimmed.is_empty() {
            return;
        }

        if let Some(rest) = trimmed.strip_prefix("beep://session/") {
            let (sess, mach) = match rest.split_once('@') {
                Some((s, m)) => (s.trim(), Some(m.trim())),
                None => (rest.trim(), None),
            };
            if let Some((machine_id, session_id)) = self
                .controller
                .sessions_arc()
                .iter()
                .find(|r| {
                    r.id == sess && mach.is_none_or(|m| r.machine_id == m || r.machine_name == m)
                })
                .map(|r| (r.machine_id.clone(), r.id.clone()))
            {
                self.select_session(machine_id, session_id, cx);
            }
            return;
        }

        if trimmed.starts_with("http://")
            || trimmed.starts_with("https://")
            || trimmed.starts_with("mailto:")
        {
            self.open_session_url(trimmed, cx);
            return;
        }

        let local_target = if let Some(rest) = trimmed.strip_prefix("file://") {
            rest.strip_prefix("localhost").unwrap_or(rest)
        } else {
            trimmed
        };
        let clean_rel = strip_artifact_anchor(strip_artifact_anchor(local_target));
        let resolved = self.resolve_session_file_path(Path::new(clean_rel));

        self.preview_origin = RightDockMode::Artifacts;
        self.open_artifact_path(&resolved, true, window, cx);
    }

    fn resolve_session_file_path(&self, candidate: &Path) -> PathBuf {
        if candidate.is_absolute() {
            return candidate.to_path_buf();
        }
        let open_detail = (!self.new_session_mode)
            .then(|| self.controller.open_session_arc())
            .flatten();
        let active_root = open_detail
            .as_deref()
            .and_then(active_session_root)
            .or_else(|| self.active_session_cwd());
        let session_cwd = open_detail
            .as_deref()
            .and_then(|d| d.row.cwd.clone())
            .or_else(|| self.active_session_cwd());
        resolve_session_relative_path(candidate, active_root.as_deref(), session_cwd.as_deref())
    }

    /// Classifies `path` with [`classify_artifact_path`] and opens it in the matching native
    /// right-dock preview (`PdfPreview`, `Model3dPreview`, `SvgPreview`, `HtmlPreview`, `Diff`,
    /// or zero-webview `FilePreview`), streaming bytes over the mesh when `path` lives on a
    /// remote session machine.
    pub fn open_artifact_path(
        &mut self,
        path: &Path,
        fallback_external: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.is_reopening(path) {
            self.unfold_right_dock();
        }
        self.selected_artifact =
            (self.preview_origin == RightDockMode::Artifacts).then(|| path.to_path_buf());

        if classify_artifact_path(path) == ArtifactKind::Sheet {
            self.open_sheet(path, window, cx);
            return;
        }

        if let Some(machine_id) = self.active_remote_file_machine_id()
            && (self.is_remote_machine(&machine_id) || !path.is_file())
        {
            self.open_remote_artifact_bytes(machine_id, path, window, cx);
            return;
        }

        self.opening = Some(path.to_path_buf());
        let title = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("File")
            .to_owned();

        match classify_artifact_path(path) {
            ArtifactKind::Pdf => {
                self.open_pdf_preview(path, cx);
            }
            ArtifactKind::Model3d => {
                self.open_model_3d_preview(path, cx);
            }
            ArtifactKind::Svg => {
                self.open_svg_preview(path, cx);
            }
            ArtifactKind::Media(_) => {
                self.open_remote_artifact_bytes("local".into(), path, window, cx)
            }
            ArtifactKind::Html => match std::fs::read_to_string(path) {
                Ok(html) => {
                    let label = title.clone();
                    let save_path = path.to_path_buf();
                    let workspace = cx.entity().downgrade();
                    let on_save: crate::webview::HtmlSaveCallback =
                        Rc::new(move |updated, _, cx| {
                            if let Err(err) = std::fs::write(&save_path, updated.as_bytes()) {
                                let _ = workspace.update(cx, |this, cx| {
                                    this.last_error = Some(format!(
                                        "Failed to save {}: {err}",
                                        save_path.display()
                                    ));
                                    cx.notify();
                                });
                            }
                        });
                    let pane = cx.new(|_| LazyHtmlPreview::new());
                    pane.update(cx, |preview, cx| {
                        preview.open_editable_html(title, html, Some(on_save), window, cx)
                    });
                    self.mount_viewer(
                        label,
                        pane.clone(),
                        LazyHtmlPreview::is_open,
                        Some(pane),
                        cx,
                    );
                    cx.notify();
                }
                Err(err) => {
                    self.last_error = Some(format!("Failed to read {}: {err}", path.display()));
                    cx.notify();
                }
            },
            ArtifactKind::Diff => match read_bounded_utf8(path, MAX_LOCAL_PREVIEW_BYTES) {
                Ok((raw, _)) => {
                    let parsed = parse_unified_diff(&raw, Some(title));
                    self.custom_diff = (!parsed.files.is_empty()).then(|| Arc::new(parsed));
                    if self.custom_diff.is_some() {
                        self.custom_diff_rev = self.custom_diff_rev.wrapping_add(1);
                    }
                    self.switch_right_dock(RightDockMode::Diff, cx);
                    if self.custom_diff.is_some() {
                        self.sync_diff_pane(cx);
                        cx.notify();
                    } else {
                        self.refresh_active_diff(cx);
                    }
                }
                Err(err) => {
                    self.last_error = Some(format!("Failed to read {}: {err}", path.display()));
                    cx.notify();
                }
            },
            ArtifactKind::Image => match std::fs::read(path) {
                Ok(bytes) => {
                    self.open_image_preview_from_bytes(
                        title,
                        &path.display().to_string(),
                        &bytes,
                        cx,
                    );
                }
                Err(err) => {
                    self.last_error = Some(format!("Failed to read {}: {err}", path.display()));
                    cx.notify();
                }
            },
            ArtifactKind::Sheet => {}
            ArtifactKind::CodeText => {
                if !path.is_file() && fallback_external {
                    if let Err(err) = open_external(&path.to_string_lossy()) {
                        self.last_error = Some(format!("{err}"));
                        cx.notify();
                    }
                    return;
                }

                match read_bounded_utf8_checked(path, MAX_LOCAL_PREVIEW_BYTES) {
                    Ok((raw, byte_truncated, binary)) => {
                        let (lines, line_truncated) =
                            collect_bounded_code_lines(&raw, byte_truncated, MAX_LOCAL_CODE_LINES);
                        let (root, rel_path) = self.resolve_preview_root_and_rel(path);
                        self.mount_file(
                            LocalFilePreview::Code {
                                title,
                                machine_id: "local".to_owned(),
                                root,
                                rel_path,
                                text: raw,
                                lines,
                                truncated: line_truncated,
                                binary,
                            },
                            cx,
                        );
                        cx.notify();
                    }
                    Err(err) => {
                        self.last_error = Some(format!("Failed to read {}: {err}", path.display()));
                        cx.notify();
                    }
                }
            }
        }
        // Kinds without a tab of their own leave it behind.
        self.opening = None;
    }

    /// Opens a spreadsheet in its own tab, which reads the file itself: a large CSV stays
    /// on its machine.
    fn open_sheet(&mut self, path: &Path, window: &mut Window, cx: &mut Context<Self>) {
        let machine = self.active_remote_file_machine_id();
        let local = machine
            .as_deref()
            .is_none_or(|machine| !self.is_remote_machine(machine) && path.is_file());
        let (root, rel) = self.resolve_preview_root_and_rel(path);
        let source = SheetSource {
            machine: machine.unwrap_or_else(|| "local".to_owned()),
            path: path.to_path_buf(),
            root,
            rel,
            local,
        };
        let open = self.viewers.iter().find_map(|(&id, viewer)| {
            let sheet = viewer.sheet.as_ref()?;
            (self.has_dock_tab(DockTabKind::Document(id)) && sheet.read(cx).shows(&source))
                .then(|| (id, sheet.clone()))
        });
        if let Some((id, sheet)) = open {
            sheet.update(cx, |sheet, cx| sheet.refresh(cx));
            self.switch_right_dock(RightDockMode::Document(id), cx);
            return;
        }
        let title = path.file_name().map_or_else(
            || "Spreadsheet".into(),
            |name| name.to_string_lossy().into_owned(),
        );
        let controller = self.controller.clone();
        let sheet = cx.new(|cx| SheetView::new(controller, source, window, cx));
        self.mount_viewer(title, sheet.clone(), |_| true, None, cx);
        if let Some(viewer) = self.viewers.get_mut(&self.next_document) {
            viewer.sheet = Some(sheet.clone());
        }
        sheet.update(cx, |sheet, cx| sheet.focus(window, cx));
        cx.notify();
    }

    /// Whether closing the window would lose edits to a file.
    pub fn has_unsaved_edits(&self, cx: &gpui_kit::App) -> bool {
        self.files
            .values()
            .any(|file| file.file_edit_dirty || file.file_edit_saving)
            || self.viewers.values().any(|viewer| {
                viewer
                    .sheet
                    .as_ref()
                    .is_some_and(|sheet| sheet.read(cx).unsaved(cx))
            })
    }

    fn sheet_focused(&self, window: &Window, cx: &gpui_kit::App) -> bool {
        self.viewers.values().any(|viewer| {
            viewer
                .sheet
                .as_ref()
                .is_some_and(|sheet| sheet.read(cx).has_focus(window))
        })
    }

    fn active_remote_file_machine_id(&self) -> Option<String> {
        if self.new_session_mode {
            return None;
        }
        self.controller
            .open_session_arc()
            .map(|d| d.row.machine_id.clone())
            .or_else(|| self.machine_id.clone())
            .filter(|m| !m.trim().is_empty())
    }

    fn open_remote_artifact_bytes(
        &mut self,
        machine_id: String,
        path: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let seq = self.remote_file_seq;
        let origin = self.preview_origin;
        let resolved_str = path.to_string_lossy().into_owned();
        let title = path
            .file_name()
            .and_then(|n| n.to_str())
            .filter(|s| !s.is_empty())
            .unwrap_or("File")
            .to_owned();
        let kind = classify_artifact_path(path);
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .map(str::to_ascii_lowercase);

        let rx = self
            .controller
            .load_file_bytes(machine_id.clone(), resolved_str.clone());

        cx.spawn_in(window, async move |weak, cx| {
            let Ok(outcome) = rx.await else {
                return;
            };
            let _ = weak.update_in(cx, |this, window, cx| {
                if this.remote_file_seq != seq {
                    return;
                }
                match outcome {
                    Ok(bytes) => {
                        this.opening = Some(PathBuf::from(&resolved_str));
                        this.preview_origin = origin;
                        this.present_loaded_file_bytes(
                            machine_id,
                            &resolved_str,
                            title,
                            kind,
                            ext.as_deref(),
                            bytes,
                            window,
                            cx,
                        );
                        this.opening = None;
                    }
                    // A file of the last launch can be gone by now.
                    Err(_) if this.is_reopening(Path::new(&resolved_str)) => {
                        this.reopening
                            .retain(|tab| tab.path != Path::new(&resolved_str));
                        this.remember_tabs();
                    }
                    Err(err) => {
                        this.last_error = Some(format!("Failed to read {resolved_str}: {err}"));
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }

    #[allow(clippy::too_many_arguments)]
    fn present_loaded_file_bytes(
        &mut self,
        machine_id: String,
        display_path: &str,
        title: String,
        kind: ArtifactKind,
        ext_lower: Option<&str>,
        bytes: Vec<u8>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.is_reopening(Path::new(display_path)) {
            self.unfold_right_dock();
        }

        match kind {
            ArtifactKind::Pdf => {
                let label = title.clone();
                let pane = cx.new(|_| PdfPreviewPane::new());
                pane.update(cx, |pane, cx| pane.open_bytes(title, bytes, cx));
                self.mount_viewer(label, pane.clone(), PdfPreviewPane::is_open, None, cx);
            }
            ArtifactKind::Model3d => {
                let mesh_res = match ext_lower {
                    Some("stl") => load_stl_bytes(&bytes),
                    Some("obj") => load_obj_bytes(&bytes),
                    _ => load_gltf_bytes(&bytes),
                };
                match mesh_res {
                    Ok(mesh) => {
                        let label = title.clone();
                        let pane = cx.new(|_| Viewer3dPane::new());
                        pane.update(cx, |pane, cx| pane.open_mesh(title, mesh, cx));
                        self.mount_viewer(label, pane.clone(), Viewer3dPane::is_open, None, cx);
                    }
                    Err(err) => {
                        self.last_error = Some(format!("Failed to parse {display_path}: {err}"));
                    }
                }
            }
            ArtifactKind::Svg => {
                let svg_text = String::from_utf8_lossy(&bytes);
                let label = title.clone();
                let pane = cx.new(|_| SvgPreviewPane::new());
                pane.update(cx, |pane, cx| pane.open_svg(title, svg_text.as_ref(), cx));
                self.mount_viewer(label, pane.clone(), SvgPreviewPane::is_open, None, cx);
            }
            ArtifactKind::Html | ArtifactKind::Media(_) => {
                let html = if let ArtifactKind::Media(mime) = kind {
                    use base64::{Engine as _, engine::general_purpose::STANDARD};
                    let tag = if mime.starts_with("video/") {
                        "video"
                    } else if mime.starts_with("audio/") {
                        "audio"
                    } else {
                        "img"
                    };
                    let data = STANDARD.encode(&bytes);
                    format!(
                        r#"<!doctype html><meta name="viewport" content="width=device-width"><style>body{{margin:0;background:#171717;display:grid;place-items:center;height:100vh}}img,video,audio{{max-width:100%;max-height:100vh}}</style><{tag} controls playsinline src="data:{mime};base64,{data}"></{tag}>"#
                    )
                } else {
                    String::from_utf8_lossy(&bytes).into_owned()
                };
                let label = title.clone();
                let pane = cx.new(|_| LazyHtmlPreview::new());
                pane.update(cx, |preview, cx| preview.open_html(title, html, window, cx));
                self.mount_viewer(
                    label,
                    pane.clone(),
                    LazyHtmlPreview::is_open,
                    Some(pane),
                    cx,
                );
            }
            ArtifactKind::Diff => {
                let (raw, _) = decode_bounded_utf8(&bytes, MAX_LOCAL_PREVIEW_BYTES);
                let parsed = parse_unified_diff(&raw, Some(title));
                self.custom_diff = (!parsed.files.is_empty()).then(|| Arc::new(parsed));
                if self.custom_diff.is_some() {
                    self.custom_diff_rev = self.custom_diff_rev.wrapping_add(1);
                }
                self.switch_right_dock(RightDockMode::Diff, cx);
                if self.custom_diff.is_some() {
                    self.sync_diff_pane(cx);
                } else {
                    self.refresh_active_diff(cx);
                }
            }
            ArtifactKind::Image => {
                self.open_image_preview_from_bytes(title, display_path, &bytes, cx);
            }
            // Opened by `open_sheet`, which never loads the bytes here.
            ArtifactKind::Sheet => {}
            ArtifactKind::CodeText => {
                let (raw, byte_truncated, binary) =
                    decode_bounded_utf8_checked(&bytes, MAX_LOCAL_PREVIEW_BYTES);
                let (lines, truncated) =
                    collect_bounded_code_lines(&raw, byte_truncated, MAX_LOCAL_CODE_LINES);
                let (root, rel_path) = self.resolve_preview_root_and_rel(Path::new(display_path));
                self.mount_file(
                    LocalFilePreview::Code {
                        title,
                        machine_id,
                        root,
                        rel_path,
                        text: raw,
                        lines,
                        truncated,
                        binary,
                    },
                    cx,
                );
            }
        }
        cx.notify();
    }

    /// Requests a fresh mesh pairing ticket and rasterizes its QR code natively via `resvg`.
    pub fn request_pairing_qr(&mut self, cx: &mut Context<Self>) {
        self.request_invitation(beep_controller::PairingTarget::Phone, cx);
    }

    fn request_invitation(
        &mut self,
        target: beep_controller::PairingTarget,
        cx: &mut Context<Self>,
    ) {
        self.pairing_seq = self.pairing_seq.wrapping_add(1);
        let seq = self.pairing_seq;
        self.pairing_target = target;
        self.pairing_ticket = None;
        self.pairing_qr = None;
        cx.notify();
        let rx = self.controller.mint_pairing_ticket(target);
        cx.spawn(async move |weak, cx| {
            let Ok(outcome) = rx.await else {
                return;
            };
            let _ = weak.update(cx, |this, cx| {
                if this.pairing_seq != seq {
                    return;
                }
                match outcome {
                    Ok(ticket) => match qr_render_image(&ticket, PAIRING_QR_RASTER_PX, this.dark) {
                        Ok(image) => {
                            this.pairing_ticket = Some(ticket.clone());
                            this.pairing_qr = Some(image.clone());
                            if target == beep_controller::PairingTarget::Phone {
                                this.home_view.update(cx, |hv, cx| {
                                    hv.set_pairing(Some(image), Some(ticket), cx);
                                });
                            }
                        }
                        Err(err) => {
                            this.last_error = Some(format!("{err:#}"));
                        }
                    },
                    Err(err) => {
                        this.last_error = Some(format!("{err:#}"));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Flips between the dark and light Beep Linear palettes.
    pub fn toggle_theme(&mut self, cx: &mut Context<Self>) {
        self.set_dark_theme(!self.dark, cx);
    }

    /// Sets the active dark/light palette and refreshes theme-sensitive textures.
    pub fn set_dark_theme(&mut self, dark: bool, cx: &mut Context<Self>) {
        self.set_look(self.settings.skin, dark, cx);
    }

    pub fn set_look(&mut self, skin: Skin, dark: bool, cx: &mut Context<Self>) {
        if self.dark == dark && self.settings.skin == skin {
            return;
        }
        self.dark = dark;
        self.settings.dark_theme = dark;
        self.settings.skin = skin;
        skin.set_current();
        self.save_preferences(cx);
        apply_beep_theme(dark, cx);

        if let Some(ticket) = self.pairing_ticket.clone()
            && let Ok(image) = qr_render_image(&ticket, PAIRING_QR_RASTER_PX, dark)
        {
            self.pairing_qr = Some(image.clone());
            if self.pairing_target == beep_controller::PairingTarget::Phone {
                self.home_view.update(cx, |hv, cx| {
                    hv.set_pairing(Some(image), Some(ticket), cx);
                });
            }
        }
        cx.notify();
    }

    fn set_launch_at_login(&mut self, enabled: bool, cx: &mut Context<Self>) {
        if self.autostart.is_none() {
            self.autostart = Autostart::new().ok();
        }
        match &self.autostart {
            Some(auto) => match auto.set_enabled(enabled) {
                Ok(()) => {
                    self.settings.launch_at_login = enabled;
                }
                Err(err) => {
                    tracing::warn!("failed to toggle launch at login: {err:#}");
                    self.last_error = Some(format!("{err}"));
                }
            },
            None => {
                self.last_error =
                    Some("OS login autostart is unavailable in this environment.".to_owned());
            }
        }
        cx.notify();
    }

    /// The Credentials section while it shows. Leaving it drops what was typed.
    fn credential_settings(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyView> {
        if self.settings.active_section != SettingsSection::Credentials {
            self.credential_settings = None;
            return None;
        }
        let view = self.credential_settings.get_or_insert_with(|| {
            let controller = self.controller.clone();
            cx.new(|cx| CredentialSettings::new(controller, window, cx))
        });

        Some(view.clone().into())
    }

    /// The Usage section while it shows.
    fn settings_usage(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyView> {
        if self.settings.active_section != SettingsSection::Usage {
            self.settings_usage = None;
            return None;
        }
        let view = self.settings_usage.get_or_insert_with(|| {
            let controller = self.controller.clone();
            cx.new(|cx| crate::usage_view::UsagePageView::new(controller, window, cx))
        });

        Some(view.clone().into())
    }

    /// The Routines section while it shows.
    fn settings_routines(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyView> {
        if self.settings.active_section != SettingsSection::Routines {
            self.settings_routines = None;
            return None;
        }
        let view = self.settings_routines.get_or_insert_with(|| {
            let controller = self.controller.clone();
            let view = cx.new(|cx| ProjectRoutinesView::new(controller, None, cx));
            cx.subscribe_in(&view, window, |this, _, event: &PanelEvent, _, cx| {
                if let PanelEvent::OpenSession { machine, session } = event {
                    this.screen = this.settings_over;
                    this.select_session(machine.clone(), session.clone(), cx);
                }
            })
            .detach();
            view
        });

        Some(view.clone().into())
    }

    /// Opens a sheet that can ask to close, or to open something.
    fn project_menus(&self, cx: &mut Context<Self>) -> ProjectMenus {
        let workspace = cx.entity().downgrade();

        ProjectMenus {
            controller: self.controller.clone(),
            alone: self.project_scope.is_some(),
            run: Rc::new(move |id, action, window, cx| {
                let _ = workspace.update(cx, |this, cx| {
                    this.run_project_action(id, action, window, cx);
                });
            }),
        }
    }

    fn run_project_action(
        &mut self,
        id: &str,
        action: ProjectAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let projects = self.controller.projects_arc();
        let Some(project) = projects.iter().find(|project| project.id == id) else {
            return;
        };
        let controller = self.controller.clone();
        let name = project.name.clone();
        let label = project.label();

        match action {
            ProjectAction::TogglePin => {
                self.controller.toggle_project_pin(id.to_owned());
                cx.notify();
            }
            ProjectAction::NewWindow => {
                cx.emit(WorkspaceWindowEvent::Open(WindowTarget::Project(name)));
            }
            ProjectAction::OpenIn(editor) => {
                if let Some(folder) = project.local_path.clone() {
                    self.open_in_editor(editor, folder, cx);
                }
            }
            ProjectAction::OpenPage => {
                if let Some(Err(error)) = project.url.as_deref().map(open_external_url) {
                    self.last_error = Some(error.to_string());
                    cx.notify();
                }
            }
            ProjectAction::Rename => {
                let view = cx.new(|cx| RenameProject::new(controller, project, window, cx));
                self.open_dialog("Rename project".into(), view, window, cx);
            }
            ProjectAction::Remotes => {
                let view = cx.new(|cx| crate::remotes::Remotes::new(controller, name, window, cx));
                self.workspace_dialog = Some(WorkspaceDialog::Panel {
                    title: "Git remotes".into(),
                    view: view.into(),
                    width: PANEL_WIDTH_PX,
                });
                cx.notify();
            }
            ProjectAction::History => {
                let id = id.to_owned();
                let view =
                    cx.new(|cx| crate::git_history::HistoryView::new(controller, id, window, cx));
                self.workspace_dialog = Some(WorkspaceDialog::History(view));
                cx.notify();
            }
            ProjectAction::Actions => {
                let title = format!("Actions · {label}").into();
                let view = cx.new(|cx| {
                    crate::project_runs::ProjectRunsView::new(controller, name, window, cx)
                });
                self.open_panel(title, view, window, cx);
            }
            ProjectAction::SyncSettings => {
                let title = format!("Sync in {label}").into();
                let view = cx.new(|cx| {
                    crate::project_sheets::ProjectSyncSheet::new(controller, project, window, cx)
                });
                self.open_dialog(title, view, window, cx);
            }
            ProjectAction::Skills => {
                let title = format!("Skills in {label}").into();
                let view = cx.new(|_| ProjectSkillsView::new(controller, name));
                self.open_panel(title, view, window, cx);
            }
            ProjectAction::Harnesses => {
                let title = format!("Harnesses in {label}").into();
                let view = cx.new(|_| ProjectHarnesses::new(controller, project));
                self.open_dialog(title, view, window, cx);
            }
            ProjectAction::Routines => {
                let id = id.to_owned();
                let view = cx.new(|cx| ProjectRoutinesView::new(controller, Some(id), cx));
                self.open_panel("Routines".into(), view, window, cx);
            }
            ProjectAction::Remove => {
                let title = format!("Remove {label}?").into();
                let view = cx.new(|_| RemoveProject::new(controller, project));
                self.open_dialog(title, view, window, cx);
            }
        }
    }

    fn open_in_editor(&mut self, editor: Editor, folder: PathBuf, cx: &mut Context<Self>) {
        let opening = cx.background_spawn(async move { editors::open_in(editor, &folder) });
        cx.spawn(async move |weak, cx| {
            let Err(error) = opening.await else { return };
            let _ = weak.update(cx, |this, cx| {
                let name = editor.name();
                this.last_error = Some(format!(
                    "Could not open {name}: {error}. Try opening {name} directly."
                ));
                cx.notify();
            });
        })
        .detach();
    }

    /// Leaves the page of a project that is gone. A window that held only that project closes.
    fn leave_project(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.project_scope.as_deref() == Some(id) {
            window.remove_window();
            return;
        }
        if self.projects_view_selection.as_deref() == Some(id) {
            self.close_project_selection(window, cx);
        }
        if self.project_id.as_deref() == Some(id) {
            self.project_id = None;
        }
    }

    /// A panel as narrow as a dialog.
    fn open_dialog<V: Render + gpui_kit::EventEmitter<PanelEvent>>(
        &mut self,
        title: SharedString,
        view: Entity<V>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_panel(title, view, window, cx);
        if let Some(WorkspaceDialog::Panel { width, .. }) = &mut self.workspace_dialog {
            *width = FILE_DIALOG_WIDTH_PX;
        }
    }

    fn open_panel<V: Render + gpui_kit::EventEmitter<PanelEvent>>(
        &mut self,
        title: SharedString,
        view: Entity<V>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let asked = cx.subscribe_in(&view, window, |this, _, event, window, cx| {
            this.workspace_dialog = None;
            match event {
                PanelEvent::Close => {}
                PanelEvent::OpenSession { machine, session } => {
                    this.select_session(machine.clone(), session.clone(), cx);
                }
                PanelEvent::ProjectRemoved(id) => this.leave_project(id, window, cx),
                PanelEvent::ManageSkills => {
                    this.set_screen(MainScreen::Settings);
                    this.settings_section = SettingsSection::Skills;
                    this.settings.active_section = SettingsSection::Skills;
                }
            }
            cx.notify();
        });
        self.workspace_dialog_sub = Some(asked);
        self.workspace_dialog = Some(WorkspaceDialog::Panel {
            title,
            view: view.into(),
            width: PANEL_WIDTH_PX,
        });
        cx.notify();
    }

    fn apply_node_updates(&mut self, cx: &mut Context<Self>) {
        // Saved first: what this window did not change can be older than the file.
        self.save_preferences(cx);
        self.controller
            .set_node_updates(self.settings.node_auto_update, self.settings.developer);
        cx.notify();
    }

    /// The preferences as this window shows them.
    fn preferences(&self) -> DesktopPreferences {
        DesktopPreferences {
            dark: self.dark,
            notifications: self.settings.agent_notifications,
            forge_notifications: self.settings.forge_notifications,
            node_auto_update: Some(self.settings.node_auto_update),
            developer: Some(self.settings.developer),
            window_restoration: self.settings.window_restoration,
            push_to_talk: self.settings.push_to_talk,
            skin: self.settings.skin,
            hide_sidebar_in_chats: self.settings.hide_sidebar_in_chats,
            panel: self.settings.panel,
            save_folder: self
                .settings
                .save_folder_picked
                .then(|| self.settings.save_folder.clone())
                .flatten(),
            use_computer: Some(self.settings.use_computer),
        }
    }

    fn save_preferences(&mut self, cx: &mut Context<Self>) {
        let root = self.controller.paths().root();
        match self.preferences().save_over(&self.saved_preferences, root) {
            Ok(saved) => {
                self.show_preferences(saved);
                cx.emit(WorkspaceWindowEvent::Preferences);
            }
            Err(error) => {
                self.last_error = Some(format!("Could not save preferences: {error}"));
            }
        }
    }

    /// Takes the preferences another window saved.
    pub fn reload_preferences(&mut self, cx: &mut Context<Self>) {
        let saved = DesktopPreferences::load(self.controller.paths().root());
        self.show_preferences(saved);
        cx.notify();
    }

    fn show_preferences(&mut self, prefs: DesktopPreferences) {
        self.dark = prefs.dark;
        self.settings.dark_theme = prefs.dark;
        self.settings.agent_notifications = prefs.notifications;
        self.settings.forge_notifications = prefs.forge_notifications;
        self.settings.window_restoration = prefs.window_restoration;
        self.settings.node_auto_update = prefs.node_auto_update.unwrap_or(true);
        self.settings.developer = prefs.developer.unwrap_or(false);
        self.settings.push_to_talk = prefs.push_to_talk;
        self.settings.skin = prefs.skin;
        self.settings.hide_sidebar_in_chats = prefs.hide_sidebar_in_chats;
        self.settings.panel = prefs.panel;
        self.settings.save_folder_picked = prefs.save_folder.is_some();
        self.settings.save_folder = prefs.save_folder.or_else(dirs::download_dir);
        self.settings.use_computer = prefs.use_computer.unwrap_or(true);
        self.saved_preferences = self.preferences();
    }

    fn switch_session_tabs(&mut self, machine: &str, session: &str, cx: &mut Context<Self>) {
        if self.machine_id.as_deref() == Some(machine)
            && self.session_id.as_deref() == Some(session)
        {
            return;
        }
        self.remember_tabs();
        self.remote_file_seq = self.remote_file_seq.wrapping_add(1);
        self.pending_preview_image = None;
        self.pending_image_tab = None;
        let mut parked = Vec::new();
        for (slot, tabs, active) in [
            (
                DockSlot::Top,
                &mut self.top_dock_tabs,
                Some(self.right_dock),
            ),
            (
                DockSlot::Bottom,
                &mut self.bottom_dock_tabs,
                self.right_bottom_dock,
            ),
            (DockSlot::Below, &mut self.below_tabs, self.below_mode),
        ] {
            for (position, tab) in tabs.iter().enumerate() {
                if let DockTabKind::Document(id) = *tab {
                    parked.push(ParkedTab {
                        id,
                        slot,
                        position,
                        selected: active == Some(tab.to_dock_mode()),
                    });
                }
            }
            tabs.retain(|tab| !matches!(tab, DockTabKind::Document(_)));
        }
        if !parked.is_empty() {
            if let Some(key) = self.machine_id.take().zip(self.session_id.take()) {
                self.parked_tabs.insert(key, parked);
            }
            if self.top_dock_tabs.is_empty()
                && let Some(tab) = self.bottom_dock_tabs.pop()
            {
                self.top_dock_tabs.push(tab);
            }
            if matches!(self.right_dock, RightDockMode::Document(_)) {
                self.right_dock = self
                    .top_dock_tabs
                    .first()
                    .map_or(RightDockMode::Closed, |t| t.to_dock_mode());
            }
            for (mode, tabs) in [
                (&mut self.right_bottom_dock, &self.bottom_dock_tabs),
                (&mut self.below_mode, &self.below_tabs),
            ] {
                if mode.is_some_and(|m| !tabs.iter().any(|t| t.to_dock_mode() == m)) {
                    *mode = tabs.first().map(|t| t.to_dock_mode());
                }
            }
        }
        let key = (machine.to_owned(), session.to_owned());
        let restore = self.parked_tabs.remove(&key).unwrap_or_default();
        self.reopening = match restore.is_empty() {
            true => self.saved_tabs.of(&key).unwrap_or_default(),
            false => Vec::new(),
        };
        self.reopen_due = !self.reopening.is_empty();
        self.machine_id = Some(key.0);
        self.session_id = Some(key.1);
        for saved in restore {
            let tab = DockTabKind::Document(saved.id);
            let tabs = match saved.slot {
                DockSlot::Top => &mut self.top_dock_tabs,
                DockSlot::Bottom => &mut self.bottom_dock_tabs,
                DockSlot::Below => &mut self.below_tabs,
            };
            tabs.insert(saved.position.min(tabs.len()), tab);
            if saved.selected {
                self.set_dock_slot_mode(saved.slot, tab.to_dock_mode(), cx);
            }
        }
    }

    /// Keeps the file tabs of the session on screen for the next launch.
    fn remember_tabs(&mut self) {
        let Some(key) = self.machine_id.clone().zip(self.session_id.clone()) else {
            return;
        };
        // Those still to open are part of the session's tabs.
        let mut tabs = self.reopening.clone();
        for (slot, open, active) in [
            (DockSlot::Top, &self.top_dock_tabs, Some(self.right_dock)),
            (
                DockSlot::Bottom,
                &self.bottom_dock_tabs,
                self.right_bottom_dock,
            ),
            (DockSlot::Below, &self.below_tabs, self.below_mode),
        ] {
            for (position, tab) in open.iter().enumerate() {
                if let DockTabKind::Document(id) = tab
                    && let Some(path) = self.document_paths.get(id)
                {
                    tabs.push(SavedTab {
                        path: path.clone(),
                        slot,
                        position,
                        selected: active == Some(tab.to_dock_mode()),
                    });
                }
            }
        }

        if self.saved_tabs.keep(key, tabs) {
            self.saved_tabs.save(self.controller.paths().root());
        }
    }

    /// Opens the tabs the session had at the last launch, in their places and without taking
    /// the pane over.
    fn reopen_tabs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        for tab in self.reopening.clone() {
            self.preview_origin = RightDockMode::Files;
            self.open_artifact_path(&tab.path, false, window, cx);
        }
    }

    /// Whether `path` opens because the last launch had it open, not because it was asked for.
    fn is_reopening(&self, path: &Path) -> bool {
        self.reopening.iter().any(|tab| tab.path == path)
    }

    fn save_dock_layout(&self) {
        let layout = SavedDockLayout {
            sidebar_width_px: self.sidebar_width_px,
            right_dock_width_px: self.right_dock_width_px,
            right_bottom_height_px: self.right_bottom_height_px,
            top_tabs: self.top_dock_tabs.clone(),
            bottom_tabs: self.bottom_dock_tabs.clone(),
            below_tabs: self.below_tabs.clone(),
            below_height: self.below_height,
            folded: self.right_dock_dismissed,
        };
        layout.sanitized().save(self.controller.paths().root());
    }

    fn is_dock_mode_open(&self, mode: RightDockMode) -> bool {
        self.below_mode == Some(mode)
            || self.right_dock != RightDockMode::Closed
                && (self.right_dock == mode || self.right_bottom_dock == Some(mode))
    }

    fn has_dock_tab(&self, tab: DockTabKind) -> bool {
        self.slot_for_tab(tab).is_some()
    }

    fn slot_for_tab(&self, tab: DockTabKind) -> Option<DockSlot> {
        if self.below_tabs.contains(&tab) {
            Some(DockSlot::Below)
        } else if self.bottom_dock_tabs.contains(&tab) {
            Some(DockSlot::Bottom)
        } else if self.top_dock_tabs.contains(&tab) {
            Some(DockSlot::Top)
        } else {
            None
        }
    }

    fn slot_for_preview(&self) -> DockSlot {
        let origin_tab = match self.preview_origin {
            RightDockMode::Artifacts => DockTabKind::Artifacts,
            _ => DockTabKind::Files,
        };
        if self.below_tabs.contains(&origin_tab) {
            DockSlot::Below
        } else if self.bottom_dock_tabs.contains(&origin_tab) {
            DockSlot::Bottom
        } else {
            DockSlot::Top
        }
    }

    fn restore_default_open_dock(&mut self, cx: &mut Context<Self>) {
        if self.top_dock_tabs.is_empty() {
            if let Some(mode) = self.below_mode {
                self.hydrate_dock_mode(mode, cx);
            }
            return;
        }
        let top_mode = if self.top_dock_tabs.contains(&DockTabKind::Files) {
            RightDockMode::Files
        } else {
            self.top_dock_tabs
                .first()
                .map_or(RightDockMode::Files, |tab| tab.to_dock_mode())
        };
        self.set_dock_slot_mode(DockSlot::Top, top_mode, cx);
        self.hydrate_dock_mode(top_mode, cx);
        if let Some(bottom_mode) = self.right_bottom_dock {
            self.hydrate_dock_mode(bottom_mode, cx);
        }
    }

    fn hydrate_dock_mode(&mut self, mode: RightDockMode, cx: &mut Context<Self>) {
        match mode {
            RightDockMode::Files if !self.file_tree.read(cx).is_open() => {
                self.sync_files_dock_for_active_root(true, cx);
            }
            RightDockMode::Diff => {
                self.sync_diff_pane(cx);
                if self.custom_diff.is_none() && self.controller.open_diff_arc().is_none() {
                    self.refresh_active_diff(cx);
                }
            }
            RightDockMode::Devices if !self.device_pane.read(cx).is_open() => {
                let items: Vec<DevicePaneItem> = self
                    .controller
                    .devices()
                    .into_iter()
                    .map(DevicePaneItem::from)
                    .collect();
                self.device_pane.update(cx, |pane, cx| {
                    pane.set_devices(items, cx);
                    pane.open(cx);
                });
                self.controller.refresh_devices();
            }
            RightDockMode::Terminal if !self.terminal.read(cx).is_open() => {
                let cwd = self.active_session_cwd();
                self.terminal.update(cx, |term, cx| term.open(cwd, cx));
            }
            _ => {}
        }
    }

    fn close_unmounted_dock_mode(&mut self, previous: RightDockMode, cx: &mut Context<Self>) {
        if previous == RightDockMode::Closed || self.is_dock_mode_open(previous) {
            return;
        }
        match previous {
            RightDockMode::Files => {
                self.file_tree.update(cx, |pane, cx| pane.close(cx));
            }
            RightDockMode::Devices => {
                self.device_pane.update(cx, |pane, cx| pane.close(cx));
            }
            RightDockMode::HtmlPreview => {
                self.preview.update(cx, |preview, cx| preview.close(cx));
            }
            RightDockMode::PdfPreview => {}
            RightDockMode::Model3dPreview => {}
            RightDockMode::SvgPreview => {}
            RightDockMode::FilePreview => {}
            RightDockMode::Document(_)
            | RightDockMode::Closed
            | RightDockMode::Diff
            | RightDockMode::Artifacts
            | RightDockMode::Subagents
            | RightDockMode::Terminal => {}
        }
    }

    fn set_dock_slot_mode(&mut self, slot: DockSlot, next: RightDockMode, cx: &mut Context<Self>) {
        let prev_top = self.right_dock;
        let prev_bottom = self.right_bottom_dock;

        match slot {
            DockSlot::Below => {
                let prev = self.below_mode;
                if next == RightDockMode::Closed {
                    self.collapsed_below = prev;
                }
                self.below_mode = (next != RightDockMode::Closed).then_some(next);
                if let Some(old) = prev {
                    self.close_unmounted_dock_mode(old, cx);
                }
                self.hydrate_dock_mode(next, cx);
                cx.notify();
                return;
            }
            DockSlot::Top => {
                self.right_dock = next;
                if next != RightDockMode::Closed && self.right_bottom_dock == Some(next) {
                    self.right_bottom_dock = self
                        .bottom_dock_tabs
                        .iter()
                        .copied()
                        .map(DockTabKind::to_dock_mode)
                        .find(|m| *m != next);
                }
            }
            DockSlot::Bottom => {
                if next == RightDockMode::Closed || self.bottom_dock_tabs.is_empty() {
                    self.right_bottom_dock = None;
                } else {
                    if self.right_dock == RightDockMode::Closed || self.right_dock == next {
                        let fallback_top = self
                            .top_dock_tabs
                            .iter()
                            .copied()
                            .map(DockTabKind::to_dock_mode)
                            .find(|m| *m != next)
                            .unwrap_or(RightDockMode::Files);
                        self.right_dock = fallback_top;
                        self.hydrate_dock_mode(fallback_top, cx);
                    }
                    self.right_bottom_dock = Some(next);
                }
            }
        }

        if self.right_dock != RightDockMode::Closed
            && !self.bottom_dock_tabs.is_empty()
            && self.right_bottom_dock.is_none()
        {
            let fallback_bottom = self.bottom_dock_tabs[0].to_dock_mode();
            self.right_bottom_dock = Some(fallback_bottom);
            self.hydrate_dock_mode(fallback_bottom, cx);
        }

        self.close_unmounted_dock_mode(prev_top, cx);
        if let Some(prev_b) = prev_bottom {
            self.close_unmounted_dock_mode(prev_b, cx);
        }

        if self.right_dock == RightDockMode::Closed {
            self.right_dock_zoomed = false;
        }

        if self.is_dock_mode_open(RightDockMode::Diff) {
            self.sync_diff_pane(cx);
        }
    }

    fn switch_right_dock(&mut self, next: RightDockMode, cx: &mut Context<Self>) {
        if next == RightDockMode::Closed {
            self.set_dock_slot_mode(DockSlot::Top, RightDockMode::Closed, cx);
            return;
        }
        let target_slot = if next.is_preview() {
            self.slot_for_preview()
        } else if let Some(tab) = DockTabKind::from_dock_mode(next, self.preview_origin) {
            self.slot_for_tab(tab).unwrap_or(DockSlot::Top)
        } else {
            DockSlot::Top
        };
        self.set_dock_slot_mode(target_slot, next, cx);
    }

    fn close_dock_mode(&mut self, mode: RightDockMode, cx: &mut Context<Self>) {
        let is_transient = matches!(mode, RightDockMode::Terminal | RightDockMode::Devices);
        if self.below_mode == Some(mode) {
            if is_transient {
                self.below_tabs.retain(|tab| tab.to_dock_mode() != mode);
            }
            self.below_mode = self
                .below_tabs
                .iter()
                .map(|tab| tab.to_dock_mode())
                .find(|m| *m != mode);
            self.close_unmounted_dock_mode(mode, cx);
            self.save_dock_layout();
            cx.notify();
            return;
        }
        if self.right_bottom_dock == Some(mode) {
            if is_transient {
                let target_tab = if mode == RightDockMode::Terminal {
                    DockTabKind::Terminal
                } else {
                    DockTabKind::Devices
                };
                self.bottom_dock_tabs.retain(|t| *t != target_tab);
                self.save_dock_layout();
            }
            let next_bottom = self
                .bottom_dock_tabs
                .iter()
                .copied()
                .map(DockTabKind::to_dock_mode)
                .find(|m| *m != mode);
            self.right_bottom_dock = next_bottom;
            self.close_unmounted_dock_mode(mode, cx);
            if let Some(next_b) = next_bottom {
                self.hydrate_dock_mode(next_b, cx);
            }
            cx.notify();
            return;
        }

        if self.right_dock == mode {
            if is_transient {
                let target_tab = if mode == RightDockMode::Terminal {
                    DockTabKind::Terminal
                } else {
                    DockTabKind::Devices
                };
                self.top_dock_tabs.retain(|t| *t != target_tab);
                self.save_dock_layout();
            }
            if !self.bottom_dock_tabs.is_empty() && !self.top_dock_tabs.is_empty() {
                let fallback_top = self.top_dock_tabs[0].to_dock_mode();
                if fallback_top != mode {
                    self.set_dock_slot_mode(DockSlot::Top, fallback_top, cx);
                    self.hydrate_dock_mode(fallback_top, cx);
                    cx.notify();
                    return;
                }
            }
            self.close_right_dock(cx);
        }
    }

    fn close_preview_slot_if_matching(
        &mut self,
        preview_mode: RightDockMode,
        cx: &mut Context<Self>,
    ) {
        if self.right_bottom_dock == Some(preview_mode) {
            self.right_bottom_dock = self
                .bottom_dock_tabs
                .first()
                .copied()
                .map(DockTabKind::to_dock_mode);
            if let Some(mode) = self.right_bottom_dock {
                self.hydrate_dock_mode(mode, cx);
            }
            cx.notify();
        } else if self.right_dock == preview_mode {
            self.right_dock = RightDockMode::Closed;
            self.right_dock_zoomed = false;
            cx.notify();
        }
    }

    fn promote_lower_dock(&mut self) {
        self.top_dock_tabs = std::mem::take(&mut self.bottom_dock_tabs);
        self.right_dock = self
            .right_bottom_dock
            .take()
            .or_else(|| self.top_dock_tabs.first().map(|tab| tab.to_dock_mode()))
            .unwrap_or(RightDockMode::Closed);
        self.right_dock_zoomed = false;
    }

    /// Moves the whole session panel to `panel`, folded if it was.
    fn set_panel_dock(&mut self, panel: PanelDock, cx: &mut Context<Self>) {
        self.settings.panel = panel;
        self.save_preferences(cx);
        match panel {
            PanelDock::Bottom
                if !self.top_dock_tabs.is_empty() || !self.bottom_dock_tabs.is_empty() =>
            {
                let folded = self.right_dock == RightDockMode::Closed;
                self.move_dock(DockSlot::Top, cx);
                if folded {
                    self.below_mode = None;
                }
            }
            PanelDock::Right if !self.below_tabs.is_empty() => {
                let folded = self.below_mode.is_none();
                self.move_dock(DockSlot::Below, cx);
                if folded {
                    self.right_dock = RightDockMode::Closed;
                    self.right_dock_dismissed = true;
                }
            }
            PanelDock::Bottom | PanelDock::Right => {}
        }
        self.save_dock_layout();
        cx.notify();
    }

    /// The tabs a new one joins when it has no place yet.
    fn new_tab_slot(&mut self) -> &mut Vec<DockTabKind> {
        match self.settings.panel {
            PanelDock::Right if !self.top_dock_tabs.is_empty() => &mut self.top_dock_tabs,
            PanelDock::Right | PanelDock::Bottom => &mut self.below_tabs,
        }
    }

    fn move_dock(&mut self, from: DockSlot, cx: &mut Context<Self>) {
        let old = [
            Some(self.right_dock),
            self.right_bottom_dock,
            self.below_mode,
        ];
        match from {
            DockSlot::Top => {
                self.top_dock_tabs.append(&mut self.bottom_dock_tabs);
                self.top_dock_tabs.append(&mut self.below_tabs);
                self.below_tabs = std::mem::take(&mut self.top_dock_tabs);
                self.below_mode = Some(self.right_dock);
                self.right_dock = RightDockMode::Closed;
                self.right_bottom_dock = None;
            }
            DockSlot::Bottom => {
                self.below_tabs.append(&mut self.bottom_dock_tabs);
                self.below_mode = self.right_bottom_dock.take();
            }
            DockSlot::Below => {
                self.top_dock_tabs.append(&mut self.below_tabs);
                self.right_dock = self.below_mode.take().unwrap_or(self.right_dock);
                self.unfold_right_dock();
            }
        }
        for parked in self.parked_tabs.values_mut().flatten() {
            if from == DockSlot::Top || parked.slot == from {
                parked.slot = if from == DockSlot::Below {
                    DockSlot::Top
                } else {
                    DockSlot::Below
                };
            }
        }
        self.right_dock_zoomed = false;
        for mode in old.into_iter().flatten() {
            self.close_unmounted_dock_mode(mode, cx);
        }
        self.save_dock_layout();
        cx.notify();
    }

    fn drop_dock_tab(
        &mut self,
        drag: DraggedDockTab,
        target_slot: DockSlot,
        before_tab: Option<DockTabKind>,
        cx: &mut Context<Self>,
    ) {
        let prev_top = self.right_dock;
        let prev_bottom = self.right_bottom_dock;
        if self.slot_for_tab(drag.tab) != Some(drag.from) {
            return;
        }
        if target_slot == DockSlot::Below || drag.from == DockSlot::Below {
            let tab = drag.tab;
            if before_tab == Some(tab) {
                return;
            }
            let previous = self.below_mode;
            self.top_dock_tabs.retain(|t| *t != tab);
            self.bottom_dock_tabs.retain(|t| *t != tab);
            self.below_tabs.retain(|t| *t != tab);
            let mode = tab.to_dock_mode();
            if drag.from == DockSlot::Top && self.top_dock_tabs.is_empty() {
                self.promote_lower_dock();
            } else if self.right_dock == mode {
                self.right_dock = self.top_dock_tabs[0].to_dock_mode();
            }
            if self.right_bottom_dock == Some(mode) {
                self.right_bottom_dock = self.bottom_dock_tabs.first().map(|t| t.to_dock_mode());
            }
            if self.below_mode == Some(mode) {
                self.below_mode = self.below_tabs.first().map(|t| t.to_dock_mode());
            }
            let list = match target_slot {
                DockSlot::Top => &mut self.top_dock_tabs,
                DockSlot::Bottom => &mut self.bottom_dock_tabs,
                DockSlot::Below => &mut self.below_tabs,
            };
            let index = before_tab
                .and_then(|before| list.iter().position(|t| *t == before))
                .unwrap_or(list.len());
            list.insert(index, tab);
            self.set_dock_slot_mode(target_slot, mode, cx);
            for active in [
                Some(self.right_dock),
                self.right_bottom_dock,
                self.below_mode,
            ]
            .into_iter()
            .flatten()
            {
                self.hydrate_dock_mode(active, cx);
            }
            if let Some(old) = previous {
                self.close_unmounted_dock_mode(old, cx);
            }
            self.save_dock_layout();
            self.remember_tabs();
            cx.notify();
            return;
        }
        let changed = apply_dock_tab_drop(
            &mut self.top_dock_tabs,
            &mut self.bottom_dock_tabs,
            &mut self.right_dock,
            &mut self.right_bottom_dock,
            self.preview_origin,
            drag,
            target_slot,
            before_tab,
        );
        self.hydrate_dock_mode(self.right_dock, cx);
        if let Some(bottom_mode) = self.right_bottom_dock {
            self.hydrate_dock_mode(bottom_mode, cx);
        }
        self.close_unmounted_dock_mode(prev_top, cx);
        if let Some(prev_b) = prev_bottom {
            self.close_unmounted_dock_mode(prev_b, cx);
        }
        if changed {
            self.save_dock_layout();
            self.remember_tabs();
        }
        cx.notify();
    }

    fn split_active_top_tab_down(&mut self, cx: &mut Context<Self>) {
        let prev_top = self.right_dock;
        let prev_bottom = self.right_bottom_dock;
        if split_tab_to_bottom_slot(
            &mut self.top_dock_tabs,
            &mut self.bottom_dock_tabs,
            &mut self.right_dock,
            &mut self.right_bottom_dock,
            self.preview_origin,
        ) {
            self.hydrate_dock_mode(self.right_dock, cx);
            if let Some(bottom_mode) = self.right_bottom_dock {
                self.hydrate_dock_mode(bottom_mode, cx);
            }
            self.close_unmounted_dock_mode(prev_top, cx);
            if let Some(prev_b) = prev_bottom {
                self.close_unmounted_dock_mode(prev_b, cx);
            }
            self.save_dock_layout();
            cx.notify();
        }
    }

    fn merge_bottom_dock_up(&mut self, activate_bottom: bool, cx: &mut Context<Self>) {
        let prev_top = self.right_dock;
        let prev_bottom = self.right_bottom_dock;
        if merge_bottom_slot_into_top(
            &mut self.top_dock_tabs,
            &mut self.bottom_dock_tabs,
            &mut self.right_dock,
            &mut self.right_bottom_dock,
            activate_bottom,
        ) {
            self.hydrate_dock_mode(self.right_dock, cx);
            self.close_unmounted_dock_mode(prev_top, cx);
            if let Some(prev_b) = prev_bottom {
                self.close_unmounted_dock_mode(prev_b, cx);
            }
            self.save_dock_layout();
            cx.notify();
        }
    }

    fn begin_or_reset_pane_resize(
        &mut self,
        axis: ResizeAxis,
        event: &MouseDownEvent,
        cx: &mut Context<Self>,
    ) {
        if event.click_count >= 2 {
            self.active_resize = None;
            match axis {
                ResizeAxis::BelowSplit => self.below_height = default_pane_size(axis),
                ResizeAxis::ArtifactList => self.artifact_height = default_pane_size(axis),
                ResizeAxis::Sidebar => self.sidebar_width_px = default_pane_size(axis),
                ResizeAxis::RightDock => self.right_dock_width_px = default_pane_size(axis),
                ResizeAxis::RightBottomSplit => {
                    self.right_bottom_height_px = default_pane_size(axis);
                }
            }
            self.save_dock_layout();
            cx.notify();
            return;
        }

        let start_size = match axis {
            ResizeAxis::BelowSplit => self.below_height,
            ResizeAxis::ArtifactList => self.artifact_height,
            ResizeAxis::Sidebar => clamp_sidebar_width(self.sidebar_width_px),
            ResizeAxis::RightDock => self.right_dock_width_px.max(RIGHT_DOCK_MIN_WIDTH_PX),
            ResizeAxis::RightBottomSplit => {
                self.right_bottom_height_px.max(RIGHT_BOTTOM_MIN_HEIGHT_PX)
            }
        };
        self.active_resize = Some(ActivePaneResize {
            axis,
            start_x: f32::from(event.position.x),
            start_y: f32::from(event.position.y),
            start_size,
        });
        cx.notify();
    }

    fn handle_root_mouse_move(
        &mut self,
        event: &MouseMoveEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(active) = self.active_resize else {
            return;
        };
        if !event.dragging() || event.pressed_button != Some(MouseButton::Left) {
            self.active_resize = None;
            self.save_dock_layout();
            cx.notify();
            return;
        }

        let viewport = window.viewport_size();
        let next_size = compute_resized_pane_size(
            active,
            f32::from(event.position.x),
            f32::from(event.position.y),
            f32::from(viewport.width),
            f32::from(viewport.height),
        );
        let changed = match active.axis {
            ResizeAxis::ArtifactList => {
                let moved = (self.artifact_height - next_size).abs() > 0.25;
                self.artifact_height = next_size;
                moved
            }
            ResizeAxis::Sidebar => {
                let moved = (self.sidebar_width_px - next_size).abs() > 0.25;
                self.sidebar_width_px = next_size;
                moved
            }
            ResizeAxis::RightDock => {
                let moved = (self.right_dock_width_px - next_size).abs() > 0.25;
                self.right_dock_width_px = next_size;
                moved
            }
            ResizeAxis::BelowSplit => {
                let moved = (self.below_height - next_size).abs() > 0.25;
                self.below_height = next_size;
                moved
            }
            ResizeAxis::RightBottomSplit => {
                let moved = (self.right_bottom_height_px - next_size).abs() > 0.25;
                self.right_bottom_height_px = next_size;
                moved
            }
        };
        if changed {
            cx.notify();
        }
    }

    fn handle_root_mouse_up(
        &mut self,
        _event: &MouseUpEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.active_resize.take().is_some() {
            self.save_dock_layout();
            cx.notify();
        }
    }

    fn active_workspace_root(&self) -> PathBuf {
        if let Some(dir) = self.active_session_cwd() {
            return dir;
        }
        if !self.new_session_mode
            && let Some(detail) = self.controller.open_session_arc()
            && let Some(root) = active_session_root(&detail)
        {
            return root;
        }
        if let Some(proj_path) = project_cwd(&self.controller, self.project_id.as_deref()) {
            return proj_path;
        }
        self.controller.paths().root().to_path_buf()
    }

    fn latest_existing_session_artifact(&self) -> Option<PathBuf> {
        let detail = self.controller.open_session_arc()?;
        let active_root = active_session_root(&detail).or_else(|| self.active_session_cwd());
        let session_cwd = detail.row.cwd.clone().or_else(|| self.active_session_cwd());
        let is_remote = self.is_remote_machine(&detail.row.machine_id);
        for entry in detail.entries.iter().rev() {
            for candidate in extract_artifact_links(&entry.markdown) {
                let resolved = resolve_session_relative_path(
                    &candidate,
                    active_root.as_deref(),
                    session_cwd.as_deref(),
                );
                if resolved.is_file() || is_remote {
                    return Some(resolved);
                }
            }
        }
        None
    }

    fn dispatch_device_action(
        &mut self,
        device_id: &str,
        action: DeviceAction,
        cx: &mut Context<Self>,
    ) {
        let machine_id = self
            .device_pane
            .read(cx)
            .devices()
            .iter()
            .find(|d| d.id == device_id)
            .map(|d| d.machine_id.clone())
            .or_else(|| {
                self.controller
                    .devices()
                    .into_iter()
                    .find(|d| d.id == device_id)
                    .map(|d| d.machine_id)
            });

        let Some(machine_id) = machine_id else {
            self.device_pane.update(cx, |pane, cx| {
                pane.set_status_note(Some("Selected device is no longer available.".into()), cx);
            });
            return;
        };

        self.controller
            .run_device_action(machine_id, device_id.to_owned(), action);
    }

    fn active_session_cwd(&self) -> Option<PathBuf> {
        if !self.new_session_mode
            && let Some(detail) = self.controller.open_session_arc()
            && let Some(cwd) = active_session_root(&detail)
            && cwd.exists()
        {
            return Some(cwd);
        }
        project_cwd(&self.controller, self.project_id.as_deref()).filter(|p| p.exists())
    }

    fn active_diff_target(&self) -> Option<(String, String, PathBuf)> {
        if !self.new_session_mode {
            if let Some(detail) = self.controller.open_session_arc()
                && let Some(root) = session_diff_root(&detail)
            {
                return Some((detail.row.machine_id.clone(), detail.row.id.clone(), root));
            }
            if let (Some(machine_id), Some(session_id)) =
                (self.machine_id.as_deref(), self.session_id.as_deref())
                && let Some((mid, sid, cwd)) = self
                    .controller
                    .sessions_arc()
                    .iter()
                    .find(|s| s.machine_id == machine_id && s.id == session_id)
                    .and_then(|row| {
                        row.cwd
                            .as_ref()
                            .map(|cwd| (row.machine_id.clone(), row.id.clone(), cwd.clone()))
                    })
            {
                return Some((mid, sid, cwd));
            }
        }
        let cwd =
            project_cwd(&self.controller, self.project_id.as_deref()).filter(|p| p.exists())?;
        let local_machine_id = self
            .controller
            .machines_arc()
            .iter()
            .find(|m| m.is_local)
            .map(|m| m.id.clone())
            .unwrap_or_default();
        Some((local_machine_id, String::new(), cwd))
    }

    fn refresh_active_diff(&mut self, cx: &mut Context<Self>) {
        self.custom_diff = None;
        if let Some((machine_id, session_id, cwd)) = self.active_diff_target() {
            self.controller
                .refresh_session_diff(machine_id, session_id, cwd, self.diff_scope);
        }
        self.sync_diff_pane(cx);
        cx.notify();
    }

    fn sync_diff_pane(&mut self, cx: &mut Context<Self>) {
        let open_session = self.controller.open_session_arc();
        let active_detail = (!self.new_session_mode)
            .then_some(open_session.as_deref())
            .flatten();
        let (diff, rev, loading) = match &self.custom_diff {
            Some(custom) => (
                Some(Arc::clone(custom)),
                (1_u64 << 63) | self.custom_diff_rev,
                false,
            ),
            None => (
                self.controller.open_diff_arc(),
                self.controller.diff_revision(),
                self.controller.is_diff_loading(),
            ),
        };
        let projects = self.controller.projects_arc();
        let project_path = self
            .project_id
            .as_deref()
            .and_then(|pid| projects.iter().find(|p| p.id == pid))
            .and_then(|p| p.local_path.as_deref());
        let fallback_branch =
            compute_active_branch_label(active_detail, diff.as_deref(), project_path)
                .map(Cow::into_owned);
        let scope = self.diff_scope;
        self.diff_pane.update(cx, |pane, cx| {
            pane.set_review_target(
                active_detail.map(|detail| (detail.row.machine_id.clone(), detail.row.id.clone())),
                cx,
            );
            pane.sync(diff, rev, loading, scope, fallback_branch, cx);
        });
    }

    fn handle_openui_action(&mut self, action: OpenUiAction, cx: &mut Context<Self>) {
        let prompt = if action.prompt.trim().is_empty() {
            action.label
        } else {
            action.prompt
        };
        if let (Some(machine_id), Some(session_id)) =
            (self.machine_id.clone(), self.session_id.clone())
            && !self.new_session_mode
        {
            self.controller.send_prompt(SendPromptRequest {
                machine_id,
                session_id,
                text: prompt,
                images: Vec::new(),
            });
            self.chat_pin_next_transcript = true;
            self.pin_chat_scroll_to_bottom();
            cx.notify();
        }
    }

    fn ensure_dock_host_screen(&mut self, cx: &mut Context<Self>) {
        if !matches!(self.screen, MainScreen::Session | MainScreen::Timeline) {
            self.sync_current_nav_substate(cx);
            self.set_screen(MainScreen::Session);
            self.record_current_nav(cx);
        }
    }

    fn navigate_to_projects_index(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.project_rail_filter_input
            .update(cx, |state, cx| state.clean(window, cx));
        if self.screen == MainScreen::Projects {
            self.close_project_selection(window, cx);
        } else {
            self.navigate(MainScreen::Projects, cx);
        }
    }

    fn close_project_selection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.project_scope.is_some() {
            return;
        }
        self.sync_current_nav_substate(cx);
        self.projects_view_selection = None;
        self.project_tab = ProjectTab::Overview;
        self.project_rail_filter_input
            .update(cx, |state, cx| state.clean(window, cx));
        self.record_current_nav(cx);
        cx.notify();
    }

    fn is_any_overlay_open(&self, cx: &gpui_kit::App) -> bool {
        self.shortcuts_sheet.read(cx).is_open()
            || self.palette_modal.read(cx).is_open()
            || self.file_context_menu.is_some()
            || self.workspace_dialog.is_some()
    }

    fn close_overlays(&mut self, cx: &mut Context<Self>) {
        self.set_top_bar_popover(None, cx);
        self.worktree_menu_open = false;
        self.file_context_menu = None;
        self.workspace_dialog = None;
        self.workspace_dialog_sub = None;
        if self.shortcuts_sheet.read(cx).is_open() {
            self.shortcuts_sheet.update(cx, |sheet, cx| sheet.close(cx));
        }
        if self.palette_modal.read(cx).is_open() {
            self.palette_modal
                .update(cx, |palette, cx| palette.close(cx));
        }
    }

    fn snapshot_nav_entry(&self, cx: &gpui_kit::App) -> NavEntry {
        match self.screen {
            MainScreen::Home => NavEntry::Home(self.home_view.read(cx).active_tab()),
            MainScreen::Terminals => NavEntry::Terminals,
            MainScreen::Timeline => NavEntry::Timeline,
            MainScreen::Projects => NavEntry::Projects {
                project_id: self.projects_view_selection.clone(),
                tab: self.project_tab,
            },
            MainScreen::Machines => NavEntry::Machines {
                machine_id: self.selected_machine_id.clone(),
            },
            MainScreen::Settings => NavEntry::Settings(self.settings_section),
            MainScreen::Session => {
                if !self.new_session_mode
                    && let (Some(machine_id), Some(session_id)) =
                        (self.machine_id.clone(), self.session_id.clone())
                {
                    NavEntry::Session {
                        machine_id,
                        session_id,
                    }
                } else {
                    NavEntry::NewSession {
                        project_id: self.project_id.clone(),
                    }
                }
            }
        }
    }

    fn sync_current_nav_substate(&mut self, cx: &gpui_kit::App) {
        if self.applying_nav_history || self.nav_history.is_empty() {
            return;
        }
        let idx = self.nav_history_idx.min(self.nav_history.len() - 1);
        let current = self.snapshot_nav_entry(cx);
        let same_slot = match (&self.nav_history[idx], &current) {
            (NavEntry::Home(_), NavEntry::Home(_))
            | (NavEntry::Settings(_), NavEntry::Settings(_)) => true,
            (
                NavEntry::Projects {
                    project_id: left_pid,
                    ..
                },
                NavEntry::Projects {
                    project_id: right_pid,
                    ..
                },
            ) => left_pid == right_pid,
            _ => false,
        };
        if same_slot {
            self.nav_history[idx] = current;
        }
    }

    fn record_current_nav(&mut self, cx: &gpui_kit::App) {
        if self.applying_nav_history {
            return;
        }
        let entry = self.snapshot_nav_entry(cx);
        push_nav_history(&mut self.nav_history, &mut self.nav_history_idx, entry);
    }

    /// Steps backward in `nav_history` (`Cmd+[` / `Ctrl+[` / `Alt+Left`).
    pub fn history_back(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.sync_current_nav_substate(cx);
        let Some(target) =
            step_nav_history_back(&self.nav_history, &mut self.nav_history_idx).cloned()
        else {
            return false;
        };
        self.apply_nav_entry(target, window, cx);
        true
    }

    /// Alias for [`Self::history_back`].
    pub fn nav_back(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.history_back(window, cx)
    }

    /// Steps forward in `nav_history` (`Cmd+]` / `Ctrl+]` / `Alt+Right`).
    pub fn history_forward(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.sync_current_nav_substate(cx);
        let Some(target) =
            step_nav_history_forward(&self.nav_history, &mut self.nav_history_idx).cloned()
        else {
            return false;
        };
        self.apply_nav_entry(target, window, cx);
        true
    }

    /// Alias for [`Self::history_forward`].
    pub fn nav_forward(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.history_forward(window, cx)
    }

    /// Steps back via `nav_history` when a distinct prior entry exists, or moves to `fallback`
    /// while preserving the current entry ahead of `nav_history_idx` so `Cmd+]` returns to it.
    fn step_back_retaining_forward(
        &mut self,
        fallback: NavEntry,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.sync_current_nav_substate(cx);
        let current = self.snapshot_nav_entry(cx);
        if !self.nav_history.is_empty() {
            let clamped = self.nav_history_idx.min(self.nav_history.len() - 1);
            if clamped > 0 && self.nav_history[clamped - 1] != current {
                return self.nav_back(window, cx);
            }
        }

        if current == fallback {
            return false;
        }

        prepend_nav_history_parent(
            &mut self.nav_history,
            &mut self.nav_history_idx,
            current,
            fallback.clone(),
        );
        self.apply_nav_entry(fallback, window, cx);
        true
    }

    fn apply_nav_entry(&mut self, entry: NavEntry, window: &mut Window, cx: &mut Context<Self>) {
        self.applying_nav_history = true;
        match entry {
            NavEntry::Home(tab) => {
                self.home_view.update(cx, |hv, cx| hv.set_tab(tab, cx));
                self.navigate(MainScreen::Home, cx);
                self.focus_handle.focus(window, cx);
            }
            NavEntry::Terminals => {
                self.open_terminals_view(window, cx);
            }
            NavEntry::Timeline => {
                self.navigate(MainScreen::Timeline, cx);
                self.focus_handle.focus(window, cx);
            }
            NavEntry::Projects {
                project_id: Some(pid),
                tab,
            } => {
                self.open_project_tab_view(pid, tab, cx);
                self.focus_handle.focus(window, cx);
            }
            NavEntry::Projects {
                project_id: None, ..
            } => {
                self.navigate(MainScreen::Projects, cx);
                self.focus_handle.focus(window, cx);
            }
            NavEntry::Machines {
                machine_id: Some(mid),
            } => {
                self.open_machine_view(mid, cx);
                self.focus_handle.focus(window, cx);
            }
            NavEntry::Machines { machine_id: None } => {
                self.selected_machine_id = None;
                self.navigate(MainScreen::Machines, cx);
                self.focus_handle.focus(window, cx);
            }
            NavEntry::Settings(section) => {
                self.open_settings_section(section, cx);
                self.focus_handle.focus(window, cx);
            }
            NavEntry::Session {
                machine_id,
                session_id,
            } => {
                self.select_session(machine_id, session_id, cx);
                self.focus_chat_composer(window, cx);
            }
            NavEntry::NewSession { project_id } => {
                self.enter_new_session_mode(project_id, cx);
                self.focus_chat_composer(window, cx);
            }
        }
        self.applying_nav_history = false;
    }

    fn focus_chat_composer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.right_dock_zoomed {
            self.right_dock_zoomed = false;
            cx.notify();
        }
        self.composer
            .update(cx, |composer, cx| composer.focus_input(window, cx));
    }

    /// Toggles full-width Right Dock zoom (`Shift+Esc`), or focuses the terminal on `Terminals`.
    pub fn toggle_zoom_pane(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.screen == MainScreen::Terminals {
            if self.terminal.read(cx).is_open() {
                self.active_terminal()
                    .update(cx, |term, cx| term.focus(window, cx));
            } else {
                self.open_local_terminal(window, cx);
            }
            return;
        }

        let on_session_or_split = self.screen == MainScreen::Session
            || (self.screen == MainScreen::Timeline
                && self.timeline_state.split != TimelineSplit::None);
        if !on_session_or_split {
            return;
        }

        let (should_open_files, next_zoomed) =
            toggle_right_dock_zoom(self.right_dock_open(), self.right_dock_zoomed);
        if should_open_files {
            self.open_files_dock(cx);
        }
        self.right_dock_zoomed = next_zoomed;
        if next_zoomed {
            self.focus_handle.focus(window, cx);
        } else if self.screen == MainScreen::Session {
            self.focus_chat_composer(window, cx);
        }
        cx.notify();
    }

    /// Updates `ui_zoom` clamped to `0.75..=1.50` and applies `16px * ui_zoom` to `window`.
    pub fn apply_ui_zoom(&mut self, next_zoom: f32, window: &mut Window, cx: &mut Context<Self>) {
        self.ui_zoom = clamp_ui_zoom(next_zoom);
        window.set_rem_size(px(16.0 * self.ui_zoom));
        cx.notify();
    }

    /// Opens inline Find (`⌘F`): focuses the project rail filter on a selected `Project` (or
    /// lets `ProjectIndex` focus its search field), or opens the `34px` conversation find bar.
    pub fn open_find_in_view(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.screen == MainScreen::Projects {
            if self.projects_view_selection.is_some() {
                if self.sidebar_collapsed {
                    self.sidebar_collapsed = false;
                }
                self.project_rail_filter_input
                    .update(cx, |state, cx| state.focus(window, cx));
                cx.notify();
            }
            return;
        }

        let on_session_or_split = self.screen == MainScreen::Session
            || (self.screen == MainScreen::Timeline
                && self.timeline_state.split != TimelineSplit::None);
        if !on_session_or_split {
            return;
        }

        self.right_dock_zoomed = false;
        self.show_all_entries = true;
        self.chat_find_open = true;
        self.chat_find_input
            .update(cx, |state, cx| state.focus(window, cx));
        self.scroll_to_current_chat_find_match(cx);
        cx.notify();
    }

    /// Steps forward (`⌘G` / `Enter`) or backward (`⇧⌘G` / `Shift+Enter`) across transcript matches.
    pub fn step_chat_find(&mut self, forward: bool, cx: &mut Context<Self>) {
        let matches = self.active_chat_find_matches(cx);
        if let Some(next_idx) =
            step_chat_find_match(self.chat_find_match_idx, matches.len(), forward)
        {
            self.chat_find_match_idx = next_idx;
            self.chat_scroll.scroll_to_item(matches[next_idx]);
        } else {
            self.chat_find_match_idx = 0;
        }
        cx.notify();
    }

    /// Closes the inline conversation find bar (`Esc` or `×`) and clears transcript match highlights.
    pub fn close_chat_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.chat_find_open = false;
        self.chat_find_match_idx = 0;
        if self.screen == MainScreen::Session {
            self.focus_chat_composer(window, cx);
        } else {
            self.focus_handle.focus(window, cx);
        }
        cx.notify();
    }

    fn active_chat_find_matches(&self, cx: &gpui_kit::App) -> Vec<usize> {
        if !self.chat_find_open {
            return Vec::new();
        }
        let query = self.chat_find_input.read(cx).value();
        if query.trim().is_empty() {
            return Vec::new();
        }
        let open_session = self.controller.open_session_arc();
        let active_detail = if self.screen == MainScreen::Timeline {
            open_session.as_deref()
        } else {
            (!self.new_session_mode)
                .then_some(open_session.as_deref())
                .flatten()
        };
        let Some(detail) = active_detail else {
            return Vec::new();
        };
        find_matching_visible_entry_indices(&detail.entries, self.show_all_entries, query.as_ref())
    }

    fn scroll_to_current_chat_find_match(&mut self, cx: &gpui_kit::App) {
        let matches = self.active_chat_find_matches(cx);
        if matches.is_empty() {
            self.chat_find_match_idx = 0;
            return;
        }
        let clamped = self.chat_find_match_idx % matches.len();
        self.chat_find_match_idx = clamped;
        self.chat_scroll.scroll_to_item(matches[clamped]);
    }

    /// Activates the Right Dock tab at `slot_idx` (`0..=7` for `⌘2..⌘9`) across the ordered visual
    /// list `[top_dock_tabs..., bottom_dock_tabs...]`, opening the dock if closed.
    pub fn select_dock_tab_by_visual_slot(
        &mut self,
        slot_idx: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((_, tab)) = resolve_visual_dock_tab(
            &self.top_dock_tabs,
            &self.bottom_dock_tabs,
            slot_idx,
        )
        .or_else(|| {
            self.below_tabs
                .get(slot_idx.checked_sub(self.top_dock_tabs.len() + self.bottom_dock_tabs.len())?)
                .map(|tab| (DockSlot::Below, *tab))
        }) else {
            return;
        };
        self.ensure_dock_host_screen(cx);
        match tab {
            DockTabKind::Document(id) => self.switch_right_dock(RightDockMode::Document(id), cx),
            DockTabKind::Files => self.open_files_dock(cx),
            DockTabKind::Changes => self.open_diff_dock(cx),
            DockTabKind::Artifacts => self.open_artifacts_dock(cx),
            DockTabKind::Agents => self.open_subagents_dock(cx),
            DockTabKind::Terminal => self.open_terminal_dock(window, cx),
            DockTabKind::Devices => self.open_devices_dock(cx),
        }
    }

    fn close_active_session_view(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.screen == MainScreen::Timeline && self.timeline_state.split != TimelineSplit::None {
            self.timeline_state.split = TimelineSplit::None;
            self.right_dock_zoomed = false;
            self.timeline_state.focus_handle.focus(window, cx);
            cx.notify();
            return;
        }

        let resolved_pid = {
            let projects = self.controller.projects_arc();
            let open_session = self.controller.open_session_arc();
            resolve_session_project(
                &projects,
                open_session.as_deref(),
                self.session_id.as_deref(),
                self.project_id.as_deref(),
                self.new_session_mode,
            )
            .map(|p| p.id.clone())
        };

        if let Some(pid) = resolved_pid {
            self.open_project_view(pid, cx);
        } else {
            self.navigate(MainScreen::Home, cx);
        }
        self.focus_handle.focus(window, cx);
    }

    fn open_or_toggle_contextual_terminal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.screen == MainScreen::Terminals {
            self.open_local_terminal(window, cx);
            return;
        }

        if matches!(self.screen, MainScreen::Session | MainScreen::Timeline) {
            let slot = self
                .extra_terminals
                .keys()
                .filter_map(|id| {
                    self.slot_for_tab(DockTabKind::Document(*id))
                        .map(|slot| (*id, slot))
                })
                .max_by_key(|(id, _)| *id)
                .map(|(_, slot)| slot)
                .or_else(|| self.slot_for_tab(DockTabKind::Terminal))
                .unwrap_or(if self.top_dock_tabs.is_empty() {
                    DockSlot::Below
                } else {
                    DockSlot::Top
                });
            self.new_dock_terminal(slot, window, cx);
            return;
        }

        let cwd = if self.screen == MainScreen::Projects {
            self.projects_view_selection
                .as_deref()
                .and_then(|pid| project_cwd(&self.controller, Some(pid)))
                .filter(|p| p.exists())
                .or_else(|| self.active_session_cwd())
        } else {
            self.active_session_cwd()
        };

        if let Some(dir) = cwd {
            self.terminal.update(cx, |term, cx| {
                if term.is_open() {
                    term.set_cwd(Some(dir));
                } else {
                    term.open(Some(dir), cx);
                }
            });
        }
        self.open_terminals_view(window, cx);
    }

    /// Closes a terminal of the list, asking first when that stops a running command.
    fn close_listed_terminal(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        let terminals = self.controller.terminals();
        let Some(row) = terminals.iter().find(|row| row.id == id) else {
            return;
        };
        if !row.running {
            self.controller.close_terminal(id);
            return;
        }

        let reply = window.prompt(
            gpui_kit::PromptLevel::Warning,
            &format!("Stop {}?", row.title),
            Some(&format!("It stops running on {}.", row.machine_name)),
            &["Cancel", "Stop"],
            cx,
        );
        cx.spawn(async move |weak, cx| {
            if matches!(reply.await, Ok(1)) {
                let _ = weak.update(cx, |this, _| this.controller.close_terminal(id));
            }
        })
        .detach();
    }

    /// Closes a conversation. The one on screen hands over to the next open one of its project,
    /// else to the project.
    fn close_conversation(&mut self, machine: String, session: String, cx: &mut Context<Self>) {
        let shown = self.screen == MainScreen::Session
            && !self.new_session_mode
            && self.machine_id.as_deref() == Some(machine.as_str())
            && self.session_id.as_deref() == Some(session.as_str());

        if shown && let Some(project) = self.project_id.clone() {
            let sessions = self.controller.sessions_arc();
            let ordered = ordered_project_sessions(&sessions, &project);
            let next = cycle_session_pair(&ordered, Some((&machine, &session)), true)
                .filter(|next| *next != (machine.clone(), session.clone()));
            match next {
                Some((machine, session)) => self.select_session(machine, session, cx),
                None => self.open_project_view(project, cx),
            }
        }
        self.controller.close_session(machine, session);
    }

    fn cycle_active_sessions(&mut self, forward: bool, cx: &mut Context<Self>) {
        let sessions = self.controller.sessions_arc();
        let ordered = ordered_active_sessions(&sessions);
        if ordered.is_empty() {
            return;
        }

        let current = (self.screen == MainScreen::Session && !self.new_session_mode)
            .then(|| self.machine_id.as_deref().zip(self.session_id.as_deref()))
            .flatten();

        if let Some((machine_id, session_id)) = cycle_session_pair(&ordered, current, forward) {
            self.select_session(machine_id, session_id, cx);
        }
    }

    fn cycle_project_sessions_or_dock(
        &mut self,
        forward: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let scoped_pid = if self.screen == MainScreen::Projects {
            self.projects_view_selection
                .clone()
                .or_else(|| self.project_id.clone())
        } else {
            self.project_id.clone()
        };

        if let Some(pid) = scoped_pid {
            let sessions = self.controller.sessions_arc();
            let ordered = ordered_project_sessions(&sessions, &pid);
            let current = (self.screen == MainScreen::Session && !self.new_session_mode)
                .then(|| self.machine_id.as_deref().zip(self.session_id.as_deref()))
                .flatten();
            let current_in_project = current
                .is_some_and(|(m, s)| ordered.iter().any(|row| row.machine_id == m && row.id == s));

            let has_target = if current_in_project {
                ordered.len() >= 2
            } else {
                !ordered.is_empty()
            };

            if has_target
                && let Some((machine_id, session_id)) =
                    cycle_session_pair(&ordered, current, forward)
            {
                self.select_session(machine_id, session_id, cx);
                return;
            }
        }

        self.ensure_dock_host_screen(cx);
        let next_tab = cycle_right_dock_tab(self.right_dock, self.preview_origin, forward);
        match next_tab {
            RightDockMode::Files => self.open_files_dock(cx),
            RightDockMode::Diff => self.open_diff_dock(cx),
            RightDockMode::Artifacts => self.open_artifacts_dock(cx),
            RightDockMode::Subagents => self.open_subagents_dock(cx),
            RightDockMode::Terminal if self.right_dock != RightDockMode::Terminal => {
                self.toggle_terminal(window, cx);
            }
            _ => {}
        }
    }

    fn set_top_bar_popover(&mut self, next: Option<TopBarPopover>, cx: &mut Context<Self>) {
        if self.top_bar_popover == next {
            return;
        }
        self.top_bar_popover = next;
        self.fresh_notes.clear();
        if next == Some(TopBarPopover::Notifications) {
            let unread = note_ids(&self.controller.notes(), Note::unread);
            self.fresh_notes.extend(unread.iter().cloned());
            self.controller.read_notes(&unread);
        }
        self.home_view
            .update(cx, |home, cx| home.set_top_bar_popover(next, cx));
        cx.notify();
    }

    fn toggle_top_bar_popover(&mut self, popover: TopBarPopover, cx: &mut Context<Self>) {
        let next = (self.top_bar_popover != Some(popover)).then_some(popover);
        self.worktree_menu_open = false;
        self.set_top_bar_popover(next, cx);
        if next == Some(TopBarPopover::Usage) {
            self.controller.refresh_usage();
        }
    }

    fn handle_popover_action(
        &mut self,
        action: PopoverAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match action {
            PopoverAction::Close => self.set_top_bar_popover(None, cx),
            PopoverAction::RefreshUsage => self.controller.refresh_usage(),
            PopoverAction::SetUsagePeriod(period) => {
                self.usage_popover_state.period = period;
                self.usage_popover_state.show_all_daily = false;
                self.usage_popover_state.show_all_history = false;
                cx.notify();
            }
            PopoverAction::SetUsageHarness(harness) => {
                self.usage_popover_state.harness = harness;
                self.usage_popover_state.show_all_daily = false;
                self.usage_popover_state.show_all_history = false;
                cx.notify();
            }
            PopoverAction::SetUsageProject(project) => {
                self.usage_popover_state.project = project;
                self.usage_popover_state.show_all_daily = false;
                self.usage_popover_state.show_all_history = false;
                cx.notify();
            }
            PopoverAction::ToggleUsageHistoryExpanded => {
                self.usage_popover_state.show_all_history =
                    !self.usage_popover_state.show_all_history;
                cx.notify();
            }
            PopoverAction::ToggleUsageDailyExpanded => {
                self.usage_popover_state.show_all_daily = !self.usage_popover_state.show_all_daily;
                cx.notify();
            }
            PopoverAction::DismissNote(id) => self.controller.dismiss_notes(&[id]),
            PopoverAction::ClearNotes => {
                let ids: Vec<String> = note_ids(&self.controller.notes(), |_| true);
                self.controller.dismiss_notes(&ids);
            }
            PopoverAction::AnswerNote { id, allow } => self.controller.answer_note(&id, allow),
            PopoverAction::OpenNote(id) => self.open_note(&id, window, cx),
            PopoverAction::OpenHome => {
                self.set_top_bar_popover(None, cx);
                self.sync_current_nav_substate(cx);
                self.home_view
                    .update(cx, |home, cx| home.set_tab(HomeTab::Board, cx));
                self.navigate(MainScreen::Home, cx);
                self.focus_handle.focus(window, cx);
            }
            PopoverAction::OpenSession {
                machine_id,
                session_id,
            } => {
                self.set_top_bar_popover(None, cx);
                self.select_session(machine_id, session_id, cx);
                self.focus_chat_composer(window, cx);
            }
        }
    }

    /// Opens what a note is about. A build that ended has nothing more to say then.
    fn open_note(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let notes = self.controller.notes();
        let Some(note) = notes.iter().find(|note| note.id == id) else {
            return;
        };

        self.set_top_bar_popover(None, cx);
        if note.kind == NoteKind::Run {
            self.controller
                .dismiss_notes(std::slice::from_ref(&note.id));
        }

        match &note.target {
            Some(NoteTarget::Session {
                machine_id,
                session_id,
            }) => {
                self.select_session(machine_id.clone(), session_id.clone(), cx);
                self.focus_chat_composer(window, cx);
            }
            Some(NoteTarget::Project(name)) => {
                let projects = self.controller.projects_arc();
                match projects.iter().find(|project| project.name == *name) {
                    Some(project) => self.open_project_view(project.id.clone(), cx),
                    None => self.navigate(MainScreen::Projects, cx),
                }
            }
            Some(NoteTarget::Link(url)) => {
                if let Err(error) = open_external_url(url) {
                    self.last_error = Some(error.to_string());
                    cx.notify();
                }
            }
            None => {
                if note.kind == NoteKind::SkillConflict {
                    let focus = note.id.strip_prefix("skill:").map(str::to_owned);
                    let view = cx.new(|cx| {
                        crate::skill_conflict_view::SkillConflictView::new(
                            self.controller.clone(),
                            focus,
                            window,
                            cx,
                        )
                    });
                    self.workspace_dialog = Some(WorkspaceDialog::Panel {
                        title: "Skill conflict".into(),
                        view: view.into(),
                        width: PANEL_WIDTH_PX,
                    });
                    cx.notify();
                } else if let Some(machine_id) = note.machine_id() {
                    self.open_machine_view(machine_id.to_owned(), cx);
                } else if note.kind == NoteKind::Removed {
                    self.navigate(MainScreen::Machines, cx);
                }
            }
        }
    }

    /// Gives the refused and taken messages of the conversation on screen back to the message
    /// field.
    fn give_back_returned(&mut self, window: &Window, cx: &mut Context<Self>) {
        if self.returned.is_empty() || self.screen != MainScreen::Session || self.new_session_mode {
            return;
        }

        let (machine, session) = (self.machine_id.as_deref(), self.session_id.as_deref());
        let (here, elsewhere): (Vec<Returned>, _) = self.returned.drain(..).partition(|returned| {
            let (Returned::Refused(request) | Returned::Taken(request)) = returned;
            machine == Some(request.machine_id.as_str())
                && session == Some(request.session_id.as_str())
        });
        self.returned = elsewhere;
        if here.is_empty() {
            return;
        }

        let composer = self.composer.clone();
        window.defer(cx, move |window, cx| {
            composer.update(cx, |composer, cx| {
                let (mut refused, mut taken) = (Vec::new(), Vec::new());
                for returned in here {
                    match returned {
                        Returned::Refused(request) => refused.push(request),
                        Returned::Taken(request) => taken.push(request),
                    }
                }
                for request in refused.into_iter().rev() {
                    composer.give_back(&request.text, request.images, window, cx);
                }
                for request in taken {
                    composer.take_back(&request.text, request.images, window, cx);
                }
            });
        });
    }

    /// Tells the bell which session has the user's eyes: its turns that end need no note.
    fn sync_on_screen(&self, window: &Window) {
        let shown = (window.is_window_active()
            && self.screen == MainScreen::Session
            && !self.new_session_mode)
            .then(|| self.machine_id.clone().zip(self.session_id.clone()))
            .flatten();
        self.controller.set_on_screen(shown);
    }

    fn open_active_folder_external(&mut self, cx: &mut Context<Self>) {
        let target = if self.screen == MainScreen::Projects {
            self.projects_view_selection
                .as_deref()
                .and_then(|pid| project_cwd(&self.controller, Some(pid)))
                .filter(|p| p.exists())
                .unwrap_or_else(|| self.active_workspace_root())
        } else {
            self.active_workspace_root()
        };

        if let Err(err) = open_external(&target.to_string_lossy()) {
            self.last_error = Some(format!("{err}"));
            cx.notify();
        }
    }

    fn is_any_text_input_focused(&self, window: &Window, cx: &gpui_kit::App) -> bool {
        if self.palette_modal.read(cx).is_open()
            || self.shortcuts_sheet.read(cx).is_open()
            || self.workspace_dialog.is_some()
            || window
                .context_stack()
                .iter()
                .any(|context| context.contains("Input"))
            || self.sheet_focused(window, cx)
        {
            return true;
        }

        let on_session = self.screen == MainScreen::Session
            || (self.screen == MainScreen::Timeline
                && self.timeline_state.split != TimelineSplit::None);
        let composer_focused = self.composer.read(cx).is_input_focused(window, cx);
        let file_filter_focused = self.file_tree.read(cx).is_filter_focused(window, cx);
        let file_edit_focused = self.focused_editor(window, cx).is_some();
        let chat_find_focused = self.chat_find_open
            && self
                .chat_find_input
                .read(cx)
                .focus_handle(cx)
                .is_focused(window);
        let rail_filter_focused = self
            .project_rail_filter_input
            .read(cx)
            .focus_handle(cx)
            .is_focused(window);
        let on_project =
            self.screen == MainScreen::Projects && self.projects_view_selection.is_some();

        if on_session
            && (composer_focused || file_filter_focused || file_edit_focused || chat_find_focused)
        {
            return true;
        }
        if rail_filter_focused
            && ((self.screen == MainScreen::Projects && self.projects_view_selection.is_some())
                || (self.screen == MainScreen::Session && !self.show_global_sidebar_in_session))
        {
            return true;
        }
        if composer_focused && on_project {
            return true;
        }

        // Guard against stale off-screen focus handles owned by the workspace.
        if composer_focused
            || file_filter_focused
            || file_edit_focused
            || chat_find_focused
            || rail_filter_focused
        {
            return false;
        }

        let Some(focused) = window.focused(cx) else {
            return false;
        };
        focused != self.focus_handle
            && focused != self.home_view.read(cx).focus_handle(cx)
            && focused != self.timeline_state.focus_handle
            && focused != self.active_terminal().read(cx).focus_handle(cx)
            && self.composer.read(cx).open_menu().is_none()
            && focused.is_rendered(window)
    }

    fn active_session_parent_target(&self) -> Option<(String, String)> {
        if self.new_session_mode {
            return None;
        }
        let sessions = self.controller.sessions_arc();
        let open = self.controller.open_session_arc();
        let (current_machine, parent_id) = if let Some(ref detail) = open
            && self
                .session_id
                .as_deref()
                .is_none_or(|sid| sid == detail.row.id)
        {
            (
                detail.row.machine_id.as_str(),
                detail.row.parent_id.as_deref()?,
            )
        } else {
            let (mid, sid) = self.machine_id.as_deref().zip(self.session_id.as_deref())?;
            let row = sessions
                .iter()
                .find(|r| r.machine_id == mid && r.id == sid)?;
            (row.machine_id.as_str(), row.parent_id.as_deref()?)
        };
        let parent_id = parent_id.trim();
        if parent_id.is_empty() {
            return None;
        }
        if let Some(parent_row) = sessions
            .iter()
            .find(|r| r.machine_id == current_machine && r.id == parent_id)
            .or_else(|| sessions.iter().find(|r| r.id == parent_id))
        {
            Some((parent_row.machine_id.clone(), parent_row.id.clone()))
        } else {
            Some((current_machine.to_owned(), parent_id.to_owned()))
        }
    }

    fn session_parent_nav_fallback(&self) -> NavEntry {
        let projects = self.controller.projects_arc();
        let open_session = self.controller.open_session_arc();
        resolve_session_project(
            &projects,
            open_session.as_deref(),
            self.session_id.as_deref(),
            self.project_id.as_deref(),
            self.new_session_mode,
        )
        .map(|p| NavEntry::Projects {
            project_id: Some(p.id.clone()),
            tab: ProjectTab::Overview,
        })
        .unwrap_or(NavEntry::Home(HomeTab::Board))
    }

    fn handle_unconsumed_input_backspace(
        &mut self,
        _: &InputBackspace,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) {
        self.unconsumed_input_backspace.set(true);
    }

    fn try_clear_focused_filter_input(&self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self
            .project_rail_filter_input
            .read(cx)
            .focus_handle(cx)
            .is_focused(window)
        {
            if !self.project_rail_filter_input.read(cx).value().is_empty() {
                self.project_rail_filter_input
                    .update(cx, |state, cx| state.clean(window, cx));
                return true;
            }
            return false;
        }

        let Some(focused) = window.focused(cx) else {
            return false;
        };
        if !focused.is_rendered(window) {
            return false;
        }

        self.unconsumed_input_backspace.set(false);
        focused.dispatch_action(&InputSelectAll, window, cx);
        focused.dispatch_action(&InputBackspace, window, cx);
        !self.unconsumed_input_backspace.get()
    }

    fn handle_escape_navigation(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let terminal_focused = self
            .extra_terminals
            .values()
            .any(|term| term.read(cx).focus_handle(cx).is_focused(window))
            || self
                .active_terminal()
                .read(cx)
                .focus_handle(cx)
                .is_focused(window);

        match self.screen {
            MainScreen::Session => {
                // `leavePane`: unzoom right dock or return focus from file filter / dock terminal to composer.
                if self.right_dock_zoomed {
                    self.right_dock_zoomed = false;
                    self.focus_chat_composer(window, cx);
                    cx.notify();
                    return true;
                }
                if self.diff_pane.read(cx).search_focused(window, cx)
                    || self.file_tree.read(cx).is_filter_focused(window, cx)
                {
                    if !self.try_clear_focused_filter_input(window, cx) {
                        self.focus_chat_composer(window, cx);
                    }
                    cx.notify();
                    return true;
                }
                if terminal_focused {
                    self.focus_chat_composer(window, cx);
                    cx.notify();
                    return true;
                }
                if self
                    .project_rail_filter_input
                    .read(cx)
                    .focus_handle(cx)
                    .is_focused(window)
                {
                    if !self.try_clear_focused_filter_input(window, cx) {
                        self.focus_chat_composer(window, cx);
                    }
                    cx.notify();
                    return true;
                }

                // `draftEsc`: keep non-empty new-session drafts safe on stray Esc.
                if self.new_session_mode && !self.composer.read(cx).is_draft_empty(cx) {
                    return true;
                }

                // `agentBack`: subagent child steps up to its parent session.
                if let Some((parent_machine_id, parent_session_id)) =
                    self.active_session_parent_target()
                {
                    self.sync_current_nav_substate(cx);
                    let prev_matches_parent = !self.nav_history.is_empty() && {
                        let clamped = self.nav_history_idx.min(self.nav_history.len() - 1);
                        clamped > 0
                            && self.nav_history[clamped - 1]
                                == NavEntry::Session {
                                    machine_id: parent_machine_id.clone(),
                                    session_id: parent_session_id.clone(),
                                }
                    };
                    if prev_matches_parent {
                        self.nav_back(window, cx);
                    } else {
                        self.select_session(parent_machine_id, parent_session_id, cx);
                        self.focus_chat_composer(window, cx);
                    }
                    return true;
                }

                let fallback = self.session_parent_nav_fallback();
                self.step_back_retaining_forward(fallback, window, cx)
            }
            MainScreen::Projects if self.projects_view_selection.is_some() => {
                if self
                    .project_rail_filter_input
                    .read(cx)
                    .focus_handle(cx)
                    .is_focused(window)
                    && !self
                        .project_rail_filter_input
                        .read(cx)
                        .value()
                        .trim()
                        .is_empty()
                {
                    self.project_rail_filter_input
                        .update(cx, |state, cx| state.clean(window, cx));
                    cx.notify();
                    return true;
                }
                let composer = self.composer.read(cx);
                if composer.is_input_focused(window, cx) && !composer.is_blank(cx) {
                    return true;
                }

                self.step_back_retaining_forward(
                    NavEntry::Projects {
                        project_id: None,
                        tab: ProjectTab::Overview,
                    },
                    window,
                    cx,
                )
            }
            MainScreen::Terminals => {
                if terminal_focused {
                    return false;
                }
                self.step_back_retaining_forward(NavEntry::Home(HomeTab::Board), window, cx)
            }
            MainScreen::Timeline => {
                if self.timeline_state.split != TimelineSplit::None {
                    if self.right_dock_zoomed {
                        self.right_dock_zoomed = false;
                        self.focus_chat_composer(window, cx);
                        cx.notify();
                        return true;
                    }
                    if self.file_tree.read(cx).is_filter_focused(window, cx) {
                        if !self.try_clear_focused_filter_input(window, cx) {
                            self.focus_chat_composer(window, cx);
                        }
                        cx.notify();
                        return true;
                    }
                    if terminal_focused {
                        self.focus_chat_composer(window, cx);
                        cx.notify();
                        return true;
                    }
                    self.timeline_state.split = TimelineSplit::None;
                    self.right_dock_zoomed = false;
                    self.focus_handle.focus(window, cx);
                    cx.notify();
                    return true;
                }
                if self.is_any_text_input_focused(window, cx) {
                    if !self.try_clear_focused_filter_input(window, cx) {
                        self.focus_handle.focus(window, cx);
                    }
                    cx.notify();
                    return true;
                }
                self.step_back_retaining_forward(NavEntry::Home(HomeTab::Board), window, cx)
            }
            MainScreen::Settings | MainScreen::Projects | MainScreen::Machines => {
                if self.is_any_text_input_focused(window, cx) {
                    if !self.try_clear_focused_filter_input(window, cx) {
                        self.focus_handle.focus(window, cx);
                    }
                    cx.notify();
                    return true;
                }
                self.step_back_retaining_forward(NavEntry::Home(HomeTab::Board), window, cx)
            }
            MainScreen::Home => {
                if !self.is_any_text_input_focused(window, cx)
                    && self.home_view.read(cx).active_tab() != HomeTab::Board
                {
                    return self.step_back_retaining_forward(
                        NavEntry::Home(HomeTab::Board),
                        window,
                        cx,
                    );
                }
                false
            }
        }
    }

    fn handle_unconsumed_input_escape(
        &mut self,
        _: &InputEscape,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.file_context_menu.take().is_some() {
            cx.notify();
            return;
        }
        if self.workspace_dialog.is_some() {
            self.dismiss_workspace_dialog(window, cx);
            return;
        }
        if self.shortcuts_sheet.read(cx).is_open() {
            self.shortcuts_sheet
                .update(cx, |sheet, cx| sheet.dismiss(cx));
            return;
        }
        if self.palette_modal.read(cx).is_open() {
            self.palette_modal
                .update(cx, |palette, cx| palette.dismiss(cx));
            return;
        }
        if !self.handle_escape_shortcut(window, cx) {
            self.focus_handle.focus(window, cx);
            cx.notify();
        }
    }

    fn handle_escape_shortcut(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.file_context_menu.take().is_some() {
            cx.notify();
            true
        } else if self.workspace_dialog.is_some() {
            self.dismiss_workspace_dialog(window, cx);
            true
        } else if self.shortcuts_sheet.read(cx).is_open() {
            self.shortcuts_sheet
                .update(cx, |sheet, cx| sheet.dismiss(cx));
            true
        } else if self.palette_modal.read(cx).is_open() {
            self.palette_modal
                .update(cx, |palette, cx| palette.dismiss(cx));
            true
        } else if self.top_bar_popover.is_some() {
            self.set_top_bar_popover(None, cx);
            true
        } else if self.worktree_menu_open {
            self.worktree_menu_open = false;
            cx.notify();
            true
        } else if self.composer.read(cx).open_menu().is_some() {
            self.composer.update(cx, |composer, cx| {
                composer.close_menu(cx);
                composer.focus_input(window, cx);
            });
            true
        } else if self.chat_find_open {
            self.close_chat_find(window, cx);
            true
        } else if let Some(id) = self.focused_editor(window, cx) {
            self.end_file_edit(id, cx);
            if self.screen == MainScreen::Session {
                self.focus_chat_composer(window, cx);
            } else {
                self.focus_handle.focus(window, cx);
            }
            true
        } else if matches!(
            self.controller.voice_state().status,
            VoiceStatus::Listening | VoiceStatus::Transcribing
        ) {
            self.controller.cancel_voice_dictation();
            cx.notify();
            true
        } else if self.screen == MainScreen::Session && self.show_global_sidebar_in_session {
            self.show_global_sidebar_in_session = false;
            cx.notify();
            true
        } else {
            self.handle_escape_navigation(window, cx)
        }
    }

    fn handle_root_key_capture(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.first_run.is_some() {
            return;
        }
        let ks = &event.keystroke;
        if ks.key.eq_ignore_ascii_case("escape") && cx.has_active_drag() {
            cx.stop_active_drag(window);
            self.drag_source.set(None);
            window.prevent_default();
            cx.stop_propagation();
            cx.notify();
            return;
        }
        let prefix = self.dock_prefix.take();
        if self.screen == MainScreen::Session
            && !self.is_any_overlay_open(cx)
            && !ks.modifiers.shift
            && !ks.modifiers.alt
        {
            let command =
                ks.modifiers.platform || (!cfg!(target_os = "macos") && ks.modifiers.control);
            if command && ks.key.eq_ignore_ascii_case("j") {
                self.dock_prefix = Some(std::time::Instant::now());
                window.prevent_default();
                cx.stop_propagation();
                return;
            }
            if !event.is_held
                && prefix.is_some_and(|start| start.elapsed().as_millis() < 1500)
                && matches!(ks.key.as_str(), "right" | "down")
            {
                window.prevent_default();
                cx.stop_propagation();
                if ks.key == "right" {
                    if self.right_dock_open() {
                        self.close_right_dock(cx);
                    } else if !self.top_dock_tabs.is_empty() {
                        self.reopen_right_dock(cx);
                    }
                } else if let Some(first) = self.below_tabs.first() {
                    let next = if self.below_mode.is_some() {
                        RightDockMode::Closed
                    } else {
                        self.collapsed_below
                            .take()
                            .filter(|mode| {
                                self.below_tabs
                                    .iter()
                                    .any(|tab| tab.to_dock_mode() == *mode)
                            })
                            .unwrap_or_else(|| first.to_dock_mode())
                    };
                    self.set_dock_slot_mode(DockSlot::Below, next, cx);
                }
                return;
            }
        }
        if self.settings.push_to_talk
            && ks.key.eq_ignore_ascii_case("f8")
            && ks.modifiers == Default::default()
            && self.composer.read(cx).is_input_focused(window, cx)
        {
            window.prevent_default();
            cx.stop_propagation();
            if !event.is_held
                && !self.holding_dictation
                && matches!(
                    self.controller.voice_state().status,
                    VoiceStatus::Idle | VoiceStatus::Error(_)
                )
            {
                self.controller.toggle_voice_dictation();
                self.holding_dictation =
                    matches!(self.controller.voice_state().status, VoiceStatus::Listening);
            }
            return;
        }
        let palette_open = self.palette_modal.read(cx).is_open();
        let overlay_open = self.is_any_overlay_open(cx);

        if self.file_context_menu.is_some()
            && !ks.modifiers.platform
            && !ks.modifiers.control
            && !ks.modifiers.alt
            && (ks.key.eq_ignore_ascii_case("escape") || ks.key.eq_ignore_ascii_case("esc"))
        {
            self.file_context_menu = None;
            window.prevent_default();
            cx.stop_propagation();
            cx.notify();
            return;
        }

        if let Some(WorkspaceDialog::Draw { view, .. }) = &self.workspace_dialog {
            let view = view.clone();
            window.prevent_default();
            cx.stop_propagation();
            self.handle_draw_key(&view, ks, window, cx);
            return;
        }

        if self.workspace_dialog.is_some() {
            if !ks.modifiers.platform
                && !ks.modifiers.control
                && !ks.modifiers.alt
                && (ks.key.eq_ignore_ascii_case("escape") || ks.key.eq_ignore_ascii_case("esc"))
            {
                window.prevent_default();
                cx.stop_propagation();
                self.dismiss_workspace_dialog(window, cx);
                return;
            }
            if matches!(
                self.workspace_dialog,
                Some(WorkspaceDialog::Instructions { .. })
            ) && !ks.modifiers.platform
                && !ks.modifiers.control
            {
                return;
            }
            if !ks.modifiers.alt
                && !ks.modifiers.shift
                && (ks.key.eq_ignore_ascii_case("enter") || ks.key.eq_ignore_ascii_case("return"))
            {
                window.prevent_default();
                cx.stop_propagation();
                self.confirm_workspace_dialog(window, cx);
                return;
            }
        }

        if palette_open
            && !ks.modifiers.platform
            && !ks.modifiers.control
            && !ks.modifiers.alt
            && !ks.modifiers.shift
        {
            let key = ks.key.as_str();
            if (key.eq_ignore_ascii_case("left") || key.eq_ignore_ascii_case("arrowleft"))
                && self.palette_modal.read(cx).project_drilldown().is_some()
            {
                if self
                    .palette_modal
                    .update(cx, |palette, cx| palette.exit_project_drilldown(cx))
                {
                    window.prevent_default();
                    cx.stop_propagation();
                    return;
                }
            } else if (key.eq_ignore_ascii_case("right") || key.eq_ignore_ascii_case("arrowright"))
                && window.focused(cx).is_none_or(|f| f == self.focus_handle)
                && self
                    .palette_modal
                    .update(cx, |palette, cx| palette.drill_into_selected_project(cx))
            {
                window.prevent_default();
                cx.stop_propagation();
                return;
            }
        }

        let on_session = self.screen == MainScreen::Session
            || (self.screen == MainScreen::Timeline
                && self.timeline_state.split != TimelineSplit::None);
        let has_pending_question = on_session
            && !self.new_session_mode
            && self
                .controller
                .open_session_arc()
                .is_some_and(|open| open.pending_question.is_some());
        let terminal_focused = self
            .extra_terminals
            .values()
            .any(|term| term.read(cx).focus_handle(cx).is_focused(window))
            || self
                .active_terminal()
                .read(cx)
                .focus_handle(cx)
                .is_focused(window);

        // Let interactive terminal shells on Terminals keep raw Escape (not Shift+Esc!), while right-dock
        // terminals on Session hand Escape to `leavePane` (`esc: Terminal back to the input`).
        if !overlay_open && terminal_focused {
            let is_escape =
                ks.key.eq_ignore_ascii_case("escape") || ks.key.eq_ignore_ascii_case("esc");
            let raw_terminal_escape =
                self.screen == MainScreen::Terminals && is_escape && !ks.modifiers.shift;
            let terminal_bypass = (!ks.modifiers.platform
                && !ks.modifiers.control
                && !ks.modifiers.alt
                && (raw_terminal_escape || ks.key.eq_ignore_ascii_case("tab")))
                || (!cfg!(target_os = "macos")
                    && ks.modifiers.control
                    && !ks.modifiers.platform
                    && !ks.key.eq_ignore_ascii_case("tab")
                    && !matches!(
                        ks.key.as_str(),
                        "`" | "backquote"
                            | "/"
                            | "slash"
                            | ","
                            | "comma"
                            | "["
                            | "]"
                            | "0"
                            | "1"
                            | "2"
                            | "3"
                            | "4"
                            | "5"
                            | "6"
                            | "7"
                            | "8"
                            | "9"
                            | "="
                            | "+"
                            | "equal"
                            | "plus"
                            | "-"
                            | "minus"
                    ));
            if terminal_bypass {
                return;
            }
        }

        let on_diff = on_session && self.is_dock_mode_open(RightDockMode::Diff);
        let on_files = on_session && self.is_dock_mode_open(RightDockMode::Files);
        let on_terminals = self.screen == MainScreen::Terminals || terminal_focused;
        let input_focused = self.is_any_text_input_focused(window, cx);

        let ctx = ShortcutContext {
            overlay_open,
            has_pending_question,
            on_session,
            input_focused,
            on_diff,
            on_files,
            on_terminals,
            find_open: self.chat_find_open,
        };

        let cmd_or_ctrl = (ks.modifiers.platform && !ks.modifiers.control)
            || (ks.modifiers.control && !ks.modifiers.platform);
        if !overlay_open
            && let Some(id) = self.focused_editor(window, cx)
            && cmd_or_ctrl
            && !ks.modifiers.alt
            && !ks.modifiers.shift
            && ks.key.eq_ignore_ascii_case("s")
        {
            window.prevent_default();
            cx.stop_propagation();
            self.save_file_edit(id, cx);
            return;
        }

        let Some(shortcut) = resolve_workspace_shortcut(ks, ctx) else {
            if !overlay_open && cmd_or_ctrl && !ks.modifiers.alt && !ks.modifiers.shift {
                if self.screen == MainScreen::Projects
                    && self.projects_view_selection.is_some()
                    && ks.key.eq_ignore_ascii_case("m")
                {
                    window.prevent_default();
                    cx.stop_propagation();
                    self.composer
                        .update(cx, |composer, cx| composer.cycle_model(cx));
                    cx.notify();
                    return;
                }
                if (ks.key.eq_ignore_ascii_case("enter") || ks.key.eq_ignore_ascii_case("return"))
                    && !has_pending_question
                {
                    let on_project = self.screen == MainScreen::Projects
                        && self.projects_view_selection.is_some();
                    if on_session || on_project {
                        window.prevent_default();
                        cx.stop_propagation();
                        self.composer
                            .update(cx, |composer, cx| composer.submit(window, cx));
                        return;
                    }
                }
            }
            return;
        };

        match shortcut {
            WorkspaceShortcut::TogglePalette => {
                window.prevent_default();
                cx.stop_propagation();
                self.toggle_command_palette(window, cx);
            }
            WorkspaceShortcut::OpenSettings => {
                window.prevent_default();
                cx.stop_propagation();
                self.close_overlays(cx);
                self.navigate(MainScreen::Settings, cx);
                self.focus_handle.focus(window, cx);
            }
            WorkspaceShortcut::ToggleShortcuts => {
                window.prevent_default();
                cx.stop_propagation();
                self.toggle_shortcuts_sheet(window, cx);
            }
            WorkspaceShortcut::OpenWindow => {
                window.prevent_default();
                cx.stop_propagation();
                cx.emit(WorkspaceWindowEvent::Open(self.window_target()));
            }
            WorkspaceShortcut::ToggleLeftPanel => {
                window.prevent_default();
                cx.stop_propagation();
                self.toggle_sidebar(cx);
            }
            WorkspaceShortcut::ToggleSidebar => {
                window.prevent_default();
                cx.stop_propagation();
                self.toggle_sidebar_for_shortcut(cx);
            }
            WorkspaceShortcut::NewSession => {
                window.prevent_default();
                cx.stop_propagation();
                if self.screen == MainScreen::Projects && self.projects_view_selection.is_some() {
                    self.focus_chat_composer(window, cx);
                } else {
                    let target_project = self.project_id.clone();
                    self.enter_new_session_mode(target_project, cx);
                    self.focus_chat_composer(window, cx);
                }
            }
            WorkspaceShortcut::NewTerminal => {
                window.prevent_default();
                cx.stop_propagation();
                self.open_or_toggle_contextual_terminal(window, cx);
            }
            WorkspaceShortcut::NavBack => {
                window.prevent_default();
                cx.stop_propagation();
                self.set_top_bar_popover(None, cx);
                self.worktree_menu_open = false;
                self.nav_back(window, cx);
            }
            WorkspaceShortcut::NavForward => {
                window.prevent_default();
                cx.stop_propagation();
                self.set_top_bar_popover(None, cx);
                self.worktree_menu_open = false;
                self.nav_forward(window, cx);
            }
            WorkspaceShortcut::NextActiveSession => {
                window.prevent_default();
                cx.stop_propagation();
                self.cycle_active_sessions(true, cx);
            }
            WorkspaceShortcut::PrevActiveSession => {
                window.prevent_default();
                cx.stop_propagation();
                self.cycle_active_sessions(false, cx);
            }
            WorkspaceShortcut::NextProjectSession => {
                window.prevent_default();
                cx.stop_propagation();
                self.cycle_project_sessions_or_dock(true, window, cx);
            }
            WorkspaceShortcut::PrevProjectSession => {
                window.prevent_default();
                cx.stop_propagation();
                self.cycle_project_sessions_or_dock(false, window, cx);
            }
            WorkspaceShortcut::ToggleNotifications => {
                window.prevent_default();
                cx.stop_propagation();
                if self.shortcuts_sheet.read(cx).is_open() {
                    self.shortcuts_sheet.update(cx, |sheet, cx| sheet.close(cx));
                }
                if self.palette_modal.read(cx).is_open() {
                    self.palette_modal
                        .update(cx, |palette, cx| palette.close(cx));
                }
                self.toggle_top_bar_popover(TopBarPopover::Notifications, cx);
            }
            WorkspaceShortcut::CycleMode => {
                window.prevent_default();
                cx.stop_propagation();
                if self.new_session_mode && self.controller.machines_arc().len() > 1 {
                    self.composer
                        .update(cx, |composer, cx| composer.cycle_machine(cx));
                } else {
                    self.composer
                        .update(cx, |composer, cx| composer.cycle_model(cx));
                }
                cx.notify();
            }
            WorkspaceShortcut::FocusChat => {
                window.prevent_default();
                cx.stop_propagation();
                if self.screen != MainScreen::Session {
                    if !self.new_session_mode
                        && let (Some(m), Some(s)) =
                            (self.machine_id.clone(), self.session_id.clone())
                    {
                        self.select_session(m, s, cx);
                    } else if let Some((machine_id, session_id)) = self
                        .controller
                        .sessions_arc()
                        .first()
                        .map(|first| (first.machine_id.clone(), first.id.clone()))
                    {
                        self.select_session(machine_id, session_id, cx);
                    } else {
                        let target_project = self.project_id.clone();
                        self.enter_new_session_mode(target_project, cx);
                    }
                }
                self.focus_chat_composer(window, cx);
            }
            WorkspaceShortcut::SelectDockTab(slot_idx) => {
                window.prevent_default();
                cx.stop_propagation();
                self.select_dock_tab_by_visual_slot(slot_idx, window, cx);
            }
            WorkspaceShortcut::OpenInExternal => {
                window.prevent_default();
                cx.stop_propagation();
                self.open_active_folder_external(cx);
            }
            WorkspaceShortcut::ZoomPane => {
                window.prevent_default();
                cx.stop_propagation();
                self.toggle_zoom_pane(window, cx);
            }
            WorkspaceShortcut::ZoomIn => {
                window.prevent_default();
                cx.stop_propagation();
                let next = step_ui_zoom(self.ui_zoom, UI_ZOOM_STEP);
                self.apply_ui_zoom(next, window, cx);
            }
            WorkspaceShortcut::ZoomOut => {
                window.prevent_default();
                cx.stop_propagation();
                let next = step_ui_zoom(self.ui_zoom, -UI_ZOOM_STEP);
                self.apply_ui_zoom(next, window, cx);
            }
            WorkspaceShortcut::ZoomReset => {
                window.prevent_default();
                cx.stop_propagation();
                self.apply_ui_zoom(UI_ZOOM_DEFAULT, window, cx);
            }
            WorkspaceShortcut::FindInView => {
                window.prevent_default();
                cx.stop_propagation();
                self.open_find_in_view(window, cx);
            }
            WorkspaceShortcut::FindNext => {
                window.prevent_default();
                cx.stop_propagation();
                self.step_chat_find(true, cx);
            }
            WorkspaceShortcut::FindPrev => {
                window.prevent_default();
                cx.stop_propagation();
                self.step_chat_find(false, cx);
            }
            WorkspaceShortcut::CloseSession => {
                window.prevent_default();
                cx.stop_propagation();
                self.close_active_session_view(window, cx);
            }
            WorkspaceShortcut::OpenModelPicker => {
                window.prevent_default();
                cx.stop_propagation();
                if self.screen == MainScreen::Session && self.right_dock_zoomed {
                    self.right_dock_zoomed = false;
                }
                self.composer
                    .update(cx, |composer, cx| composer.toggle_model_menu(window, cx));
                cx.notify();
            }
            WorkspaceShortcut::ApprovePending => {
                if let Some((qid, answer)) = self.controller.open_session_arc().and_then(|open| {
                    open.pending_question
                        .as_ref()
                        .map(|q| (q.id.clone(), pick_approve_answer(q)))
                }) {
                    window.prevent_default();
                    cx.stop_propagation();
                    self.answer_active_question(qid, answer, cx);
                }
            }
            WorkspaceShortcut::DenyPending => {
                if let Some((qid, answer)) = self.controller.open_session_arc().and_then(|open| {
                    open.pending_question
                        .as_ref()
                        .map(|q| (q.id.clone(), pick_deny_answer(q)))
                }) {
                    window.prevent_default();
                    cx.stop_propagation();
                    self.answer_active_question(qid, answer, cx);
                }
            }
            WorkspaceShortcut::StopTurn => {
                window.prevent_default();
                cx.stop_propagation();
                if matches!(
                    self.controller.voice_state().status,
                    VoiceStatus::Listening | VoiceStatus::Transcribing
                ) {
                    self.controller.cancel_voice_dictation();
                    cx.notify();
                } else if self.new_session_mode {
                    self.controller.cancel_prewarm();
                    cx.notify();
                } else if let Some(open) = self.controller.open_session_arc() {
                    if let Some(ref question) = open.pending_question {
                        let answer = pick_deny_answer(question);
                        self.answer_active_question(question.id.clone(), answer, cx);
                    }
                    self.controller.cancel_prewarm();
                    self.controller
                        .stop_session(open.row.machine_id.clone(), open.row.id.clone());
                    cx.notify();
                }
            }
            WorkspaceShortcut::ScrollChatTop => {
                window.prevent_default();
                cx.stop_propagation();
                self.chat_scroll.scroll_to_item(0);
                self.chat_scroll.set_offset(point(px(0.0), px(0.0)));
                cx.notify();
            }
            WorkspaceShortcut::ScrollChatBottom => {
                window.prevent_default();
                cx.stop_propagation();
                if let Some(open) = (!self.new_session_mode)
                    .then(|| self.controller.open_session_arc())
                    .flatten()
                {
                    let (vis, hidden) =
                        visible_transcript_entries(&open.entries, self.show_all_entries);
                    let total_items = usize::from(hidden > 0) + vis.len();
                    if total_items > 0 {
                        self.chat_scroll
                            .scroll_to_item(total_items.saturating_sub(1));
                    }
                }
                self.chat_pin_next_transcript = true;
                self.pin_chat_scroll_to_bottom();
                cx.notify();
            }
            WorkspaceShortcut::ToggleThoughts | WorkspaceShortcut::ToggleCommands => {
                window.prevent_default();
                cx.stop_propagation();
                let (next_gen, next_mode) =
                    next_all_tool_fold_state(self.tool_fold_gen, self.tool_fold_state);
                self.tool_fold_gen = next_gen;
                self.tool_fold_state = Some((next_gen, next_mode));
                self.todos_expanded = next_mode == ToolFoldOverride::ExpandAll;
                cx.notify();
            }
            WorkspaceShortcut::ToggleLastCommand => {
                window.prevent_default();
                cx.stop_propagation();
                self.tool_fold_gen = self.tool_fold_gen.wrapping_add(1).max(1);
                self.tool_fold_state = Some((self.tool_fold_gen, ToolFoldOverride::ToggleLast));
                cx.notify();
            }
            WorkspaceShortcut::ReviewNextFile => {
                window.prevent_default();
                cx.stop_propagation();
                self.diff_pane
                    .update(cx, |pane, cx| pane.focus_next_file(cx));
            }
            WorkspaceShortcut::ReviewPrevFile => {
                window.prevent_default();
                cx.stop_propagation();
                self.diff_pane
                    .update(cx, |pane, cx| pane.focus_prev_file(cx));
            }
            WorkspaceShortcut::ReviewFoldFile => {
                window.prevent_default();
                cx.stop_propagation();
                self.diff_pane
                    .update(cx, |pane, cx| pane.toggle_focused_file_fold(cx));
            }
            WorkspaceShortcut::FilterFiles
                if self.is_dock_mode_open(RightDockMode::Diff)
                    && self.right_dock == RightDockMode::Diff =>
            {
                window.prevent_default();
                cx.stop_propagation();
                self.diff_pane
                    .update(cx, |pane, cx| pane.focus_search(window, cx));
            }
            WorkspaceShortcut::FilterFiles => {
                window.prevent_default();
                cx.stop_propagation();
                self.ensure_dock_host_screen(cx);
                if !self.is_dock_mode_open(RightDockMode::Files) {
                    self.open_files_dock(cx);
                }
                self.file_tree
                    .update(cx, |ft, cx| ft.focus_filter(window, cx));
            }
            WorkspaceShortcut::Escape => {
                if self.handle_escape_shortcut(window, cx) {
                    window.prevent_default();
                    cx.stop_propagation();
                }
            }
        }
    }

    fn handle_controller_events(&mut self, events: &[AppEvent], cx: &mut Context<Self>) {
        let mut should_scroll_bottom = false;
        let mut catalog_changed = false;
        let mut home_needs_sync = false;
        let mut banner_changed = false;
        let mut diff_needs_sync = false;

        for event in events {
            match event {
                AppEvent::SettingsChanged => {
                    apply_mesh_settings(&mut self.settings, &self.controller);
                    if let Some(view) = &self.credential_settings {
                        view.update(cx, |view, cx| view.reload(cx));
                    }
                }
                AppEvent::MeshStatusChanged(banner) => {
                    apply_mesh_settings(&mut self.settings, &self.controller);
                    home_needs_sync = true;
                    banner_changed = true;
                    self.settings.local_node_status = format_local_node_status(banner);
                }
                AppEvent::MachinesChanged => {
                    catalog_changed = true;
                    home_needs_sync = true;
                    let machines = self.controller.machines_arc();
                    self.settings.machines_count = machines.len();
                }
                AppEvent::ProjectsChanged => {
                    self.project_index =
                        ProjectsView::from_controller(&self.controller, Self::group_callback(cx));
                    catalog_changed = true;
                    home_needs_sync = true;
                    let projects = self.controller.projects_arc();
                    populate_default_collapsed_groups(
                        &projects,
                        &mut self.collapsed_groups,
                        &mut self.seen_project_groups,
                    );
                }
                AppEvent::SessionsChanged => {
                    let rows = self.controller.sessions_arc();
                    for chat in self.conversations.values_mut() {
                        if let Some(row) = rows.iter().find(|row| {
                            row.machine_id == chat.row.machine_id && row.id == chat.row.id
                        }) && row != &chat.row
                        {
                            chat.row = row.clone();
                            // A follow that ended with its session starts again once that runs.
                            if chat.shown.over && row.is_running {
                                chat.follow = None;
                            }
                        }
                    }
                    if self.screen == MainScreen::Timeline {
                        self.controller.refresh_turn_history();
                    }
                    catalog_changed = true;
                    home_needs_sync = true;
                    diff_needs_sync = true;
                    self.sync_selection_from_controller(cx);
                }
                AppEvent::UsageChanged | AppEvent::NoticesChanged => {
                    home_needs_sync = true;
                }
                AppEvent::NotesChanged => {
                    let unread = note_ids(&self.controller.notes(), Note::unread).len();
                    self.home_view
                        .update(cx, |home, cx| home.set_unread_notes(unread, cx));
                    cx.notify();
                }
                AppEvent::PromptRefused(request) => {
                    self.returned.push(Returned::Refused(request.clone()));
                    cx.notify();
                }
                AppEvent::SteerTaken(request) => {
                    self.returned.push(Returned::Taken(request.clone()));
                    cx.notify();
                }
                // The window manager shows these once for the whole app.
                AppEvent::Notify { .. } => {}
                AppEvent::TurnHistoryChanged | AppEvent::TerminalsChanged => {
                    cx.notify();
                }
                AppEvent::TranscriptUpdated {
                    machine_id,
                    session_id,
                } => {
                    home_needs_sync = true;
                    diff_needs_sync = true;
                    self.sync_selection_from_controller(cx);
                    if self.machine_id.as_deref() == Some(machine_id.as_str())
                        && self.session_id.as_deref() == Some(session_id.as_str())
                    {
                        should_scroll_bottom = true;
                    }
                }
                AppEvent::DevicesChanged => {
                    cx.notify();
                    let items: Vec<DevicePaneItem> = self
                        .controller
                        .devices()
                        .into_iter()
                        .map(DevicePaneItem::from)
                        .collect();
                    self.device_pane.update(cx, |pane, cx| {
                        pane.set_devices(items, cx);
                    });
                }
                AppEvent::DeviceFrameUpdated(frame) => {
                    match decode_frame_render_image(&frame.png_bytes) {
                        Ok(image) => {
                            let device_id = frame.device_id.clone();
                            self.device_pane.update(cx, |pane, cx| {
                                pane.set_device_screenshot(&device_id, image, cx);
                            });
                        }
                        Err(err) => {
                            let note = format!("{err}");
                            self.device_pane.update(cx, |pane, cx| {
                                pane.set_status_note(Some(note), cx);
                            });
                        }
                    }
                }
                AppEvent::VoiceChanged(voice) => {
                    apply_voice_to_settings(&mut self.settings, voice);
                    self.composer.update(cx, |composer, cx| {
                        composer.sync_voice_state(voice, cx);
                    });
                }
                AppEvent::Notice(message) => {
                    if self.settings.agent_notifications {
                        let _ = send_notification("Beep", message);
                    }
                }
                AppEvent::Error(message) => {
                    self.last_error = Some(message.clone());
                }
                AppEvent::DiffUpdated { .. } => {
                    diff_needs_sync = true;
                }
                AppEvent::WorktreesUpdated => {
                    diff_needs_sync = true;
                    if !self.new_session_mode
                        && let Some(open) = self.controller.open_session_arc()
                        && let Some(local_dir) = active_session_root(&open).filter(|p| p.exists())
                    {
                        self.terminal
                            .update(cx, |term, _| term.set_cwd(Some(local_dir)));
                    }
                    if self.is_dock_mode_open(RightDockMode::Files) {
                        self.sync_files_dock_for_active_root(true, cx);
                    }
                }
                AppEvent::FilesUpdated => {
                    let entries = self.controller.open_files();
                    let remote_root = self.controller.open_files_root();
                    let is_remote = self
                        .active_remote_file_machine_id()
                        .is_some_and(|m| self.is_remote_machine(&m))
                        || remote_root.as_deref().is_some_and(|r| !r.is_dir());
                    if !entries.is_empty()
                        && let Some(root) = remote_root
                    {
                        self.file_tree.update(cx, |pane, cx| {
                            pane.set_remote_entries(root, &entries, cx);
                        });
                    } else if is_remote && let Some(root) = remote_root {
                        self.file_tree.update(cx, |pane, cx| {
                            pane.set_remote_entries(root, &entries, cx);
                        });
                    } else if self.is_dock_mode_open(RightDockMode::Files) {
                        self.file_tree.update(cx, |pane, cx| pane.refresh(cx));
                    }
                }
                AppEvent::SessionImageLoaded { session_id, key } => {
                    if session_id.is_empty() {
                        self.session_image_cache
                            .borrow_mut()
                            .retain(|(_, k), _| k != key);
                    } else {
                        self.session_image_cache
                            .borrow_mut()
                            .remove(&(session_id.clone(), key.clone()));
                    }

                    let matched_pending = self
                        .pending_preview_image
                        .as_ref()
                        .filter(|(_, pending_sid, pending_key)| {
                            (session_id.is_empty() || pending_sid == session_id)
                                && pending_key == key
                        })
                        .map(|(_, pending_sid, pending_key)| {
                            (pending_sid.clone(), pending_key.clone())
                        });

                    if let Some((pending_sid, pending_key)) = matched_pending
                        && let Some(bytes) = self
                            .controller
                            .session_image_full_bytes(&pending_sid, &pending_key)
                    {
                        if let Some(id) = self.pending_image_tab.take() {
                            if let Some(file) = self.files.get_mut(&id)
                                && let Some(LocalFilePreview::Image {
                                    image,
                                    bytes: stored,
                                    ..
                                }) = &mut file.file_preview
                                && let Ok(full) = decode_frame_render_image(&bytes)
                            {
                                *image = full;
                                *stored = Arc::from(bytes.as_ref());
                                cx.notify();
                            }
                        } else {
                            self.open_image_preview_from_bytes(
                                format!("image-{pending_key}.png"),
                                &pending_key,
                                &bytes,
                                cx,
                            );
                        }
                        self.pending_preview_image = None;
                    }
                }
            }
        }

        if diff_needs_sync {
            self.sync_diff_pane(cx);
        }

        if home_needs_sync {
            if self.screen == MainScreen::Home {
                self.sync_home_view(banner_changed, cx);
            } else {
                self.home_view_dirty = true;
            }
        }

        if catalog_changed || banner_changed {
            self.resolve_pending_window(cx);
        }
        if catalog_changed && self.palette_modal.read(cx).is_open() {
            let projects = (*self.controller.projects_arc()).to_vec();
            let sessions = (*self.controller.sessions_arc()).to_vec();
            self.palette_modal.update(cx, |palette, cx| {
                palette.set_catalog(projects, sessions, cx);
            });
        }

        if should_scroll_bottom {
            let force_pin = std::mem::replace(&mut self.chat_pin_next_transcript, false);
            if force_pin || self.is_chat_near_bottom() {
                self.pin_chat_scroll_to_bottom();
            }
        }
        cx.notify();
    }

    fn sync_home_view(&mut self, banner_changed: bool, cx: &mut Context<Self>) {
        if self.screen != MainScreen::Home {
            self.home_view_dirty = true;
            return;
        }
        let rev = self.controller.snapshot_revision();
        if !banner_changed && !self.home_view_dirty && rev == self.synced_home_snapshot_rev {
            return;
        }
        self.home_view_dirty = false;
        self.synced_home_snapshot_rev = rev;
        let data = HomeViewData {
            banner: self.controller.banner(),
            machines: self.controller.machines_arc(),
            projects: self.controller.projects_arc(),
            sessions: self.controller.sessions_arc(),
            usage: self.controller.usage_arc(),
            forge_notices: self.controller.forge_notices_arc(),
            pairing_qr: self
                .pairing_qr
                .clone()
                .filter(|_| self.pairing_target == beep_controller::PairingTarget::Phone),
            pairing_ticket: self
                .pairing_ticket
                .clone()
                .filter(|_| self.pairing_target == beep_controller::PairingTarget::Phone),
        };
        self.home_view.update(cx, |hv, cx| {
            hv.sync_data(data, cx);
        });
    }

    fn sync_selection_from_controller(&mut self, cx: &mut Context<Self>) {
        if self.new_session_mode {
            return;
        }

        if let Some(open) = self.controller.open_session_arc() {
            let changed = self.machine_id.as_deref() != Some(open.row.machine_id.as_str())
                || self.session_id.as_deref() != Some(open.row.id.as_str());
            let open_root = active_session_root(&open);
            let machine_id = open.row.machine_id.clone();
            let session_id = open.row.id.clone();
            self.switch_session_tabs(&machine_id, &session_id, cx);
            if let Some(ref pid) = open.row.project_id {
                self.project_id = Some(pid.clone());
            }
            if changed {
                self.worktree_menu_open = false;
                if let Some(cwd) = open_root.filter(|p| p.exists()) {
                    self.terminal.update(cx, |term, _| term.set_cwd(Some(cwd)));
                }
                if self.is_dock_mode_open(RightDockMode::Files) {
                    self.sync_files_dock_for_active_root(true, cx);
                }
                self.composer.update(cx, |composer, cx| {
                    composer.set_target(
                        ComposerTarget::Existing {
                            machine_id,
                            session_id,
                        },
                        cx,
                    );
                });
                self.sync_diff_pane(cx);
            }
            return;
        }

        if self.session_id.is_none()
            && let Some((machine_id, session_id, project_id)) =
                self.controller.sessions_arc().first().map(|first| {
                    (
                        first.machine_id.clone(),
                        first.id.clone(),
                        first.project_id.clone(),
                    )
                })
        {
            self.switch_session_tabs(&machine_id, &session_id, cx);
            if self.project_id.is_none() {
                self.project_id = project_id;
            }
            self.controller.select_session(machine_id, session_id);
            self.sync_diff_pane(cx);
        }
    }
}

struct DeviceStream {
    machine: String,
    device: String,
    _task: gpui_kit::Task<()>,
}

impl BeepWorkspace {
    fn sync_device_stream(&mut self, window: &Window, cx: &mut Context<Self>) {
        let pane = self.device_pane.read(cx);
        let Some(selected) = pane.selected_device().filter(|d| {
            d.booted
                && pane.is_open()
                && self.screen == MainScreen::Session
                && self.is_dock_mode_open(RightDockMode::Devices)
                && window.is_visible()
        }) else {
            self.device_stream = None;
            return;
        };
        if self
            .device_stream
            .as_ref()
            .is_some_and(|s| s.machine == selected.machine_id && s.device == selected.id)
        {
            return;
        }
        let machine = selected.machine_id.clone();
        let device = selected.id.clone();
        self.device_stream = None;
        let Some(mut frames) = self
            .controller
            .follow_device(machine.clone(), device.clone())
        else {
            return;
        };
        let pane = self.device_pane.clone();
        let target = device.clone();
        let task = cx.spawn(async move |_, cx| {
            while let Some(frame) = frames.recv().await {
                let decoded = cx
                    .background_executor()
                    .spawn(async move { decode_frame_render_image(&frame?.png_bytes) })
                    .await;
                pane.update(cx, |pane, cx| {
                    if pane.selected_device_id() != Some(target.as_str()) {
                        return;
                    }
                    match decoded {
                        Ok(image) => pane.set_device_screenshot(&target, image, cx),
                        Err(error) => pane
                            .set_status_note(Some(format!("{error}. Refresh to reconnect.")), cx),
                    }
                });
            }
        });
        self.device_stream = Some(DeviceStream {
            machine,
            device,
            _task: task,
        });
    }
}

impl Render for BeepWorkspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Settings is a sheet, so the screen it was opened from draws under it.
        let open = self.screen;
        if open == MainScreen::Settings {
            self.screen = self.settings_over;
        }
        let window = self.render_window(open == MainScreen::Settings, window, cx);
        self.screen = open;

        window
    }
}

impl BeepWorkspace {
    fn render_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let palette = &BeepPalette::current(cx);
        let credentials = self.credential_settings(window, cx);
        let routines = self.settings_routines(window, cx);
        let usage = self.settings_usage(window, cx);
        let workspace = cx.entity().downgrade();
        let sheet = render_settings_view(SettingsViewProps {
            credentials,
            routines,
            usage,
            state: &self.settings,
            palette,
            handlers: SettingsHandlers {
                on_select_section: Rc::new({
                    let workspace = workspace.clone();
                    move |section, _, cx| {
                        let _ = workspace.update(cx, |this, cx| {
                            this.settings_section = section;
                            this.settings.active_section = section;
                            cx.notify();
                        });
                    }
                }),
                on_set_look: Rc::new({
                    let workspace = workspace.clone();
                    move |skin, dark, _, cx| {
                        let _ = workspace.update(cx, |this, cx| {
                            this.set_look(skin, dark, cx);
                        });
                    }
                }),
                on_toggle_hide_sidebar: Rc::new({
                    let workspace = workspace.clone();
                    move |enabled, _, cx| {
                        let _ = workspace.update(cx, |this, cx| {
                            this.settings.hide_sidebar_in_chats = enabled;
                            this.save_preferences(cx);
                            cx.notify();
                        });
                    }
                }),
                on_set_panel: Rc::new({
                    let workspace = workspace.clone();
                    move |panel, _, cx| {
                        let _ = workspace.update(cx, |this, cx| this.set_panel_dock(panel, cx));
                    }
                }),
                on_toggle_launch_at_login: Rc::new({
                    let workspace = workspace.clone();
                    move |enabled, _, cx| {
                        let _ = workspace.update(cx, |this, cx| {
                            this.set_launch_at_login(enabled, cx);
                        });
                    }
                }),
                on_toggle_notifications: Rc::new({
                    let workspace = workspace.clone();
                    move |enabled, _, cx| {
                        let _ = workspace.update(cx, |this, cx| {
                            this.settings.agent_notifications = enabled;
                            this.save_preferences(cx);
                            cx.notify();
                        });
                    }
                }),
                on_toggle_forge_notifications: Rc::new({
                    let workspace = workspace.clone();
                    move |enabled, _, cx| {
                        let _ = workspace.update(cx, |this, cx| {
                            this.settings.forge_notifications = enabled;
                            this.controller.set_forge_notes(enabled);
                            this.save_preferences(cx);
                            cx.notify();
                        });
                    }
                }),
                on_toggle_node_auto_update: Rc::new({
                    let workspace = workspace.clone();
                    move |enabled, _, cx| {
                        let _ = workspace.update(cx, |this, cx| {
                            this.settings.node_auto_update = enabled;
                            this.apply_node_updates(cx);
                        });
                    }
                }),
                on_toggle_developer: Rc::new({
                    let workspace = workspace.clone();
                    move |enabled, _, cx| {
                        let _ = workspace.update(cx, |this, cx| {
                            this.settings.developer = enabled;
                            this.apply_node_updates(cx);
                        });
                    }
                }),
                on_toggle_window_restoration: Some(Rc::new({
                    let workspace = workspace.clone();
                    move |enabled, _, cx| {
                        let _ = workspace.update(cx, |this, cx| {
                            this.settings.window_restoration = enabled;
                            cx.emit(WorkspaceWindowEvent::Restore(enabled));
                            this.save_preferences(cx);
                            cx.notify();
                        });
                    }
                })),
                on_toggle_zdr_only: Some(Rc::new({
                    let workspace = workspace.clone();
                    move |enabled, _, cx| {
                        let _ = workspace.update(cx, |this, cx| {
                            this.controller
                                .update_desktop_setting(DesktopSetting::FlshZdr(enabled));
                            cx.notify();
                        });
                    }
                })),
                on_shared: Rc::new({
                    let controller = self.controller.clone();
                    move |setting| controller.update_desktop_setting(setting)
                }),
                on_shortcuts: Some(Rc::new({
                    let workspace = workspace.clone();
                    move |window, cx| {
                        let _ = workspace.update(cx, |this, cx| {
                            this.shortcuts_sheet
                                .update(cx, |sheet, cx| sheet.open(window, cx));
                        });
                    }
                })),
                on_machines: Some(Rc::new({
                    let workspace = workspace.clone();
                    move |_, cx| {
                        let _ = workspace
                            .update(cx, |this, cx| this.navigate(MainScreen::Machines, cx));
                    }
                })),
                on_language: Some(Rc::new({
                    let controller = self.controller.clone();
                    move |language| {
                        controller.update_desktop_setting(DesktopSetting::Language(language))
                    }
                })),
                on_toggle_push_to_talk: Some(Rc::new({
                    let workspace = workspace.clone();
                    move |enabled, _, cx| {
                        let _ = workspace.update(cx, |this, cx| {
                            this.settings.push_to_talk = enabled;
                            this.save_preferences(cx);
                            cx.notify();
                        });
                    }
                })),
                on_open_data_folder: Some(Rc::new({
                    let workspace = workspace.clone();
                    move |folder, _, cx| {
                        if let Err(err) = open_external(&folder.to_string_lossy()) {
                            let _ = workspace.update(cx, |this, cx| {
                                this.last_error = Some(format!("{err}"));
                                cx.notify();
                            });
                        }
                    }
                })),
                on_plugins: Some(Rc::new({
                    let workspace = workspace.clone();
                    move |_, cx| {
                        let _ = workspace.update(cx, |this, cx| {
                            let dir = this.controller.paths().root().join("plugins");
                            let view = cx.new(|cx| crate::plugin_view::PluginView::new(dir, cx));
                            this.workspace_dialog = Some(WorkspaceDialog::Panel {
                                title: "Plugins".into(),
                                view: view.into(),
                                width: PANEL_WIDTH_PX,
                            });
                            cx.notify();
                        });
                    }
                })),
                on_manage: Some(Rc::new({
                    let workspace = workspace.clone();
                    move |window, cx| {
                        let _ = workspace.update(cx, |this, cx| {
                            let skills = this.settings.active_section == SettingsSection::Skills;
                            let view = cx.new(|cx| {
                                crate::shared_settings::SharedSettings::new(
                                    this.controller.clone(),
                                    skills,
                                    window,
                                    cx,
                                )
                            });
                            this.workspace_dialog = Some(WorkspaceDialog::Panel {
                                title: SharedString::from(if skills {
                                    "Skill libraries"
                                } else {
                                    "Agent defaults and routing"
                                }),
                                view: view.into(),
                                width: PANEL_WIDTH_PX,
                            });
                            cx.notify();
                        });
                    }
                })),
                on_sign_in: Some(Rc::new({
                    let workspace = workspace.clone();
                    move |window, cx| {
                        let _ = workspace.update(cx, |this, cx| {
                            let view = cx.new(|cx| {
                                crate::sign_in_view::SignInView::new(
                                    this.controller.clone(),
                                    window,
                                    cx,
                                )
                            });
                            this.workspace_dialog = Some(WorkspaceDialog::Panel {
                                title: "Agent sign-in".into(),
                                view: view.into(),
                                width: PANEL_WIDTH_PX,
                            });
                            cx.notify();
                        });
                    }
                })),
                on_report: Some(Rc::new({
                    let workspace = workspace.clone();
                    move |window, cx| {
                        let _ = workspace.update(cx, |this, cx| {
                            let view = cx.new(|cx| {
                                crate::report_view::ReportView::new(
                                    this.controller.clone(),
                                    window,
                                    cx,
                                )
                            });
                            this.workspace_dialog = Some(WorkspaceDialog::Panel {
                                title: "Report a problem".into(),
                                view: view.into(),
                                width: PANEL_WIDTH_PX,
                            });
                            cx.notify();
                        });
                    }
                })),
                on_edit_instructions: Some(Rc::new({
                    let workspace = workspace.clone();
                    move |window, cx| {
                        let _ = workspace.update(cx, |this, cx| {
                            let Some(history) = this.controller.instructions_history() else {
                                this.last_error =
                                    Some("Instructions require a live workspace".into());
                                cx.notify();
                                return;
                            };
                            let text = history
                                .first()
                                .map(|(_, text)| text.clone())
                                .unwrap_or_default();
                            let input =
                                cx.new(|cx| TextareaState::new(window, cx).default_value(text));
                            input.update(cx, |state, cx| state.focus(window, cx));
                            this.workspace_dialog = Some(WorkspaceDialog::Instructions {
                                input,
                                history,
                                saving: false,
                                error: None,
                            });
                            cx.notify();
                        });
                    }
                })),
                on_choose_save_folder: Some(Rc::new({
                    let workspace = workspace.clone();
                    move |window, cx| {
                        let paths = cx.prompt_for_paths(gpui_kit::PathPromptOptions {
                            files: false,
                            directories: true,
                            multiple: false,
                            prompt: Some("Save files to".into()),
                        });
                        let workspace = workspace.clone();
                        window
                            .spawn(cx, async move |cx| {
                                let Ok(Ok(Some(picked))) = paths.await else {
                                    return;
                                };
                                let Some(folder) = picked.into_iter().next() else {
                                    return;
                                };
                                let _ = workspace.update(cx, |this, cx| {
                                    this.settings.save_folder = Some(folder);
                                    this.settings.save_folder_picked = true;
                                    this.save_preferences(cx);
                                    cx.notify();
                                });
                            })
                            .detach();
                    }
                })),
                on_reset_save_folder: Some(Rc::new({
                    let workspace = workspace.clone();
                    move |_, cx| {
                        let _ = workspace.update(cx, |this, cx| {
                            this.settings.save_folder = dirs::download_dir();
                            this.settings.save_folder_picked = false;
                            this.save_preferences(cx);
                            cx.notify();
                        });
                    }
                })),
                on_toggle_use_computer: Some(Rc::new({
                    let workspace = workspace.clone();
                    move |enabled, _, cx| {
                        let _ = workspace.update(cx, |this, cx| {
                            this.settings.use_computer = enabled;
                            this.save_preferences(cx);
                            cx.notify();
                        });
                    }
                })),
            },
        });

        div()
            .id("settings-scrim")
            .absolute()
            .inset_0()
            .occlude()
            .bg(gpui_kit::black().opacity(0.45))
            .flex()
            .items_center()
            .justify_center()
            .on_click(cx.listener(|this, _, window, cx| {
                this.step_back_retaining_forward(NavEntry::Home(HomeTab::Board), window, cx);
            }))
            .child(sheet)
            .into_any_element()
    }

    fn render_window(
        &mut self,
        settings_open: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.sync_device_stream(window, cx);
        self.sync_side_follows(cx);
        self.slide_sidebar(self.sidebar_hidden(), cx);
        // A drawing never goes to a conversation opened under it.
        if let Some(WorkspaceDialog::Draw { target, .. }) = &self.workspace_dialog
            && self.composer.read(cx).target() != target
        {
            self.workspace_dialog = None;
        }
        self.sync_on_screen(window);
        self.give_back_returned(window, cx);
        let palette = BeepPalette::current(cx);
        let banner = self.controller.banner();
        for (&id, viewer) in &self.viewers {
            if let Some(html) = &viewer.html {
                let visible = !matches!(banner, MeshBanner::Unpaired)
                    && self.screen == MainScreen::Session
                    && self.is_dock_mode_open(RightDockMode::Document(id));
                html.update(cx, |pane, cx| pane.sync_visibility(visible, cx));
            }
        }
        if matches!(banner, MeshBanner::Unpaired) {
            let setup = self.first_run.get_or_insert_with(|| {
                cx.new(|cx| crate::first_run::FirstRun::new(self.controller.clone(), window, cx))
            });
            return div().size_full().child(setup.clone()).into_any_element();
        }
        self.first_run = None;
        if self.screen == MainScreen::Session && std::mem::take(&mut self.reopen_due) {
            cx.defer_in(window, Self::reopen_tabs);
        }
        let machines = self.controller.machines_arc();
        let projects = self.controller.projects_arc();
        let sessions = self.controller.sessions_arc();
        let forge_notices = self.controller.forge_notices_arc();
        let terminals = self.controller.terminals_arc();
        let open_session = self.controller.open_session_arc();
        let open_diff = self.controller.open_diff_arc();
        let snapshot_rev = self.controller.snapshot_revision();
        let session_rev = self.controller.session_revision();

        let needs_draft_defaults = (self.screen == MainScreen::Session
            && (self.new_session_mode || open_session.is_none()))
            || (self.screen == MainScreen::Projects && self.projects_view_selection.is_some());
        let (draft_machine_name, draft_agent_owned) = if needs_draft_defaults {
            let (draft_machine_id, agent, _) = self.composer.read(cx).new_session_defaults();
            let machine = machines
                .iter()
                .find(|m| m.id == draft_machine_id)
                .or_else(|| machines.iter().find(|m| m.is_local))
                .or_else(|| machines.first());
            (machine.map(|m| m.name.as_str()), agent)
        } else {
            (None, String::new())
        };

        self.settings.active_section = self.settings_section;
        self.settings.machines_count = machines.len();

        let draft_project_name = self
            .project_id
            .as_deref()
            .and_then(|pid| projects.iter().find(|p| p.id == pid).map(|p| p.label()));

        if self.cached_attention_rev != Some(snapshot_rev) {
            self.cached_attention_count = compute_attention_count(&sessions, &forge_notices);
            self.cached_attention_rev = Some(snapshot_rev);
        }
        let attention_count = self.cached_attention_count;
        let notes = self.controller.notes();
        let unread_notes = notes.iter().filter(|note| note.unread()).count();

        let active_detail = if self.screen == MainScreen::Timeline {
            open_session.as_deref()
        } else {
            (!self.new_session_mode)
                .then_some(open_session.as_deref())
                .flatten()
        };
        let dock_visible_on_screen = self.right_dock != RightDockMode::Closed
            && (self.screen == MainScreen::Session
                || (self.screen == MainScreen::Timeline
                    && self.timeline_state.split != TimelineSplit::None
                    && active_detail.is_some()));
        if dock_visible_on_screen && active_detail.is_some() {
            if session_rev != self.cached_artifacts_rev
                || self.cached_artifacts_project_id != self.project_id
            {
                let base_cwd = self
                    .project_id
                    .as_deref()
                    .and_then(|pid| projects.iter().find(|p| p.id == pid))
                    .and_then(|p| p.local_path.as_deref())
                    .filter(|p| p.exists());
                self.cached_artifacts = extract_session_artifacts(active_detail, base_cwd);
                self.cached_artifacts_rev = session_rev;
                self.cached_artifacts_project_id = self.project_id.clone();
            }
            if (snapshot_rev, session_rev) != self.cached_subagents_revs {
                self.cached_subagents_count = match active_detail {
                    Some(detail) => sessions
                        .iter()
                        .filter(|row| row.parent_id.as_deref() == Some(detail.row.id.as_str()))
                        .count(),
                    None => 0,
                };
                self.cached_subagents_revs = (snapshot_rev, session_rev);
            }
        }
        let selected_project_for_sidebar = match self.screen {
            MainScreen::Projects => self.projects_view_selection.as_deref(),
            MainScreen::Session => self.project_id.as_deref(),
            _ => None,
        };

        let viewport = window.viewport_size();
        let win_w = f32::from(viewport.width);
        let win_h = f32::from(viewport.height);
        let effective_sidebar_w = clamp_sidebar_width(self.sidebar_width_px);
        let effective_right_dock_w = if win_w > 1.0 {
            clamp_right_dock_width(self.right_dock_width_px, win_w)
        } else {
            self.right_dock_width_px.max(RIGHT_DOCK_MIN_WIDTH_PX)
        };
        let effective_right_bottom_h = if win_h > 1.0 {
            clamp_right_bottom_height(self.right_bottom_height_px, win_h)
        } else {
            self.right_bottom_height_px.max(RIGHT_BOTTOM_MIN_HEIGHT_PX)
        };
        let any_preview_open = self.right_dock != RightDockMode::Closed
            && (self.right_dock.is_preview()
                || self
                    .right_bottom_dock
                    .is_some_and(RightDockMode::is_preview));

        let workspace = cx.entity().downgrade();
        let toggle = |popover| -> TopBarAction {
            let workspace = workspace.clone();
            Rc::new(move |_, cx| {
                let _ = workspace.update(cx, |this, cx| this.toggle_top_bar_popover(popover, cx));
            })
        };
        let usage_open = self.top_bar_popover == Some(TopBarPopover::Usage);
        let notifications_open = self.top_bar_popover == Some(TopBarPopover::Notifications);
        let sidebar_handlers = SidebarHandlers {
            on_navigate: Rc::new({
                let workspace = workspace.clone();
                move |screen, window, cx| {
                    let _ = workspace.update(cx, |this, cx| {
                        if screen == MainScreen::Terminals {
                            this.open_terminals_view(window, cx);
                        } else {
                            this.navigate(screen, cx);
                        }
                    });
                }
            }),
            on_open_palette: Rc::new({
                let workspace = workspace.clone();
                move |window, cx| {
                    let _ = workspace.update(cx, |this, cx| {
                        this.toggle_command_palette(window, cx);
                    });
                }
            }),
            on_toggle_sidebar: Rc::new({
                let workspace = workspace.clone();
                move |_, cx| {
                    let _ = workspace.update(cx, |this, cx| {
                        this.toggle_sidebar(cx);
                    });
                }
            }),
            on_new_session: Rc::new({
                let workspace = workspace.clone();
                move |_, cx| {
                    let _ = workspace.update(cx, |this, cx| {
                        this.enter_new_session_mode(None, cx);
                    });
                }
            }),
            on_add_project: Rc::new({
                let workspace = workspace.clone();
                move |window, cx| {
                    let _ = workspace.update(cx, |this, cx| {
                        this.add_project(window, cx);
                    });
                }
            }),
            on_add_machine: Rc::new({
                let workspace = workspace.clone();
                move |_, cx| {
                    let _ = workspace.update(cx, |this, cx| {
                        this.navigate(MainScreen::Machines, cx);
                        if this.pairing_ticket.is_none()
                            || this.pairing_target != beep_controller::PairingTarget::Node
                        {
                            this.request_invitation(beep_controller::PairingTarget::Node, cx);
                        }
                    });
                }
            }),
            on_select_project: Rc::new({
                let workspace = workspace.clone();
                move |project_id, window, cx| {
                    let _ = workspace.update(cx, |this, cx| {
                        if let Some(pid) = project_id {
                            this.select_or_detach(pid, window, cx);
                        } else {
                            this.navigate(MainScreen::Projects, cx);
                        }
                    });
                }
            }),
            on_toggle_group: Rc::new({
                let workspace = workspace.clone();
                move |group_key, _, cx| {
                    let _ = workspace.update(cx, |this, cx| {
                        this.toggle_project_group(group_key, cx);
                    });
                }
            }),
            on_select_machine: Rc::new({
                let workspace = workspace.clone();
                move |machine_id, _, cx| {
                    let _ = workspace.update(cx, |this, cx| {
                        this.open_machine_view(machine_id, cx);
                    });
                }
            }),
            project_menus: Some(self.project_menus(cx)),
        };

        let on_project = self.screen == MainScreen::Projects;
        self.composer
            .update(cx, |composer, cx| composer.set_compact(on_project, cx));
        let center_pane = match self.screen {
            MainScreen::Home => self.home_view.clone().into_any_element(),
            MainScreen::Terminals => {
                let terminal = self.active_terminal();
                let terminal_pane = terminal.read(cx).is_open().then(|| terminal.clone());

                render_terminals_view(TerminalsViewProps {
                    terminals: &terminals,
                    machines: &machines,
                    selected_terminal_id: self.selected_terminal_id.as_deref(),
                    local_running: self.terminal.read(cx).is_running(),
                    terminal_pane,
                    palette: &palette,
                    handlers: TerminalsViewHandlers {
                        on_select_terminal: Rc::new({
                            let workspace = workspace.clone();
                            move |terminal_id, window, cx| {
                                let _ = workspace.update(cx, |this, cx| {
                                    if let Some(row) = this
                                        .controller
                                        .terminals()
                                        .into_iter()
                                        .find(|row| row.id == terminal_id)
                                    {
                                        this.attach_terminal(row, window, cx);
                                    }
                                    cx.notify();
                                });
                            }
                        }),
                        on_new_local_terminal: Rc::new({
                            let workspace = workspace.clone();
                            move |window, cx| {
                                let _ = workspace.update(cx, |this, cx| {
                                    this.open_local_terminal(window, cx);
                                });
                            }
                        }),
                        on_close_terminal: Rc::new({
                            let workspace = workspace.clone();
                            move |id, window, cx| {
                                let _ = workspace.update(cx, |this, cx| {
                                    this.close_listed_terminal(id, window, cx)
                                });
                            }
                        }),
                        on_create_machine_terminal: Some(Rc::new({
                            let workspace = workspace.clone();
                            move |machine, window, cx| {
                                let _ = workspace.update(cx, |this, cx| {
                                    let rx = this.controller.create_terminal(machine);
                                    cx.spawn_in(window, async move |weak, cx| {
                                        let Ok(result) = rx.await else { return };
                                        let _ = weak.update_in(cx, |this, window, cx| {
                                            match result {
                                                Ok(row) if this.screen == MainScreen::Terminals => {
                                                    this.attach_terminal(row, window, cx)
                                                }
                                                Ok(_) => {}
                                                Err(error) => {
                                                    this.last_error = Some(format!("{error:#}"))
                                                }
                                            }
                                            cx.notify();
                                        });
                                    })
                                    .detach();
                                });
                            }
                        })),
                    },
                })
            }
            MainScreen::Timeline => {
                let usage = self.controller.usage_arc();
                let timeline_pane = render_timeline_view(TimelineViewProps {
                    history: Some(&self.controller.timeline_history()),
                    sessions: &sessions,
                    projects: &projects,
                    open_session: open_session.as_deref(),
                    usage: &usage,
                    unread_notes,
                    usage_open,
                    notifications_open,
                    on_open_usage: Some(toggle(TopBarPopover::Usage)),
                    on_open_notifications: Some(toggle(TopBarPopover::Notifications)),
                    filter: self.timeline_state.filter,
                    density: self.timeline_state.density,
                    split: self.timeline_state.split,
                    selected_turn_key: self.timeline_state.selected_turn_key.as_deref(),
                    window_anchor_ms: self.timeline_state.window_anchor_ms,
                    v_scroll: &self.timeline_state.v_scroll,
                    h_scroll: &self.timeline_state.h_scroll,
                    focus_handle: Some(&self.timeline_state.focus_handle),
                    now_ms: None,
                    palette: &palette,
                    handlers: TimelineViewHandlers {
                        on_set_filter: Rc::new({
                            let workspace = workspace.clone();
                            move |filter, window, cx| {
                                let _ = workspace.update(cx, |this, cx| {
                                    this.timeline_state.filter = filter;
                                    this.timeline_state.focus_handle.focus(window, cx);
                                    cx.notify();
                                });
                            }
                        }),
                        on_set_density: Rc::new({
                            let workspace = workspace.clone();
                            move |density, window, cx| {
                                let _ = workspace.update(cx, |this, cx| {
                                    this.timeline_state.set_density(density);
                                    this.timeline_state.focus_handle.focus(window, cx);
                                    cx.notify();
                                });
                            }
                        }),
                        on_set_split: Rc::new({
                            let workspace = workspace.clone();
                            move |split, window, cx| {
                                let _ = workspace.update(cx, |this, cx| {
                                    this.timeline_state.split = split;
                                    this.timeline_state.focus_handle.focus(window, cx);
                                    cx.notify();
                                });
                            }
                        }),
                        on_jump_now: Rc::new({
                            let workspace = workspace.clone();
                            move |window, cx| {
                                let _ = workspace.update(cx, |this, cx| {
                                    this.timeline_state.jump_to_now();
                                    this.timeline_state.focus_handle.focus(window, cx);
                                    cx.notify();
                                });
                            }
                        }),
                        on_open_session: Rc::new({
                            let workspace = workspace.clone();
                            move |machine_id, session_id, turn_key, anchor_ms, _, cx| {
                                let _ = workspace.update(cx, |this, cx| {
                                    this.select_timeline_session(
                                        machine_id, session_id, turn_key, anchor_ms, cx,
                                    );
                                });
                            }
                        }),
                        on_key_down: Some(Rc::new({
                            let workspace = workspace.clone();
                            move |event, window, cx| {
                                let _ = workspace.update(cx, |this, cx| {
                                    this.dispatch_timeline_key(event, window, cx);
                                });
                            }
                        })),
                    },
                });

                match (self.timeline_state.split, open_session.as_deref()) {
                    (TimelineSplit::None, _) | (_, None) => timeline_pane,
                    (split_mode, Some(open_detail)) => {
                        let chat_find_query_owned =
                            self.chat_find_input.read(cx).value().to_string();
                        let find_matches =
                            if self.chat_find_open && !chat_find_query_owned.trim().is_empty() {
                                find_matching_visible_entry_indices(
                                    &open_detail.entries,
                                    self.show_all_entries,
                                    &chat_find_query_owned,
                                )
                            } else {
                                Vec::new()
                            };
                        let find_bar = self.chat_find_open.then(|| {
                            self.render_chat_find_bar(
                                &chat_find_query_owned,
                                self.chat_find_match_idx,
                                find_matches.len(),
                                &palette,
                                cx,
                            )
                        });
                        let active_find_query = self
                            .chat_find_open
                            .then_some(chat_find_query_owned.as_str())
                            .filter(|q| !q.trim().is_empty());

                        let dock_width = if split_mode == TimelineSplit::SplitRight {
                            effective_right_dock_w.min(380.0)
                        } else {
                            effective_right_dock_w
                        };
                        let dock_el = self.render_active_right_dock(
                            active_detail,
                            &projects,
                            &sessions,
                            open_diff.as_deref(),
                            dock_width,
                            effective_right_bottom_h,
                            self.right_dock_zoomed,
                            &palette,
                            cx,
                        );

                        let mut inspector_pane = div()
                            .flex_1()
                            .min_w_0()
                            .min_h_0()
                            .flex()
                            .flex_row()
                            .overflow_hidden();

                        if self.right_dock_zoomed
                            && let Some(zoomed_dock) = dock_el
                        {
                            inspector_pane = inspector_pane.child(zoomed_dock);
                        } else {
                            let (resolve_image, on_open_image) =
                                self.build_chat_image_callbacks(Some(open_detail), &workspace);
                            let split_chat = render_chat_pane(ChatPaneProps {
                                detail: open_session.as_deref(),
                                draft_project_name,
                                draft_machine_name,
                                draft_agent: Some(draft_agent_owned.as_str()),
                                new_session_mode: false,
                                start: None,
                                dock_open: self.right_dock_open() || self.top_dock_tabs.is_empty(),
                                diff_open: self.is_dock_mode_open(RightDockMode::Diff),
                                files_open: self.is_dock_mode_open(RightDockMode::Files),
                                devices_open: self.is_dock_mode_open(RightDockMode::Devices),
                                terminal_open: self.is_dock_mode_open(RightDockMode::Terminal),
                                preview_open: any_preview_open,
                                todos_expanded: self.todos_expanded,
                                show_all_entries: self.show_all_entries,
                                show_header: true,
                                find_bar,
                                find_query: active_find_query,
                                tool_fold_override: self.tool_fold_state,
                                last_error: self.last_error.as_deref(),
                                scroll_handle: &self.chat_scroll,
                                composer_element: self.composer.clone().into_any_element(),
                                palette: &palette,
                                resolve_image,
                                on_open_image,
                                handlers: Self::build_chat_handlers(&workspace),
                            });
                            let split_chat_col = div()
                                .id("timeline-chat-drop-column")
                                .flex_1()
                                .min_w_0()
                                .min_h_0()
                                .h_full()
                                .flex()
                                .flex_col()
                                .on_drop(cx.listener(
                                    |this, paths: &gpui_kit::ExternalPaths, window, cx| {
                                        this.composer.update(cx, |composer, cx| {
                                            if composer.attach_external_paths(paths.paths(), cx) > 0
                                            {
                                                composer.focus_input(window, cx);
                                            }
                                        });
                                    },
                                ))
                                .child(split_chat);
                            inspector_pane = match self.settings.skin {
                                Skin::Calm => inspector_pane
                                    .pr(px(SHEET_INSET_PX))
                                    .pb(px(SHEET_INSET_PX))
                                    .child(
                                        split_chat_col
                                            .overflow_hidden()
                                            .rounded(px(RADIUS_MD))
                                            .border_1()
                                            .border_color(palette.border),
                                    ),
                                _ => inspector_pane.child(split_chat_col),
                            };
                            if let Some(dock_el) = dock_el {
                                inspector_pane = inspector_pane
                                    .child(self.render_vertical_splitter(
                                        "timeline-right-dock-splitter",
                                        ResizeAxis::RightDock,
                                        false,
                                        &palette,
                                        cx,
                                    ))
                                    .child(dock_el);
                            }
                        }

                        if split_mode == TimelineSplit::SplitBottom {
                            div()
                                .flex_1()
                                .min_w_0()
                                .h_full()
                                .flex()
                                .flex_col()
                                .overflow_hidden()
                                .child(
                                    div()
                                        .w_full()
                                        .h(gpui_kit::relative(0.48))
                                        .min_h(px(200.0))
                                        .flex_shrink_0()
                                        .overflow_hidden()
                                        .child(timeline_pane),
                                )
                                .child(div().w_full().h(px(1.0)).flex_shrink_0().bg(palette.border))
                                .child(inspector_pane)
                                .into_any_element()
                        } else {
                            div()
                                .flex_1()
                                .min_w_0()
                                .h_full()
                                .flex()
                                .flex_row()
                                .overflow_hidden()
                                .child(
                                    div()
                                        .h_full()
                                        .w(gpui_kit::relative(0.52))
                                        .min_w(px(340.0))
                                        .flex_shrink_0()
                                        .overflow_hidden()
                                        .child(timeline_pane),
                                )
                                .child(div().h_full().w(px(1.0)).flex_shrink_0().bg(palette.border))
                                .child(inspector_pane)
                                .into_any_element()
                        }
                    }
                }
            }
            MainScreen::Projects => {
                let usage = self.controller.usage_arc();
                let scoped_project = self
                    .projects_view_selection
                    .as_deref()
                    .and_then(|pid| projects.iter().find(|p| p.id == pid));

                // The page has the one message field, set to start an agent in its project.
                let project_composer = scoped_project.map(|project| {
                    let target = ComposerTarget::NewDraft {
                        project_id: Some(project.id.clone()),
                        cwd: project_cwd(&self.controller, Some(&project.id)),
                    };
                    self.composer
                        .update(cx, |composer, cx| composer.set_target(target, cx));
                    self.composer.clone().into_any_element()
                });

                self.project_index.render(ProjectsViewProps {
                    menus: Some(self.project_menus(cx)),
                    projects: &projects,
                    sessions: &sessions,
                    forge_notices: &forge_notices,
                    machines: &machines,
                    selected_project: scoped_project,
                    active_tab: self.project_tab,
                    show_subagents: self.project_show_subagents,
                    top_bar: TopBarCluster {
                        usage: Some(&usage),
                        bell_count: unread_notes,
                        usage_open,
                        notifications_open,
                        on_toggle_usage: toggle(TopBarPopover::Usage),
                        on_toggle_notifications: toggle(TopBarPopover::Notifications),
                    },
                    composer: project_composer,
                    palette: &palette,
                    on_select_project: Rc::new({
                        let workspace = workspace.clone();
                        move |project_id, window, cx| {
                            let _ = workspace.update(cx, |this, cx| {
                                this.select_or_detach(project_id, window, cx);
                            });
                        }
                    }),
                    on_select_tab: Some(Rc::new({
                        let workspace = workspace.clone();
                        move |tab, _, cx| {
                            let _ = workspace.update(cx, |this, cx| {
                                this.project_tab = tab;
                                cx.notify();
                            });
                        }
                    })),
                    on_toggle_pin: Some(Rc::new({
                        let workspace = workspace.clone();
                        move |project_id, _, cx| {
                            let _ = workspace.update(cx, |this, cx| {
                                this.controller.toggle_project_pin(project_id);
                                cx.notify();
                            });
                        }
                    })),
                    on_back_to_projects: if self.project_scope.is_some() {
                        None
                    } else {
                        Some(Rc::new({
                            let workspace = workspace.clone();
                            move |window, cx| {
                                let _ = workspace.update(cx, |this, cx| {
                                    this.close_project_selection(window, cx);
                                });
                            }
                        }))
                    },
                    on_new_session: Some(Rc::new({
                        let workspace = workspace.clone();
                        move |project_id, window, cx| {
                            let _ = workspace.update(cx, |this, cx| {
                                if project_id.is_some() {
                                    this.enter_new_session_mode(project_id, cx);
                                } else {
                                    this.add_project(window, cx);
                                }
                            });
                        }
                    })),
                    on_open_session: Some(self.project_session_callback(cx)),
                    on_open_forge_url: Some(Rc::new({
                        let workspace = workspace.clone();
                        move |url, _, cx| {
                            if let Err(err) = open_external_url(&url) {
                                let _ = workspace.update(cx, |this, cx| {
                                    this.last_error = Some(format!("{err}"));
                                    cx.notify();
                                });
                            }
                        }
                    })),
                    on_toggle_subagents: Some(Rc::new({
                        let workspace = workspace.clone();
                        move |_, cx| {
                            let _ = workspace.update(cx, |this, cx| {
                                this.project_show_subagents = !this.project_show_subagents;
                                cx.notify();
                            });
                        }
                    })),
                })
            }
            MainScreen::Session => {
                let usage = self.controller.usage_arc();
                let top_bar = render_session_top_bar(SessionTopBarProps {
                    lead: Some(self.render_chat_lead(&palette, cx)),
                    under_window_buttons: cfg!(target_os = "macos") && self.sidebar_hidden(),
                    changes: open_diff
                        .as_deref()
                        .map(|diff| (diff.total_additions, diff.total_deletions)),
                    menu: active_detail.map(|detail| self.render_chat_menu(detail, &palette, cx)),
                    on_project: Rc::new({
                        let workspace = workspace.clone();
                        move |window, cx| {
                            let _ = workspace.update(cx, |this, cx| {
                                if let Some(id) = this.project_id.clone() {
                                    this.select_or_detach(id, window, cx);
                                }
                            });
                        }
                    }),
                    on_move: Rc::new({
                        let workspace = workspace.clone();
                        move |_, cx| {
                            let _ = workspace.update(cx, |this, cx| {
                                if let Some(detail) = this.controller.open_session_arc() {
                                    this.open_move_dialog(&detail.row, cx);
                                }
                            });
                        }
                    }),
                    detail: open_session.as_deref(),
                    draft_project_name,
                    draft_machine_name,
                    draft_agent: Some(draft_agent_owned.as_str()),
                    new_session_mode: self.new_session_mode,
                    usage: Some(usage.as_ref()),
                    bell_count: unread_notes,
                    palette: &palette,
                    on_changes: Rc::new({
                        let workspace = workspace.clone();
                        move |_, cx| {
                            let _ = workspace.update(cx, |this, cx| this.open_diff_dock(cx));
                        }
                    }),
                    usage_open,
                    notifications_open,
                    on_open_usage: toggle(TopBarPopover::Usage),
                    on_open_notifications: toggle(TopBarPopover::Notifications),
                });

                let dock_el = self.render_active_right_dock(
                    active_detail,
                    &projects,
                    &sessions,
                    open_diff.as_deref(),
                    effective_right_dock_w,
                    effective_right_bottom_h,
                    self.right_dock_zoomed,
                    &palette,
                    cx,
                );

                let mut body_row = div()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .px(px(SHEET_INSET_PX))
                    .pb(px(SHEET_INSET_PX))
                    .flex()
                    .flex_row()
                    .overflow_hidden();

                if self.right_dock_zoomed
                    && let Some(zoomed_dock) = dock_el
                {
                    body_row = body_row.child(zoomed_dock);
                } else {
                    let chat_find_query_owned = self.chat_find_input.read(cx).value().to_string();
                    let find_matches = match active_detail {
                        Some(detail)
                            if self.chat_find_open && !chat_find_query_owned.trim().is_empty() =>
                        {
                            find_matching_visible_entry_indices(
                                &detail.entries,
                                self.show_all_entries,
                                &chat_find_query_owned,
                            )
                        }
                        _ => Vec::new(),
                    };
                    let find_bar = self.chat_find_open.then(|| {
                        self.render_chat_find_bar(
                            &chat_find_query_owned,
                            self.chat_find_match_idx,
                            find_matches.len(),
                            &palette,
                            cx,
                        )
                    });
                    let active_find_query = self
                        .chat_find_open
                        .then_some(chat_find_query_owned.as_str())
                        .filter(|q| !q.trim().is_empty());

                    let (resolve_image, on_open_image) =
                        self.build_chat_image_callbacks(active_detail, &workspace);
                    let chat_el = render_chat_pane(ChatPaneProps {
                        detail: open_session.as_deref(),
                        draft_project_name,
                        draft_machine_name,
                        draft_agent: Some(draft_agent_owned.as_str()),
                        new_session_mode: self.new_session_mode,
                        start: self.new_session_mode.then(|| {
                            let ws_all = workspace.clone();
                            StartScreen {
                                question: self.start_question.clone(),
                                project: self.render_start_project(&projects, &palette, cx),
                                machine: self.render_start_machine(&machines, &palette, cx),
                                on_all_sessions: Some(Rc::new(move |_, cx| {
                                    let _ = ws_all.update(cx, |this, cx| {
                                        let target = if this.project_scope.is_some() {
                                            MainScreen::Projects
                                        } else {
                                            MainScreen::Home
                                        };
                                        this.set_screen(target);
                                        this.new_session_mode = false;
                                        cx.notify();
                                    });
                                })),
                            }
                        }),
                        dock_open: self.right_dock_open() || self.top_dock_tabs.is_empty(),
                        diff_open: self.is_dock_mode_open(RightDockMode::Diff),
                        files_open: self.is_dock_mode_open(RightDockMode::Files),
                        devices_open: self.is_dock_mode_open(RightDockMode::Devices),
                        terminal_open: self.is_dock_mode_open(RightDockMode::Terminal),
                        preview_open: any_preview_open,
                        todos_expanded: self.todos_expanded,
                        show_all_entries: self.show_all_entries,
                        show_header: false,
                        find_bar,
                        find_query: active_find_query,
                        tool_fold_override: self.tool_fold_state,
                        last_error: self.last_error.as_deref(),
                        scroll_handle: &self.chat_scroll,
                        composer_element: self.composer.clone().into_any_element(),
                        palette: &palette,
                        resolve_image,
                        on_open_image,
                        handlers: Self::build_chat_handlers(&workspace),
                    });

                    let chat_col = div()
                        .id("session-chat-drop-column")
                        .flex_1()
                        .min_w_0()
                        .min_h_0()
                        .h_full()
                        .flex()
                        .flex_col()
                        .on_drop(cx.listener(
                            |this, paths: &gpui_kit::ExternalPaths, window, cx| {
                                this.composer.update(cx, |composer, cx| {
                                    if composer.attach_external_paths(paths.paths(), cx) > 0 {
                                        composer.focus_input(window, cx);
                                    }
                                });
                            },
                        ))
                        .child(chat_el);

                    let mut column = div()
                        .flex_1()
                        .min_w_0()
                        .h_full()
                        .flex()
                        .flex_col()
                        .relative()
                        .child(chat_col);
                    if let Some(mode) = self.below_mode
                        && let Some(body) = self.render_dock_mode_body(
                            mode,
                            active_detail,
                            &sessions,
                            &self.cached_artifacts,
                            &palette,
                            cx,
                        )
                    {
                        let tabs = self.render_dock_slot_tab_bar(
                            DockSlot::Below,
                            mode,
                            &self.below_tabs,
                            open_diff.as_ref().map_or(0, |d| d.file_count()),
                            self.cached_artifacts.len(),
                            self.cached_subagents_count,
                            None,
                            &palette,
                            cx,
                        );
                        column = column
                            .child(self.render_horizontal_splitter(
                                ResizeAxis::BelowSplit,
                                "below-splitter",
                                &palette,
                                cx,
                            ))
                            .child(
                                div()
                                    .id("below-chat")
                                    .h(px(clamp_right_bottom_height(self.below_height, win_h)))
                                    .w_full()
                                    .flex_shrink_0()
                                    .flex()
                                    .flex_col()
                                    .overflow_hidden()
                                    .child(tabs)
                                    .child(div().flex_1().min_h_0().overflow_hidden().child(body)),
                            );
                    }
                    if self.below_mode.is_none() && !self.below_tabs.is_empty() {
                        column = column.child(self.render_dock_slot_tab_bar(
                            DockSlot::Below,
                            RightDockMode::Closed,
                            &self.below_tabs,
                            open_diff.as_ref().map_or(0, |d| d.file_count()),
                            self.cached_artifacts.len(),
                            self.cached_subagents_count,
                            None,
                            &palette,
                            cx,
                        ));
                    }
                    if cx.has_active_drag()
                        && let Some(from) = self.drag_source.get()
                    {
                        if from != DockSlot::Below {
                            column = column.child(self.render_drop_zone(
                                DockDrop::Place(DockSlot::Below),
                                0.35,
                                0.65,
                                &palette,
                                cx,
                            ));
                        }
                        if self.right_dock == RightDockMode::Closed && from != DockSlot::Top {
                            column = column.child(self.render_drop_zone(
                                DockDrop::RightEdge,
                                0.,
                                1.,
                                &palette,
                                cx,
                            ));
                        }
                    }
                    let has_dock = dock_el.is_some();
                    body_row = body_row.child(sheet(column, &palette));
                    if !has_dock && !self.new_session_mode && !self.top_dock_tabs.is_empty() {
                        body_row = body_row.child(self.render_dock_strip(&palette, cx));
                    }
                    if let Some(dock_el) = dock_el {
                        body_row = body_row
                            .child(self.render_vertical_splitter(
                                "right-dock-resize-splitter",
                                ResizeAxis::RightDock,
                                false,
                                &palette,
                                cx,
                            ))
                            .child(sheet(
                                div().flex_none().min_w_0().h_full().child(dock_el),
                                &palette,
                            ));
                    }
                }

                div()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .flex()
                    .flex_col()
                    .overflow_hidden()
                    .bg(palette.frame)
                    .child(top_bar)
                    .child(body_row)
                    .into_any_element()
            }
            MainScreen::Machines => render_machines_view(MachinesViewProps {
                sessions: &sessions,
                machines: machines
                    .iter()
                    .find(|m| Some(&m.id) == self.selected_machine_id.as_ref())
                    .map_or(machines.as_ref(), std::slice::from_ref),
                banner: Some(&banner),
                pairing_qr: self.pairing_qr.clone(),
                pairing_ticket: self.pairing_ticket.as_deref(),
                target: self.pairing_target,
                invite_desktop: Rc::new({
                    let ws = workspace.clone();
                    move |_, cx| {
                        let _ = ws.update(cx, |this, cx| {
                            this.request_invitation(beep_controller::PairingTarget::Desktop, cx)
                        });
                    }
                }),
                invite_node: Rc::new({
                    let ws = workspace.clone();
                    move |_, cx| {
                        let _ = ws.update(cx, |this, cx| {
                            this.request_invitation(beep_controller::PairingTarget::Node, cx)
                        });
                    }
                }),
                on_mcp: Rc::new({
                    let ws = workspace.clone();
                    move |id, window, cx| {
                        let _ = ws.update(cx, |this, cx| {
                            let view = cx.new(|cx| {
                                crate::mcp_view::McpView::new(
                                    this.controller.clone(),
                                    id,
                                    window,
                                    cx,
                                )
                            });
                            this.workspace_dialog = Some(WorkspaceDialog::Panel {
                                title: "MCP servers".into(),
                                view: view.into(),
                                width: PANEL_WIDTH_PX,
                            });
                            cx.notify();
                        });
                    }
                }),
                on_update: Rc::new({
                    let controller = self.controller.clone();
                    move |machine: String| controller.update_machine(&machine)
                }),
                on_remove: Rc::new({
                    let controller = self.controller.clone();
                    move |id| controller.remove_machine(id)
                }),
                on_request_pairing: Some(Rc::new({
                    let workspace = workspace.clone();
                    move |_, cx| {
                        let _ = workspace.update(cx, |this, cx| {
                            this.request_pairing_qr(cx);
                        });
                    }
                })),
                palette: &palette,
            }),
            // Settings is a sheet over the screen it was opened from.
            MainScreen::Settings => div().into_any_element(),
        };

        let open_project_for_rail = match self.screen {
            MainScreen::Projects => self
                .projects_view_selection
                .as_deref()
                .and_then(|pid| projects.iter().find(|p| p.id == pid)),
            MainScreen::Session if !self.show_global_sidebar_in_session => resolve_session_project(
                &projects,
                open_session.as_deref(),
                self.session_id.as_deref(),
                self.project_id.as_deref(),
                self.new_session_mode,
            ),
            _ => None,
        };

        let hidden = self.sidebar_hidden();
        let slide = self.sidebar_slide_at(cx);
        if slide.is_some() {
            window.request_animation_frame();
        }
        // The column that goes stays drawn until it is out: the one that was there, which is
        // not always the one this page would have.
        let leaving = hidden && matches!(slide, Some((false, _)));
        let (column_screen, column_project) = match self.sidebar_shown.clone() {
            Some(shown) if leaving => shown,
            _ => {
                let project = open_project_for_rail.map(|project| project.id.clone());
                if !hidden {
                    self.sidebar_shown = Some((self.screen, project.clone()));
                }
                (self.screen, project)
            }
        };
        let column_project = column_project
            .as_deref()
            .and_then(|id| projects.iter().find(|project| project.id == id));
        let side = if hidden && !leaving {
            None
        } else if let Some(rail_project) = column_project {
            let on_session_rail = column_screen == MainScreen::Session;
            let rail_project_id = rail_project.id.clone();
            let rail_filter_query = self.project_rail_filter_input.read(cx).value().to_string();
            let rail_filter_el = Input::new(&self.project_rail_filter_input)
                .appearance(false)
                .xsmall()
                .w_full()
                .font_family(sans_font())
                .text_size(px(12.0))
                .text_color(palette.fg)
                .into_any_element();
            let active_session = if self.new_session_mode {
                None
            } else if on_session_rail {
                open_session
                    .as_deref()
                    .map(|d| (d.row.machine_id.as_str(), d.row.id.as_str()))
                    .or_else(|| self.machine_id.as_deref().zip(self.session_id.as_deref()))
            } else {
                match (self.machine_id.as_deref(), self.session_id.as_deref()) {
                    (Some(m), Some(s)) => Some((m, s)),
                    _ => None,
                }
            };
            let active_diff_stats = match (open_session.as_deref(), open_diff.as_deref()) {
                (Some(open), Some(diff)) if !self.new_session_mode => Some((
                    open.row.machine_id.as_str(),
                    open.row.id.as_str(),
                    diff.total_additions,
                    diff.total_deletions,
                )),
                _ => None,
            };

            let project_rail = render_project_rail(ProjectRailProps {
                project: rail_project,
                width_px: Some(effective_sidebar_w),
                sessions: &sessions,
                forge_notices: &forge_notices,
                machines: &machines,
                active_tab: if on_session_rail {
                    ProjectTab::Overview
                } else {
                    self.project_tab
                },
                active_session,
                active_diff_stats,
                filter_query: &rail_filter_query,
                filter_input: Some(rail_filter_el),
                palette: &palette,
                on_back_to_projects: Some(Rc::new({
                    let workspace = workspace.clone();
                    move |window, cx| {
                        let _ = workspace.update(cx, |this, cx| {
                            this.navigate_to_projects_index(window, cx);
                        });
                    }
                })),
                on_toggle_sidebar: Some(Rc::new({
                    let workspace = workspace.clone();
                    move |_, cx| {
                        let _ = workspace.update(cx, |this, cx| {
                            this.toggle_sidebar(cx);
                        });
                    }
                })),
                on_select_tab: Some(Rc::new({
                    let workspace = workspace.clone();
                    move |tab, _, cx| {
                        let _ = workspace.update(cx, |this, cx| {
                            if on_session_rail {
                                this.open_project_tab_view(rail_project_id.clone(), tab, cx);
                            } else {
                                this.project_tab = tab;
                                cx.notify();
                            }
                        });
                    }
                })),
                on_open_session: Some(self.project_session_callback(cx)),
            });
            Some(project_rail.into_any_element())
        } else {
            let sidebar = render_sidebar(SidebarProps {
                active_screen: column_screen,
                width_px: Some(effective_sidebar_w),
                projects: &projects,
                sessions: &sessions,
                machines: &machines,
                banner: &banner,
                terminals_count: terminals.len(),
                attention_count: Some(attention_count),
                selected_project: selected_project_for_sidebar,
                selected_machine: self.selected_machine_id.as_deref(),
                collapsed_groups: &self.collapsed_groups,
                palette: &palette,
                handlers: sidebar_handlers,
            });
            Some(sidebar.into_any_element())
        };

        let rail = hidden && self.screen != MainScreen::Session && !cfg!(target_os = "macos");
        // How far the page moved when the column came or went.
        let width = match rail {
            true => effective_sidebar_w - COLLAPSED_SIDEBAR_RAIL_PX,
            false => effective_sidebar_w,
        };
        let main = if !hidden || self.screen == MainScreen::Session {
            center_pane
        } else if cfg!(target_os = "macos") {
            render_macos_collapsed_sidebar_shell(center_pane, &palette, cx).into_any_element()
        } else {
            div()
                .size_full()
                .flex()
                .child(render_collapsed_sidebar_rail(&palette, cx))
                .child(center_pane)
                .into_any_element()
        };
        let column = side.map(|side| {
            let column = div().h_full().flex().flex_shrink_0().child(side).child(
                self.render_vertical_splitter(
                    "sidebar-resize-splitter",
                    ResizeAxis::Sidebar,
                    true,
                    &palette,
                    cx,
                ),
            );
            match leaving {
                true => column.absolute().top_0().bottom_0(),
                false => column.relative(),
            }
        });
        let main = div()
            .relative()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .child(main);

        let mut panes = div()
            .relative()
            .size_full()
            .flex()
            .flex_row()
            .overflow_hidden();
        // How far from its place each still is.
        let (main_left, column_left) = match slide {
            Some((true, t)) => (-width * (1.0 - t), -effective_sidebar_w * (1.0 - t)),
            Some((false, t)) => (width * (1.0 - t), -effective_sidebar_w * t),
            None => (0.0, 0.0),
        };
        let main = main.left(px(main_left));
        let column = column.map(|column| column.left(px(column_left)));
        // The column that goes is drawn over the page, which lays out under it.
        panes = match leaving {
            true => panes.child(main).children(column),
            false => panes.children(column).child(main),
        };

        let mut root = div()
            .id("beep-workspace-root")
            .relative()
            .size_full()
            .bg(palette.sheet)
            .text_color(palette.fg)
            .track_focus(&self.focus_handle)
            .on_drop(cx.listener(
                |this, drag: &crate::projects_view::DragSession, window, cx| {
                    this.project_session_action(
                        drag.machine.clone(),
                        drag.session.clone(),
                        crate::projects_view::ProjectSessionAction::Beside,
                        window,
                        cx,
                    );
                },
            ))
            .on_action(cx.listener(Self::handle_unconsumed_input_escape))
            .on_action(cx.listener(Self::handle_unconsumed_input_backspace))
            .capture_any_mouse_down(cx.listener(|this, _, _, _| this.dock_prefix = None))
            .capture_key_down(cx.listener(Self::handle_root_key_capture))
            .on_key_up(cx.listener(|this, event: &gpui_kit::KeyUpEvent, _, cx| {
                if event.keystroke.key.eq_ignore_ascii_case("f8")
                    && std::mem::take(&mut this.holding_dictation)
                {
                    if matches!(this.controller.voice_state().status, VoiceStatus::Listening) {
                        this.controller.toggle_voice_dictation();
                    }
                    cx.stop_propagation();
                }
            }))
            .on_key_down(cx.listener(Self::handle_timeline_root_key_down))
            .on_mouse_move(cx.listener(Self::handle_root_mouse_move))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::handle_root_mouse_up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::handle_root_mouse_up))
            .child(panes);

        if dock_visible_on_screen
            && self.worktree_menu_open
            && let Some(detail) = active_detail
        {
            let split_bottom = self.screen == MainScreen::Timeline
                && self.timeline_state.split == TimelineSplit::SplitBottom;
            root = root.child(self.render_worktree_popover(detail, split_bottom, &palette, cx));
        }

        if let Some(popover) = self.top_bar_popover {
            let dispatch: PopoverHandler = Rc::new(cx.processor(Self::handle_popover_action));
            let max_height = (window.viewport_size().height - px(54.0)).max(px(0.0));
            let panel = match popover {
                TopBarPopover::Usage => render_usage_popover(
                    &self.controller.usage_arc(),
                    &self.usage_popover_state,
                    max_height,
                    palette,
                    dispatch,
                ),
                TopBarPopover::Notifications => render_notifications_popover(
                    &notes,
                    &self.fresh_notes,
                    max_height,
                    palette,
                    dispatch,
                ),
            };
            root = root
                .child(
                    div()
                        .id("top-bar-popover-backdrop")
                        .absolute()
                        .inset_0()
                        .occlude()
                        .on_click(cx.listener(|this, _, _, cx| {
                            cx.stop_propagation();
                            this.set_top_bar_popover(None, cx);
                        })),
                )
                .child(div().absolute().top(px(46.0)).right(px(12.0)).child(panel));
        }

        if let Some(active) = self.active_resize {
            let mut shield = div().id("pane-resize-drag-shield").absolute().inset_0();
            shield = match active.axis {
                ResizeAxis::Sidebar | ResizeAxis::RightDock => shield.cursor_col_resize(),
                ResizeAxis::BelowSplit
                | ResizeAxis::ArtifactList
                | ResizeAxis::RightBottomSplit => shield.cursor_row_resize(),
            };
            root = root.child(shield);
        }

        if let Some(menu) = self.file_context_menu.clone() {
            root = root.child(self.render_file_context_menu(&menu, window, &palette, cx));
        }

        if settings_open {
            root = root.child(self.render_settings(window, cx));
        }
        if self.workspace_dialog.is_some() {
            root = root.child(self.render_workspace_dialog(&palette, cx));
        }

        let voice_state = self.controller.voice_state();
        if let Some(voice_card) = crate::voice_view::render_live_voice_card(
            &voice_state,
            &palette,
            Rc::new({
                let controller = self.controller.clone();
                move |_, _| controller.toggle_voice_dictation()
            }),
            Rc::new({
                let controller = self.controller.clone();
                move |_, _| controller.cancel_voice_dictation()
            }),
        ) {
            root = root.child(voice_card);
        }

        root.child(self.palette_modal.clone())
            .child(self.shortcuts_sheet.clone())
            .into_any_element()
    }
}

impl BeepWorkspace {
    fn select_timeline_session(
        &mut self,
        machine_id: String,
        session_id: String,
        turn_key: Option<String>,
        anchor_ms: Option<i64>,
        cx: &mut Context<Self>,
    ) {
        self.worktree_menu_open = false;
        self.new_session_mode = false;
        self.show_all_entries = false;
        self.todos_expanded = false;
        self.tool_fold_state = None;
        self.chat_find_match_idx = 0;
        self.switch_session_tabs(&machine_id, &session_id, cx);
        self.timeline_state.selected_session = Some((machine_id.clone(), session_id.clone()));
        self.timeline_state.selected_turn_key = turn_key;
        if let Some(ms) = anchor_ms {
            self.timeline_state.window_anchor_ms = Some(ms);
        }

        let mut session_cwd = None;
        if let Some(row) = self
            .controller
            .sessions_arc()
            .iter()
            .find(|s| s.machine_id == machine_id && s.id == session_id)
        {
            self.project_id = row.project_id.clone().or_else(|| {
                let projects = self.controller.projects_arc();
                row.cwd.as_deref().and_then(|cwd| {
                    projects
                        .iter()
                        .find(|p| p.local_path.as_deref().is_some_and(|lp| in_folder(cwd, lp)))
                        .map(|p| p.id.clone())
                })
            });
            if self.detached && self.project_scope.is_none() {
                self.project_scope.clone_from(&self.project_id);
            }
            session_cwd = row.cwd.clone();
        }

        self.custom_diff = None;
        self.controller
            .select_session(machine_id.clone(), session_id.clone());

        let session_root = self
            .controller
            .open_session_arc()
            .as_deref()
            .and_then(active_session_root)
            .or(session_cwd);

        if let Some(local_dir) = session_root.clone().filter(|p| p.exists()) {
            self.terminal
                .update(cx, |term, _| term.set_cwd(Some(local_dir)));
        }
        if !self.right_dock_dismissed && self.right_dock == RightDockMode::Closed {
            self.restore_default_open_dock(cx);
        }
        if self.is_dock_mode_open(RightDockMode::Files) {
            self.sync_files_dock_for_active_root(true, cx);
        } else {
            self.ensure_default_files_dock(cx);
        }

        if self.is_dock_mode_open(RightDockMode::Diff)
            && self.controller.open_diff_arc().is_none()
            && let Some((mid, sid, diff_cwd)) = self.active_diff_target()
        {
            self.controller
                .refresh_session_diff(mid, sid, diff_cwd, self.diff_scope);
        }
        self.sync_diff_pane(cx);
        self.composer.update(cx, |composer, cx| {
            composer.set_target(
                ComposerTarget::Existing {
                    machine_id,
                    session_id,
                },
                cx,
            );
        });
        self.chat_pin_next_transcript = true;
        self.pin_chat_scroll_to_bottom();
        cx.notify();
    }

    fn handle_timeline_root_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.screen != MainScreen::Timeline || !self.focus_handle.is_focused(window) {
            return;
        }
        self.dispatch_timeline_key(event, window, cx);
    }

    fn dispatch_timeline_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.screen != MainScreen::Timeline {
            return;
        }
        let sessions = self.controller.sessions_arc();
        let projects = self.controller.projects_arc();
        let open_session = self.controller.open_session_arc();
        let now_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .ok()
            .and_then(|d| i64::try_from(d.as_millis()).ok())
            .unwrap_or(0);
        let layout = build_timeline_layout(TimelineLayoutInput {
            history: Some(&self.controller.timeline_history()),
            sessions: &sessions,
            projects: &projects,
            open_session: open_session.as_deref(),
            filter: self.timeline_state.filter,
            density: self.timeline_state.density,
            selected_turn_key: self.timeline_state.selected_turn_key.as_deref(),
            window_anchor_ms: self.timeline_state.window_anchor_ms,
            now_ms,
        });

        match handle_timeline_key_down(&mut self.timeline_state, &layout, event) {
            TimelineKeyOutcome::Ignored => {}
            TimelineKeyOutcome::MovedFocus => {
                window.prevent_default();
                cx.stop_propagation();
                cx.notify();
            }
            TimelineKeyOutcome::OpenSession {
                machine_id,
                session_id,
                turn_key,
                anchor_ms,
            } => {
                window.prevent_default();
                cx.stop_propagation();
                self.select_timeline_session(machine_id, session_id, Some(turn_key), anchor_ms, cx);
            }
        }
    }

    fn open_image_preview_from_bytes(
        &mut self,
        title: String,
        label_for_err: &str,
        bytes: &[u8],
        cx: &mut Context<Self>,
    ) -> bool {
        match decode_frame_render_image(bytes) {
            Ok(image) => {
                self.unfold_right_dock();

                self.mount_file(
                    LocalFilePreview::Image {
                        title,
                        image,
                        bytes: Arc::from(bytes),
                    },
                    cx,
                );
                cx.notify();
                true
            }
            Err(err) => {
                self.last_error = Some(format!("Failed to decode {label_for_err}: {err}"));
                cx.notify();
                false
            }
        }
    }

    fn open_session_image_preview(
        &mut self,
        machine_id: String,
        session_id: String,
        key: String,
        name: String,
        cx: &mut Context<Self>,
    ) {
        let clean_key = key.trim().to_owned();
        if clean_key.is_empty() {
            return;
        }
        let title = if name.trim().is_empty() {
            format!("image-{clean_key}.png")
        } else {
            name.trim().to_owned()
        };
        let label_for_err = format!("image-{clean_key}");
        self.preview_origin = RightDockMode::Artifacts;
        self.selected_artifact = None;

        if let Some(full_bytes) = self
            .controller
            .session_image_full_bytes(&session_id, &clean_key)
        {
            self.pending_preview_image = None;
            self.open_image_preview_from_bytes(title, &label_for_err, &full_bytes, cx);
            return;
        }

        self.pending_image_tab = None;
        if let SessionImageState::Loaded(thumb_bytes) =
            self.controller.session_image_state(&session_id, &clean_key)
            && self.open_image_preview_from_bytes(title, &label_for_err, &thumb_bytes, cx)
        {
            self.pending_image_tab = Some(self.next_document);
        }

        self.pending_preview_image =
            Some((machine_id.clone(), session_id.clone(), clean_key.clone()));
        self.controller
            .request_session_image(machine_id, session_id, clean_key, true);
    }

    fn build_chat_image_callbacks(
        &self,
        detail: Option<&SessionDetail>,
        workspace: &gpui_kit::WeakEntity<Self>,
    ) -> (Option<ChatImageResolver>, Option<ChatImageOpenCallback>) {
        let Some(detail) = detail else {
            return (None, None);
        };
        let machine_id = detail.row.machine_id.clone();
        let session_id = detail.row.id.clone();

        let resolve_image: ChatImageResolver = Rc::new({
            let cache = Rc::clone(&self.session_image_cache);
            let controller = self.controller.clone();
            let machine_id = machine_id.clone();
            let session_id = session_id.clone();
            move |raw_key: &str| {
                let clean_key = raw_key.trim();
                if clean_key.is_empty() {
                    return ChatImageStatus::Missing;
                }
                let cache_key = (session_id.clone(), clean_key.to_owned());
                if let Some(hit) = cache.borrow().get(&cache_key).cloned() {
                    return ChatImageStatus::Loaded(hit);
                }

                match controller.session_image_state(&session_id, clean_key) {
                    SessionImageState::Loaded(bytes) => match decode_frame_render_image(&bytes) {
                        Ok(rendered) => {
                            let mut guard = cache.borrow_mut();
                            if guard.len() >= SESSION_IMAGE_CACHE_CAPACITY
                                && !guard.contains_key(&cache_key)
                                && let Some(evict_key) = guard.keys().next().cloned()
                            {
                                guard.remove(&evict_key);
                            }
                            guard.insert(cache_key, Arc::clone(&rendered));
                            ChatImageStatus::Loaded(rendered)
                        }
                        Err(_) => ChatImageStatus::Missing,
                    },
                    SessionImageState::Loading => ChatImageStatus::Loading,
                    SessionImageState::Missing => ChatImageStatus::Missing,
                    SessionImageState::NotRequested => {
                        controller.request_session_image(
                            machine_id.clone(),
                            session_id.clone(),
                            clean_key.to_owned(),
                            false,
                        );
                        ChatImageStatus::Loading
                    }
                }
            }
        });

        let on_open_image: ChatImageOpenCallback = Rc::new({
            let workspace = workspace.clone();
            move |key, name, _window, cx| {
                let machine_id = machine_id.clone();
                let session_id = session_id.clone();
                let _ = workspace.update(cx, |this, cx| {
                    this.open_session_image_preview(machine_id, session_id, key, name, cx);
                });
            }
        });

        (Some(resolve_image), Some(on_open_image))
    }

    fn active_files_root(&self, cx: &gpui_kit::App) -> PathBuf {
        self.file_tree
            .read(cx)
            .root_path()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| self.active_workspace_root())
    }

    fn active_files_target(&self, cx: &gpui_kit::App) -> (String, PathBuf) {
        let root = self.active_files_root(cx);
        let machine_id = (!self.new_session_mode)
            .then(|| {
                self.controller
                    .open_session_arc()
                    .map(|d| d.row.machine_id.clone())
                    .or_else(|| self.machine_id.clone())
            })
            .flatten()
            .filter(|m| !m.trim().is_empty())
            .or_else(|| {
                self.controller
                    .machines_arc()
                    .iter()
                    .find(|m| m.is_local)
                    .map(|m| m.id.clone())
            })
            .unwrap_or_else(|| "local".to_owned());
        (machine_id, root)
    }

    fn handle_file_tree_event(
        &mut self,
        event: &FileTreeEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            FileTreeEvent::OpenFile(path) => {
                self.preview_origin = RightDockMode::Files;
                self.open_artifact_path(path, false, window, cx);
            }
            FileTreeEvent::PreviewFile(rel_path) => {
                self.open_file_tree_preview(rel_path, window, cx);
            }
            FileTreeEvent::MentionPaths(paths) => {
                self.mention_file_tree_paths(paths, window, cx);
            }
            FileTreeEvent::CopyPath { paths, relative } => {
                self.copy_file_tree_paths(paths, *relative, cx);
            }
            FileTreeEvent::RequestNewFile { dir_rel } => {
                self.open_file_name_prompt(
                    FileNamePromptKind::NewFile,
                    dir_rel.clone(),
                    None,
                    "",
                    window,
                    cx,
                );
            }
            FileTreeEvent::RequestNewFolder { dir_rel } => {
                self.open_file_name_prompt(
                    FileNamePromptKind::NewFolder,
                    dir_rel.clone(),
                    None,
                    "",
                    window,
                    cx,
                );
            }
            FileTreeEvent::RequestRename { path } => {
                let dir_rel = parent_rel_path(path);
                let base = Path::new(path)
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or(path.as_str());
                self.open_file_name_prompt(
                    FileNamePromptKind::Rename,
                    dir_rel,
                    Some(path.clone()),
                    base,
                    window,
                    cx,
                );
            }
            FileTreeEvent::RequestDelete { paths } => {
                self.open_file_confirm_delete(paths.clone(), window, cx);
            }
            FileTreeEvent::PasteFiles {
                paths,
                dest_dir_rel,
                cut,
            } => {
                self.paste_file_tree_paths(paths.clone(), dest_dir_rel.clone(), *cut, cx);
            }
            FileTreeEvent::RevealLocal(rel_path) => {
                self.reveal_local_file_tree_path(rel_path, cx);
            }
            FileTreeEvent::OpenExternalLocal(rel_path) => {
                self.open_external_local_file_tree_path(rel_path, cx);
            }
            FileTreeEvent::ContextMenuRequested {
                target_path,
                target_is_dir,
                selected_paths,
                position,
            } => {
                self.set_top_bar_popover(None, cx);
                self.worktree_menu_open = false;
                self.composer.update(cx, |composer, cx| {
                    composer.close_menu(cx);
                });
                self.file_context_menu = Some(FileContextMenuState {
                    target_path: target_path.clone(),
                    target_is_dir: *target_is_dir,
                    selected_paths: selection_roots(selected_paths),
                    position: *position,
                });
                cx.notify();
            }
            FileTreeEvent::Refresh => {
                self.refresh_remote_files_if_needed();
            }
            FileTreeEvent::Close => {
                self.close_dock_mode(RightDockMode::Files, cx);
            }
        }
    }

    fn open_file_tree_preview(
        &mut self,
        rel_path: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let candidate = Path::new(rel_path);
        let resolved = if candidate.is_absolute() {
            candidate.to_path_buf()
        } else {
            self.active_files_root(cx).join(candidate)
        };
        self.preview_origin = RightDockMode::Files;
        self.open_artifact_path(&resolved, false, window, cx);
    }

    fn download_file(&mut self, relative: &str, cx: &mut Context<Self>) {
        let Some(directory) = dirs::download_dir().or_else(dirs::home_dir) else {
            self.last_error = Some("Downloads folder unavailable".into());
            cx.notify();
            return;
        };
        let path = self.active_files_root(cx).join(relative);
        let machine = self
            .active_remote_file_machine_id()
            .unwrap_or_else(|| "local".into());
        let target =
            cx.prompt_for_new_path(&directory, path.file_name().and_then(|name| name.to_str()));
        let controller = self.controller.clone();
        cx.spawn(async move |weak, cx| {
            let result: anyhow::Result<()> = async {
                let Some(destination) = target.await?? else {
                    return Ok(());
                };
                let bytes = controller
                    .read_remote_file(machine, path.to_string_lossy().into_owned())
                    .await?;
                cx.background_executor()
                    .spawn(async move {
                        use std::io::Write as _;
                        let mut file = std::fs::File::create_new(&destination)?;
                        file.write_all(&bytes)
                    })
                    .await?;
                Ok(())
            }
            .await;
            if let Err(error) = result {
                let _ = weak.update(cx, |this, cx| {
                    this.last_error = Some(format!("Could not save file: {error}"));
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn mention_file_tree_paths(
        &mut self,
        paths: &[String],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let roots = selection_roots(paths);
        if roots.is_empty() {
            return;
        }
        let pane_root = self.active_files_root(cx);
        let session_cwd = (!self.new_session_mode)
            .then(|| self.controller.open_session_arc())
            .flatten()
            .and_then(|d| d.row.cwd.clone())
            .or_else(|| self.active_session_cwd());

        let mut external_paths = Vec::with_capacity(roots.len());
        for rel in roots {
            let full = pane_root.join(&rel);
            let rel_to_cwd = session_cwd
                .as_deref()
                .and_then(|cwd| full.strip_prefix(cwd).ok())
                .filter(|stripped| !stripped.as_os_str().is_empty())
                .map(Path::to_path_buf)
                .unwrap_or_else(|| PathBuf::from(&rel));

            // Pass a relative non-image path (or add a trailing slash on remote image names)
            // so `Composer::attach_external_paths` inserts `@<path>` mentions instead of failing
            // a local image decode when `full` lives on a remote machine.
            let is_image_name = Path::new(&rel)
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(is_supported_image_ext);
            if full.is_file() && !is_image_name {
                external_paths.push(full);
            } else if !is_image_name {
                external_paths.push(rel_to_cwd);
            } else if full.is_file() {
                external_paths.push(full);
            } else {
                // Non-existent remote image: strip image extension check by passing `rel_to_cwd` only when non-image,
                // otherwise copy `@path` mention via clipboard-free fallback path without image ext error.
                external_paths.push(PathBuf::from(format!("{}/", rel_to_cwd.display())));
            }
        }

        self.composer.update(cx, |composer, cx| {
            composer.attach_external_paths(&external_paths, cx);
            composer.focus_input(window, cx);
        });
    }

    fn copy_file_tree_paths(&mut self, paths: &[String], relative: bool, cx: &mut Context<Self>) {
        if paths.is_empty() {
            return;
        }
        let root = self.active_files_root(cx);
        let joined = paths
            .iter()
            .map(|rel| {
                if relative {
                    rel.clone()
                } else {
                    root.join(rel).to_string_lossy().into_owned()
                }
            })
            .collect::<Vec<_>>()
            .join("\n");
        cx.write_to_clipboard(ClipboardItem::new_string(joined));
        let count = paths.len();
        let suffix = if count == 1 { "" } else { "s" };
        self.file_tree.update(cx, |pane, cx| {
            pane.set_status_note(Some(format!("Copied {count} path{suffix}")), cx);
        });
    }

    fn open_file_name_prompt(
        &mut self,
        kind: FileNamePromptKind,
        dir_rel: String,
        from_rel: Option<String>,
        initial_value: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.file_context_menu = None;
        let placeholder = match kind {
            FileNamePromptKind::NewFile => "File name",
            FileNamePromptKind::NewFolder => "Folder name",
            FileNamePromptKind::Rename => "New name",
        };
        let init_val = initial_value.to_owned();
        let input = cx.new(|cx| {
            let state = InputState::new(window, cx).placeholder(placeholder);
            if init_val.is_empty() {
                state
            } else {
                state.default_value(init_val)
            }
        });
        input.update(cx, |state, cx| state.focus(window, cx));

        let sub = cx.subscribe_in(
            &input,
            window,
            |this, state, event: &InputEvent, window, cx| match event {
                InputEvent::Change => {
                    let val = state.read(cx).value().to_string();
                    if let Some(WorkspaceDialog::NamePrompt { error, .. }) =
                        &mut this.workspace_dialog
                    {
                        *error = if val.is_empty() {
                            None
                        } else {
                            file_name_error(&val).map(str::to_owned)
                        };
                    }
                    cx.notify();
                }
                InputEvent::PressEnter { .. } => {
                    this.confirm_workspace_dialog(window, cx);
                }
                InputEvent::Focus | InputEvent::Blur => {}
            },
        );

        self.workspace_dialog_sub = Some(sub);
        self.workspace_dialog = Some(WorkspaceDialog::NamePrompt {
            kind,
            dir_rel,
            from_rel,
            input,
            error: None,
        });
        cx.notify();
    }

    fn open_file_confirm_delete(
        &mut self,
        paths: Vec<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.file_context_menu = None;
        let roots = selection_roots(&paths);
        if roots.is_empty() {
            return;
        }
        self.workspace_dialog_sub = None;
        self.workspace_dialog = Some(WorkspaceDialog::ConfirmDelete { paths: roots });
        self.focus_handle.focus(window, cx);
        cx.notify();
    }

    fn open_drawing(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let view = match &self.draw_view {
            Some(view) => view.clone(),
            None => {
                let view = cx.new(DrawView::new);
                cx.subscribe_in(&view, window, Self::handle_draw_event)
                    .detach();
                self.draw_view = Some(view.clone());
                view
            }
        };
        view.update(cx, |view, cx| view.focus(window, cx));
        let target = self.composer.read(cx).target().clone();
        self.workspace_dialog = Some(WorkspaceDialog::Draw { view, target });
        cx.notify();
    }

    fn handle_draw_event(
        &mut self,
        view: &Entity<DrawView>,
        event: &DrawEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (picture, send) = match event {
            DrawEvent::Close => return self.dismiss_workspace_dialog(window, cx),
            DrawEvent::Add(picture) => (picture.clone(), false),
            DrawEvent::Send(picture) => (picture.clone(), true),
        };
        self.dismiss_workspace_dialog(window, cx);
        let taken = self.composer.update(cx, |composer, cx| {
            composer.add_picture(picture, send, window, cx)
        });
        if taken {
            view.update(cx, |view, _| view.forget());
        }
    }

    /// The keys of the drawing page: none reaches what is behind it.
    fn handle_draw_key(
        &mut self,
        view: &Entity<DrawView>,
        ks: &gpui_kit::Keystroke,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let command = ks.modifiers.platform || ks.modifiers.control;
        match ks.key.as_str() {
            "escape" => self.dismiss_workspace_dialog(window, cx),
            "z" if command && ks.modifiers.shift => view.update(cx, DrawView::redo),
            "z" if command => view.update(cx, DrawView::undo),
            "enter" if command => view.update(cx, DrawView::send),
            _ => {}
        }
    }

    fn dismiss_workspace_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.workspace_dialog = None;
        self.workspace_dialog_sub = None;
        self.restore_focus_after_file_overlay(window, cx);
        cx.notify();
    }

    fn restore_focus_after_file_overlay(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_dock_mode_open(RightDockMode::Files) {
            self.file_tree
                .update(cx, |pane, cx| pane.focus_tree(window, cx));
        } else if self.screen == MainScreen::Session {
            self.focus_chat_composer(window, cx);
        } else {
            self.focus_handle.focus(window, cx);
        }
    }

    fn open_move_dialog(&mut self, row: &SessionRow, cx: &mut Context<Self>) {
        self.workspace_dialog = Some(WorkspaceDialog::Move {
            row: Box::new(row.clone()),
            busy: false,
            status: SessionMoveStatus {
                message: String::new(),
                can_cancel: false,
                destination: None,
            },
        });
        self.run_move(SessionMoveAction::Status, cx);
    }

    fn run_move(&mut self, action: SessionMoveAction, cx: &mut Context<Self>) {
        let Some(WorkspaceDialog::Move { row, busy, .. }) = &mut self.workspace_dialog else {
            return;
        };
        if *busy {
            return;
        }
        *busy = true;
        let key = (row.machine_id.clone(), row.id.clone());
        let reply = self.controller.session_move(row.as_ref().clone(), action);
        cx.notify();
        cx.spawn(async move |weak, cx| {
            let result = reply
                .await
                .unwrap_or_else(|_| Err(anyhow::anyhow!("Move request interrupted")));
            let _ = weak.update(cx, |this, cx| {
                let Some(WorkspaceDialog::Move { row, busy, status }) = &mut this.workspace_dialog
                else {
                    return;
                };
                if row.machine_id != key.0 || row.id != key.1 {
                    return;
                }
                *busy = false;
                match result {
                    Ok(next) => *status = next,
                    Err(error) => status.message = format!("{error:#}"),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn answer_home_question(
        &mut self,
        id: &str,
        answer: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(WorkspaceDialog::Question {
            machine,
            session,
            question,
            ..
        }) = &self.workspace_dialog
        else {
            return;
        };
        if question.id != id || answer.trim().is_empty() {
            return;
        }
        if self.controller.pending_question(machine, session).as_ref() == Some(question) {
            self.controller.answer_question(
                machine.clone(),
                session.clone(),
                question.id.clone(),
                answer,
            );
        } else {
            self.last_error = Some("The question changed. Review it again.".into());
        }
        self.dismiss_workspace_dialog(window, cx);
    }

    fn confirm_workspace_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match &mut self.workspace_dialog {
            Some(WorkspaceDialog::Question {
                question, input, ..
            }) => {
                if question.allow_free_text {
                    let id = question.id.clone();
                    let text = input.read(cx).value().to_string();
                    self.answer_home_question(&id, text, window, cx);
                }
            }
            Some(
                WorkspaceDialog::Panel { .. }
                | WorkspaceDialog::Continue { .. }
                | WorkspaceDialog::Draw { .. },
            ) => {}
            Some(WorkspaceDialog::History(view)) => view.update(cx, |view, cx| view.search(cx)),
            Some(WorkspaceDialog::Move { .. }) => self.run_move(SessionMoveAction::Status, cx),
            Some(WorkspaceDialog::AddProject {
                source,
                machine,
                name,
                path,
                saving,
                error,
                ..
            }) => {
                if *saving {
                    return;
                }
                if machine.is_empty() {
                    *error = Some("Choose an online machine".into());
                    cx.notify();
                    return;
                }
                let id = name.entity_id();
                let rx = self.controller.add_project(
                    *source,
                    machine.clone(),
                    name.read(cx).value().trim().to_owned(),
                    path.read(cx).value().trim().to_owned(),
                );
                *saving = true;
                *error = None;
                cx.notify();
                cx.spawn_in(window, async move |weak, cx| {
                    let result = rx
                        .await
                        .unwrap_or_else(|_| Err(anyhow::anyhow!("Project operation interrupted")));
                    let _ = weak.update_in(cx, |this, window, cx| {
                        let Some(WorkspaceDialog::AddProject {
                            name,
                            saving,
                            error,
                            ..
                        }) = &mut this.workspace_dialog
                        else {
                            return;
                        };
                        if name.entity_id() != id {
                            return;
                        }
                        match result {
                            Ok(()) => {
                                this.dismiss_workspace_dialog(window, cx);
                                this.navigate(MainScreen::Projects, cx);
                            }
                            Err(err) => {
                                *saving = false;
                                *error = Some(format!("{err:#}"));
                            }
                        }
                        cx.notify();
                    });
                })
                .detach();
            }
            Some(WorkspaceDialog::Instructions {
                input,
                history,
                saving,
                error,
            }) => {
                if *saving {
                    return;
                }
                let text = input.read(cx).value().to_string();
                let id = input.entity_id();
                let rx = self
                    .controller
                    .save_instructions(text.clone(), history.first().map(|v| v.0));
                *saving = true;
                *error = None;
                cx.notify();
                cx.spawn_in(window, async move |weak, cx| {
                    let result = rx
                        .await
                        .unwrap_or_else(|_| Err(anyhow::anyhow!("Save interrupted")));
                    let _ = weak.update_in(cx, |this, window, cx| {
                        let Some(WorkspaceDialog::Instructions {
                            input,
                            saving,
                            error,
                            history,
                        }) = &mut this.workspace_dialog
                        else {
                            return;
                        };
                        if input.entity_id() != id {
                            return;
                        }
                        *saving = false;
                        match result {
                            Ok(()) if input.read(cx).value() == text => {
                                this.dismiss_workspace_dialog(window, cx)
                            }
                            Ok(()) => {
                                *history =
                                    this.controller.instructions_history().unwrap_or_default();
                                *error = Some("You have newer unsaved edits.".into());
                            }
                            Err(e) => *error = Some(e.to_string()),
                        }
                        cx.notify();
                    });
                })
                .detach();
            }
            Some(WorkspaceDialog::Project {
                action,
                id,
                input,
                selected,
            }) => {
                let name = input.read(cx).value().trim().to_owned();
                if name.is_empty() {
                    return;
                }
                match action {
                    GroupAction::JoinTeam => self.controller.join_project_team(name),
                    GroupAction::Remove => {
                        if let Some(id) = id {
                            self.controller.delete_project_group(id.clone());
                        }
                    }
                    GroupAction::Rename => {
                        self.controller.save_project_group(id.clone(), name, None)
                    }
                    GroupAction::Create | GroupAction::Folders => {
                        if selected.is_empty() {
                            return;
                        }
                        self.controller.save_project_group(
                            id.clone(),
                            name,
                            Some(selected.iter().cloned().collect()),
                        );
                    }
                }
                self.dismiss_workspace_dialog(window, cx);
            }
            Some(WorkspaceDialog::NamePrompt {
                kind,
                dir_rel,
                from_rel,
                input,
                error,
            }) => {
                let raw = input.read(cx).value().to_string();
                if let Some(err_msg) = file_name_error(&raw) {
                    *error = Some(err_msg.to_owned());
                    cx.notify();
                    return;
                }
                let trimmed = raw.trim().to_owned();
                let action = match *kind {
                    FileNamePromptKind::NewFile => Some(FileBrowserAction::CreateFile {
                        rel_path: join_rel_path(dir_rel, &trimmed),
                    }),
                    FileNamePromptKind::NewFolder => Some(FileBrowserAction::CreateFolder {
                        rel_path: join_rel_path(dir_rel, &trimmed),
                    }),
                    FileNamePromptKind::Rename => {
                        let to_rel = join_rel_path(dir_rel, &trimmed);
                        from_rel
                            .as_ref()
                            .filter(|from| **from != to_rel)
                            .map(|from| FileBrowserAction::Rename {
                                from_rel: from.clone(),
                                to_rel,
                            })
                    }
                };
                let (machine_id, root) = self.active_files_target(cx);
                self.dismiss_workspace_dialog(window, cx);
                if let Some(action) = action {
                    self.file_tree.update(cx, |pane, cx| {
                        pane.set_status_note(Some("Updating files...".to_owned()), cx);
                    });
                    self.controller.apply_file_action(machine_id, root, action);
                }
            }
            Some(WorkspaceDialog::ConfirmDelete { paths }) => {
                let rel_paths = paths.clone();
                let (machine_id, root) = self.active_files_target(cx);
                self.dismiss_workspace_dialog(window, cx);
                if !rel_paths.is_empty() {
                    self.file_tree.update(cx, |pane, cx| {
                        pane.set_status_note(Some("Updating files...".to_owned()), cx);
                    });
                    self.controller.apply_file_action(
                        machine_id,
                        root,
                        FileBrowserAction::Delete { rel_paths },
                    );
                }
            }
            None => {}
        }
    }

    fn paste_file_tree_paths(
        &mut self,
        paths: Vec<String>,
        dest_dir_rel: String,
        cut: bool,
        cx: &mut Context<Self>,
    ) {
        let rel_paths = selection_roots(&paths);
        if rel_paths.is_empty() {
            return;
        }
        let (machine_id, root) = self.active_files_target(cx);
        let action = if cut {
            FileBrowserAction::Move {
                rel_paths,
                dest_dir_rel,
            }
        } else {
            FileBrowserAction::Copy {
                rel_paths,
                dest_dir_rel,
            }
        };
        if cut {
            self.file_tree.update(cx, |pane, cx| {
                pane.clear_clipboard(cx);
            });
        }
        self.file_tree.update(cx, |pane, cx| {
            pane.set_status_note(Some("Updating files...".to_owned()), cx);
        });
        self.controller.apply_file_action(machine_id, root, action);
    }

    fn reveal_local_file_tree_path(&mut self, rel_path: &str, cx: &mut Context<Self>) {
        let full = self.active_files_root(cx).join(rel_path);
        if !full.exists() {
            return;
        }
        #[cfg(target_os = "macos")]
        {
            if let Err(err) = std::process::Command::new("open")
                .arg("-R")
                .arg(&full)
                .spawn()
            {
                self.last_error = Some(format!("Failed to reveal {}: {err}", full.display()));
                cx.notify();
            }
        }
        #[cfg(not(target_os = "macos"))]
        {
            let folder = if full.is_dir() {
                full.as_path()
            } else {
                full.parent().unwrap_or(full.as_path())
            };
            if let Err(err) = open_external(&folder.to_string_lossy()) {
                self.last_error = Some(format!("{err}"));
                cx.notify();
            }
        }
    }

    fn open_external_local_file_tree_path(&mut self, rel_path: &str, cx: &mut Context<Self>) {
        let full = self.active_files_root(cx).join(rel_path);
        if !full.exists() {
            return;
        }
        if let Err(err) = open_external(&full.to_string_lossy()) {
            self.last_error = Some(format!("{err}"));
            cx.notify();
        }
    }

    fn render_file_context_menu(
        &self,
        menu: &FileContextMenuState,
        window: &Window,
        palette: &BeepPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let palette = *palette;
        let paths = if !menu.selected_paths.is_empty() {
            selection_roots(&menu.selected_paths)
        } else if let Some(ref target) = menu.target_path {
            selection_roots(std::slice::from_ref(target))
        } else {
            Vec::new()
        };
        let n = paths.len();
        let single_path = (n == 1).then(|| paths[0].clone());

        let (dest_dir, single_is_dir, paste_info, root, is_remote) = {
            let tree = self.file_tree.read(cx);
            let dest_dir =
                tree.destination_dir_for(menu.target_path.as_deref(), menu.target_is_dir);
            let single_is_dir = match single_path.as_deref() {
                Some(single) if menu.target_path.as_deref() == Some(single) => menu.target_is_dir,
                Some(single) => tree
                    .nodes()
                    .iter()
                    .find(|node| node.rel_path == single)
                    .is_some_and(FileNode::is_dir),
                None => false,
            };
            let paste_info = tree
                .can_paste_files(&dest_dir)
                .then(|| tree.clipboard_info())
                .flatten();
            let (machine_id, root) = self.active_files_target(cx);
            let is_remote = self.is_remote_machine(&machine_id) || !root.is_dir();
            (dest_dir, single_is_dir, paste_info, root, is_remote)
        };

        let mut rows: Vec<AnyElement> = Vec::new();
        let mut item_count = 0usize;
        let mut divider_count = 0usize;

        let push_divider = |rows: &mut Vec<AnyElement>, divider_count: &mut usize| {
            if !rows.is_empty() {
                *divider_count += 1;
                rows.push(
                    div()
                        .my(px(4.0))
                        .h(px(1.0))
                        .w_full()
                        .bg(palette.border)
                        .into_any_element(),
                );
            }
        };

        let hover_bg = palette.hover;
        let make_row = |id: &'static str,
                        label: String,
                        destructive: bool,
                        action: FileContextMenuAction,
                        cx: &mut Context<Self>|
         -> AnyElement {
            let fg = if destructive { palette.err } else { palette.fg };
            div()
                .id(id)
                .h(px(26.0))
                .mx(px(4.0))
                .px(px(8.0))
                .rounded(px(RADIUS_XS))
                .cursor_pointer()
                .hover(move |s| s.bg(hover_bg))
                .flex()
                .items_center()
                .font_family(sans_font())
                .text_size(px(12.5))
                .text_color(fg)
                .on_click(cx.listener(move |this, _, window, cx| {
                    cx.stop_propagation();
                    this.file_context_menu = None;
                    action(this, window, cx);
                    cx.notify();
                }))
                .child(div().min_w_0().truncate().child(SharedString::from(label)))
                .into_any_element()
        };

        if let Some(ref single) = single_path {
            let open_label = if single_is_dir {
                "Open folder".to_owned()
            } else {
                "Open in viewer".to_owned()
            };
            let open_target = single.clone();
            item_count += 1;
            rows.push(make_row(
                "file-ctx-open",
                open_label,
                false,
                Box::new(move |this, _, cx| {
                    this.file_tree
                        .update(cx, |pane, cx| pane.trigger_open_path(&open_target, cx));
                }),
                cx,
            ));

            if !single_is_dir {
                let download = single.clone();
                item_count += 1;
                rows.push(make_row(
                    "file-ctx-download",
                    "Save to this computer".into(),
                    false,
                    Box::new(move |this, _, cx| this.download_file(&download, cx)),
                    cx,
                ));
            }
            if !single_is_dir && is_previewable_path(single) {
                let preview_target = single.clone();
                item_count += 1;
                rows.push(make_row(
                    "file-ctx-preview",
                    "Preview".to_owned(),
                    false,
                    Box::new(move |this, window, cx| {
                        this.open_file_tree_preview(&preview_target, window, cx);
                    }),
                    cx,
                ));
            }
        }

        if n > 0 {
            let mention_label = if n > 1 {
                format!("Mention {n} items")
            } else {
                "Mention in message".to_owned()
            };
            let mention_paths = paths.clone();
            item_count += 1;
            rows.push(make_row(
                "file-ctx-mention",
                mention_label,
                false,
                Box::new(move |this, window, cx| {
                    this.mention_file_tree_paths(&mention_paths, window, cx);
                }),
                cx,
            ));

            push_divider(&mut rows, &mut divider_count);

            let abs_paths = paths.clone();
            item_count += 1;
            rows.push(make_row(
                "file-ctx-copy-abs",
                "Copy path".to_owned(),
                false,
                Box::new(move |this, _, cx| {
                    this.copy_file_tree_paths(&abs_paths, false, cx);
                }),
                cx,
            ));

            let rel_paths = paths.clone();
            item_count += 1;
            rows.push(make_row(
                "file-ctx-copy-rel",
                "Copy relative path".to_owned(),
                false,
                Box::new(move |this, _, cx| {
                    this.copy_file_tree_paths(&rel_paths, true, cx);
                }),
                cx,
            ));

            let copy_label = if n > 1 {
                format!("Copy {n} items")
            } else {
                "Copy".to_owned()
            };
            let copy_paths = paths.clone();
            item_count += 1;
            rows.push(make_row(
                "file-ctx-copy",
                copy_label,
                false,
                Box::new(move |this, _, cx| {
                    let paths = copy_paths.clone();
                    this.file_tree
                        .update(cx, |pane, cx| pane.set_clipboard(paths, false, cx));
                }),
                cx,
            ));

            let cut_label = if n > 1 {
                format!("Cut {n} items")
            } else {
                "Cut".to_owned()
            };
            let cut_paths = paths.clone();
            item_count += 1;
            rows.push(make_row(
                "file-ctx-cut",
                cut_label,
                false,
                Box::new(move |this, _, cx| {
                    let paths = cut_paths.clone();
                    this.file_tree
                        .update(cx, |pane, cx| pane.set_clipboard(paths, true, cx));
                }),
                cx,
            ));
        }

        if let Some((clip_paths, clip_cut)) = paste_info {
            let k = clip_paths.len();
            let noun = if k == 1 { "item" } else { "items" };
            let folder_label = if dest_dir.is_empty() {
                "working folder"
            } else {
                dest_dir.as_str()
            };
            let paste_label = format!("Paste {k} {noun} into {folder_label}");
            let paste_dest = dest_dir.clone();
            item_count += 1;
            rows.push(make_row(
                "file-ctx-paste",
                paste_label,
                false,
                Box::new(move |this, _, cx| {
                    this.paste_file_tree_paths(
                        clip_paths.clone(),
                        paste_dest.clone(),
                        clip_cut,
                        cx,
                    );
                }),
                cx,
            ));
        }

        if let Some(ref single) = single_path {
            let rename_target = single.clone();
            item_count += 1;
            rows.push(make_row(
                "file-ctx-rename",
                "Rename...".to_owned(),
                false,
                Box::new(move |this, window, cx| {
                    let dir_rel = parent_rel_path(&rename_target);
                    let base = Path::new(&rename_target)
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or(rename_target.as_str());
                    this.open_file_name_prompt(
                        FileNamePromptKind::Rename,
                        dir_rel,
                        Some(rename_target.clone()),
                        base,
                        window,
                        cx,
                    );
                }),
                cx,
            ));
        }

        push_divider(&mut rows, &mut divider_count);

        let new_file_dir = dest_dir.clone();
        item_count += 1;
        rows.push(make_row(
            "file-ctx-new-file",
            "New file...".to_owned(),
            false,
            Box::new(move |this, window, cx| {
                this.open_file_name_prompt(
                    FileNamePromptKind::NewFile,
                    new_file_dir.clone(),
                    None,
                    "",
                    window,
                    cx,
                );
            }),
            cx,
        ));

        let new_folder_dir = dest_dir;
        item_count += 1;
        rows.push(make_row(
            "file-ctx-new-folder",
            "New folder...".to_owned(),
            false,
            Box::new(move |this, window, cx| {
                this.open_file_name_prompt(
                    FileNamePromptKind::NewFolder,
                    new_folder_dir.clone(),
                    None,
                    "",
                    window,
                    cx,
                );
            }),
            cx,
        ));

        item_count += 1;
        rows.push(make_row(
            "file-ctx-refresh",
            "Refresh".to_owned(),
            false,
            Box::new(|this, _, cx| {
                this.file_tree.update(cx, |pane, cx| pane.refresh(cx));
            }),
            cx,
        ));

        if let Some(ref single) = single_path
            && !is_remote
            && root.join(single).exists()
        {
            push_divider(&mut rows, &mut divider_count);

            let reveal_label = if cfg!(target_os = "macos") {
                "Reveal in Finder"
            } else {
                "Show in folder"
            };
            let reveal_target = single.clone();
            item_count += 1;
            rows.push(make_row(
                "file-ctx-reveal-local",
                reveal_label.to_owned(),
                false,
                Box::new(move |this, _, cx| {
                    this.reveal_local_file_tree_path(&reveal_target, cx);
                }),
                cx,
            ));

            let open_ext_target = single.clone();
            item_count += 1;
            rows.push(make_row(
                "file-ctx-open-external",
                "Open in default app".to_owned(),
                false,
                Box::new(move |this, _, cx| {
                    this.open_external_local_file_tree_path(&open_ext_target, cx);
                }),
                cx,
            ));
        }

        if n > 0 {
            push_divider(&mut rows, &mut divider_count);

            let delete_label = if n == 1 {
                format!("Delete {} permanently...", paths[0])
            } else {
                format!("Delete {n} items permanently...")
            };
            let delete_paths = paths;
            item_count += 1;
            rows.push(make_row(
                "file-ctx-delete",
                delete_label,
                true,
                Box::new(move |this, window, cx| {
                    this.open_file_confirm_delete(delete_paths.clone(), window, cx);
                }),
                cx,
            ));
        }

        let estimated_height = 8.0 + (item_count as f32) * 26.0 + (divider_count as f32) * 9.0;
        let viewport = window.viewport_size();
        let win_w = f32::from(viewport.width);
        let win_h = f32::from(viewport.height);
        let raw_x = f32::from(menu.position.x);
        let raw_y = f32::from(menu.position.y);

        let clamped_x = if win_w > 1.0 {
            let max_x = (win_w - FILE_CONTEXT_MENU_WIDTH_PX - FILE_CONTEXT_MENU_MARGIN_PX)
                .max(FILE_CONTEXT_MENU_MARGIN_PX);
            raw_x.clamp(FILE_CONTEXT_MENU_MARGIN_PX, max_x)
        } else {
            raw_x.max(FILE_CONTEXT_MENU_MARGIN_PX)
        };
        let clamped_y = if win_h > 1.0 {
            let max_y = (win_h - estimated_height - FILE_CONTEXT_MENU_MARGIN_PX)
                .max(FILE_CONTEXT_MENU_MARGIN_PX);
            raw_y.clamp(FILE_CONTEXT_MENU_MARGIN_PX, max_y)
        } else {
            raw_y.max(FILE_CONTEXT_MENU_MARGIN_PX)
        };

        let card = div()
            .id("file-context-menu")
            .debug_selector(|| "file-context-menu".into())
            .absolute()
            .left(px(clamped_x))
            .top(px(clamped_y))
            .w(px(FILE_CONTEXT_MENU_WIDTH_PX))
            .py(px(4.0))
            .rounded(px(RADIUS_MD))
            .border_1()
            .border_color(palette.border)
            .bg(palette.bg_surface)
            .shadow_lg()
            .flex()
            .flex_col()
            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                cx.stop_propagation();
            })
            .on_mouse_down(MouseButton::Right, |_, _, cx| {
                cx.stop_propagation();
            })
            .children(rows);

        div()
            .id("file-context-menu-backdrop")
            .absolute()
            .inset_0()
            .occlude()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    cx.stop_propagation();
                    this.file_context_menu = None;
                    cx.notify();
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, _, _, cx| {
                    cx.stop_propagation();
                    this.file_context_menu = None;
                    cx.notify();
                }),
            )
            .child(card)
            .into_any_element()
    }

    fn render_workspace_dialog(&self, palette: &BeepPalette, cx: &mut Context<Self>) -> AnyElement {
        let Some(ref dialog_state) = self.workspace_dialog else {
            return div().into_any_element();
        };
        let palette = *palette;
        let scrim_bg = if palette.dark {
            Hsla::from(rgb(0x000000)).opacity(0.55)
        } else {
            palette.fg.opacity(0.22)
        };
        let lit_top = div()
            .w_full()
            .h(px(1.0))
            .bg(palette.dark_tint(0.08, palette.border));

        // The drawing page is a sheet of its own over the whole window.
        if let WorkspaceDialog::Draw { view, .. } = dialog_state {
            return div()
                .id("draw-scrim")
                .absolute()
                .inset_0()
                .occlude()
                .bg(scrim_bg)
                .child(view.clone())
                .into_any_element();
        }

        let body = match dialog_state {
            WorkspaceDialog::Continue { row, agent, model } => {
                use crate::composer::{
                    build_harness_rail, efforts_for_agent, model_rows_for_agent,
                };
                let models = self.controller.models_arc();
                let allowed = row.project_id.as_deref().and_then(|id| {
                    let projects = self.controller.projects_arc();
                    let project = projects.iter().find(|project| project.id == id)?;
                    project.harnesses.clone()
                });
                let mut options = div()
                    .id("continue-choices")
                    .max_h(px(320.))
                    .overflow_y_scroll();
                let choices: Vec<(String, String)> = match (agent, model) {
                    (None, _) => build_harness_rail(&models, &row.agent, false, allowed.as_deref())
                        .into_iter()
                        .filter(|a| a.enabled && !a.active)
                        .map(|a| (a.agent, a.label))
                        .collect(),
                    (Some(a), None) => {
                        model_rows_for_agent(a, &models, &self.controller.model_rules(), "")
                            .0
                            .into_iter()
                            .map(|m| (m.value, m.label))
                            .collect()
                    }
                    (Some(a), Some(_)) => std::iter::once((String::new(), "Default".into()))
                        .chain(
                            efforts_for_agent(a)
                                .iter()
                                .map(|e| (e.value.into(), e.label.into())),
                        )
                        .collect(),
                };
                if choices.is_empty() {
                    options = options.child("No other agents available");
                }
                for (idx, (value, label)) in choices.into_iter().enumerate() {
                    options = options.child(
                        div()
                            .id(("continue-choice", idx))
                            .cursor_pointer()
                            .p(px(7.))
                            .hover(move |s| s.bg(palette.hover))
                            .child(label)
                            .on_click(cx.listener(move |this, _, window, cx| {
                                let Some(WorkspaceDialog::Continue { row, agent, model }) =
                                    &mut this.workspace_dialog
                                else {
                                    return;
                                };
                                if agent.is_none() {
                                    agent.replace(value.clone());
                                    this.controller.refresh_models_for_session(
                                        row.machine_id.clone(),
                                        value.clone(),
                                    );
                                } else if let Some(a) = agent.as_ref() {
                                    let choosing_effort = model.is_some();
                                    if !choosing_effort {
                                        model.replace(value.clone());
                                    }
                                    if choosing_effort || efforts_for_agent(a).is_empty() {
                                        let Some((prompt, images)) =
                                            this.composer.update(cx, |composer, cx| {
                                                composer.continuation_prompt(row, window, cx)
                                            })
                                        else {
                                            this.workspace_dialog = None;
                                            this.last_error = Some(
                                                "Finish uploading files before continuing.".into(),
                                            );
                                            cx.notify();
                                            return;
                                        };
                                        this.controller.continue_session(
                                            row,
                                            a.clone(),
                                            model.clone().filter(|v| !v.is_empty()),
                                            prompt,
                                            images,
                                            (choosing_effort && !value.is_empty())
                                                .then(|| value.clone()),
                                        );
                                        this.workspace_dialog = None;
                                        this.set_screen(MainScreen::Session);
                                        this.new_session_mode = false;
                                        this.sync_selection_from_controller(cx);
                                        this.focus_chat_composer(window, cx);
                                    }
                                }
                                cx.notify();
                            })),
                    );
                }
                let heading = match (agent, model) {
                    (None, _) => "Continue with".to_owned(),
                    (Some(a), None) => format!("Choose a model for {a}"),
                    _ => "Choose thinking effort".into(),
                };
                div()
                    .flex()
                    .flex_col()
                    .p(px(14.))
                    .gap(px(8.))
                    .text_color(palette.fg)
                    .child(heading)
                    .child(options)
                    .child(
                        div()
                            .id("continue-back")
                            .cursor_pointer()
                            .text_color(palette.muted)
                            .child(if agent.is_some() { "Back" } else { "Cancel" })
                            .on_click(cx.listener(|this, _, window, cx| {
                                if let Some(WorkspaceDialog::Continue { agent, model, .. }) =
                                    &mut this.workspace_dialog
                                    && model.take().is_none()
                                    && agent.take().is_none()
                                {
                                    this.dismiss_workspace_dialog(window, cx);
                                }
                                cx.notify();
                            })),
                    )
            }
            WorkspaceDialog::Question {
                question, input, ..
            } => {
                let workspace = cx.weak_entity();
                let card = crate::approval_card::render_approval_card(
                    &crate::approval_card::ApprovalCardData::from(question),
                    &palette,
                    Rc::new(move |id, answer, window, cx| {
                        let _ = workspace.update(cx, |this, cx| {
                            this.answer_home_question(&id, answer, window, cx)
                        });
                    }),
                );
                let mut body = div()
                    .flex()
                    .flex_col()
                    .p(px(12.))
                    .gap(px(10.))
                    .text_color(palette.fg)
                    .child(
                        div()
                            .id("home-question")
                            .max_h(px(320.))
                            .overflow_y_scrollbar()
                            .child(card),
                    );
                if question.allow_free_text {
                    body = body.child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(10.))
                            .child(div().flex_1().min_w_0().child(Input::new(input).w_full()))
                            .child(
                                div()
                                    .id("home-answer")
                                    .cursor_pointer()
                                    .text_color(palette.accent)
                                    .child("Send")
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.confirm_workspace_dialog(window, cx)
                                    })),
                            ),
                    );
                }
                body.child(
                    div()
                        .id("close-question")
                        .cursor_pointer()
                        .text_color(palette.muted)
                        .child("Close")
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.dismiss_workspace_dialog(window, cx)
                        })),
                )
            }
            WorkspaceDialog::Panel { title, view, .. } => div()
                .flex()
                .flex_col()
                .gap(px(10.))
                .p(px(14.))
                .text_color(palette.fg)
                .child(
                    div().flex().justify_between().child(title.clone()).child(
                        div()
                            .id("close-panel")
                            .cursor_pointer()
                            .text_size(px(12.))
                            .child("Close")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.dismiss_workspace_dialog(window, cx)
                            })),
                    ),
                )
                .child(view.clone()),
            WorkspaceDialog::Draw { .. } => div(), // returned above
            WorkspaceDialog::History(view) => div()
                .flex()
                .flex_col()
                .gap(px(10.))
                .p(px(14.))
                .text_color(palette.fg)
                .child(
                    div().flex().justify_between().child("Git history").child(
                        div()
                            .id("close-history")
                            .cursor_pointer()
                            .text_size(px(12.))
                            .child("Close")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.dismiss_workspace_dialog(window, cx)
                            })),
                    ),
                )
                .child(view.clone()),
            WorkspaceDialog::Move { row, busy, status } => {
                let mut content = div()
                    .flex()
                    .flex_col()
                    .p(px(16.))
                    .gap(px(12.))
                    .text_color(palette.fg)
                    .child(format!("Move from {}", row.machine_name))
                    .child(row.title.clone())
                    .child(if *busy {
                        "Checking move...".into()
                    } else {
                        status.message.clone()
                    });
                if !busy {
                    if let Some(target) = &status.destination {
                        let target = target.clone();
                        let id = row.id.clone();
                        content = content.child(
                            div()
                                .id("open-moved")
                                .cursor_pointer()
                                .text_color(palette.accent)
                                .child("Open moved session")
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.dismiss_workspace_dialog(window, cx);
                                    this.activate_session_preserving_screen(
                                        target.clone(),
                                        id.clone(),
                                        cx,
                                    );
                                })),
                        );
                    } else if status.can_cancel {
                        content = content.child(
                            div()
                                .id("cancel-move")
                                .cursor_pointer()
                                .text_color(palette.err)
                                .child("Cancel move")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.run_move(SessionMoveAction::Cancel, cx)
                                })),
                        );
                    } else {
                        let mut hosts = div()
                            .id("move-hosts")
                            .max_h(px(215.))
                            .overflow_y_scrollbar()
                            .flex()
                            .flex_col();
                        for host in self
                            .controller
                            .machines_arc()
                            .iter()
                            .filter(|m| m.online && m.id != row.machine_id)
                        {
                            let id = host.id.clone();
                            hosts = hosts.child(
                                div()
                                    .id(SharedString::from(format!("move-{id}")))
                                    .cursor_pointer()
                                    .p(px(6.))
                                    .text_color(palette.accent)
                                    .child(format!("Move to {}", host.name))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.run_move(SessionMoveAction::Start(id.clone()), cx)
                                    })),
                            );
                        }
                        content = content.child(hosts);
                    }
                }
                content.child(
                    div()
                        .flex()
                        .justify_end()
                        .gap(px(16.))
                        .child(
                            div()
                                .id("refresh-move")
                                .cursor_pointer()
                                .child("Refresh")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.run_move(SessionMoveAction::Status, cx)
                                })),
                        )
                        .child(
                            div()
                                .id("close-move")
                                .cursor_pointer()
                                .child("Close")
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.dismiss_workspace_dialog(window, cx)
                                })),
                        ),
                )
            }
            WorkspaceDialog::AddProject {
                source,
                machine,
                name,
                path,
                saving,
                error,
                browser,
            } => {
                let mut modes = div().flex().gap(px(14.));
                for (mode, label) in [
                    (ProjectSource::Clone, "Clone"),
                    (ProjectSource::Create, "Create"),
                    (ProjectSource::Checkout, "Link checkout"),
                ] {
                    modes = modes.child(
                        div()
                            .id(label)
                            .cursor_pointer()
                            .text_color(if *source == mode {
                                palette.accent
                            } else {
                                palette.muted
                            })
                            .child(label)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if let Some(WorkspaceDialog::AddProject {
                                    source,
                                    error,
                                    saving: false,
                                    ..
                                }) = &mut this.workspace_dialog
                                {
                                    *source = mode;
                                    *error = None;
                                    cx.notify();
                                }
                            })),
                    );
                }
                let mut hosts = div()
                    .id("add-hosts")
                    .max_h(px(112.))
                    .overflow_y_scrollbar()
                    .flex()
                    .flex_col();
                for host in self.controller.machines_arc().iter().filter(|m| m.online) {
                    let id = host.id.clone();
                    hosts = hosts.child(
                        div()
                            .id(SharedString::from(format!("add-host-{id}")))
                            .cursor_pointer()
                            .p(px(4.))
                            .text_color(if *machine == id {
                                palette.accent
                            } else {
                                palette.muted
                            })
                            .child(host.name.clone())
                            .on_click(cx.listener(move |this, _, window, cx| {
                                if let Some(WorkspaceDialog::AddProject {
                                    machine,
                                    browser,
                                    path,
                                    saving: false,
                                    ..
                                }) = &mut this.workspace_dialog
                                {
                                    if *machine != id {
                                        *browser = None;
                                        path.update(cx, |field, cx| {
                                            field.set_value("", window, cx)
                                        });
                                        machine.clone_from(&id);
                                    }
                                    cx.notify();
                                }
                            })),
                    );
                }
                div()
                    .flex()
                    .flex_col()
                    .p(px(16.))
                    .gap(px(10.))
                    .text_color(palette.fg)
                    .child("Add project")
                    .child(
                        div()
                            .id("pick-local")
                            .cursor_pointer()
                            .text_color(palette.accent)
                            .child("Choose local checkouts...")
                            .on_click(cx.listener(|this, _, window, cx| {
                                if matches!(
                                    this.workspace_dialog,
                                    Some(WorkspaceDialog::AddProject { saving: false, .. })
                                ) {
                                    this.dismiss_workspace_dialog(window, cx);
                                    this.pick_local_checkouts(cx);
                                }
                            })),
                    )
                    .child(modes)
                    .child(hosts)
                    .child(if *source == ProjectSource::Create {
                        "New project name"
                    } else {
                        "Git repository URL or owner/repository"
                    })
                    .child(Input::new(name).w_full())
                    .child(if *source == ProjectSource::Checkout {
                        "Existing checkout path"
                    } else {
                        "Parent folder (optional)"
                    })
                    .child(Input::new(path).w_full())
                    .child(
                        div()
                            .id("browse-machine")
                            .cursor_pointer()
                            .text_color(palette.accent)
                            .child(if browser.is_some() {
                                "Hide folders"
                            } else {
                                "Browse folders"
                            })
                            .on_click(cx.listener(|this, _, _, cx| {
                                if let Some(WorkspaceDialog::AddProject {
                                    browser,
                                    machine,
                                    path,
                                    saving: false,
                                    ..
                                }) = &mut this.workspace_dialog
                                {
                                    if browser.take().is_none() {
                                        *browser = Some(cx.new(|cx| {
                                            crate::folder_picker::FolderPicker::new(
                                                this.controller.clone(),
                                                machine.clone(),
                                                path.clone(),
                                                cx,
                                            )
                                        }));
                                    }
                                    cx.notify();
                                }
                            })),
                    )
                    .children(browser.clone())
                    .child(error.clone().unwrap_or_default())
                    .child(
                        div()
                            .flex()
                            .justify_end()
                            .gap(px(16.))
                            .child(
                                div()
                                    .id("cancel-add")
                                    .cursor_pointer()
                                    .child(if *saving { "Hide" } else { "Cancel" })
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.dismiss_workspace_dialog(window, cx)
                                    })),
                            )
                            .child(
                                div()
                                    .id("confirm-add")
                                    .cursor_pointer()
                                    .text_color(palette.accent)
                                    .child(if *saving { "Adding..." } else { "Add project" })
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.confirm_workspace_dialog(window, cx)
                                    })),
                            ),
                    )
            }
            WorkspaceDialog::Instructions {
                input,
                history,
                saving,
                error,
            } => {
                let mut versions = div()
                    .id("instructions-history")
                    .flex()
                    .gap(px(10.))
                    .overflow_x_scroll();
                for (version, text) in history {
                    let text = text.clone();
                    versions = versions.child(
                        div()
                            .id(("version", *version))
                            .flex_shrink_0()
                            .cursor_pointer()
                            .text_color(palette.accent)
                            .child(format!("v{version}"))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                if let Some(WorkspaceDialog::Instructions {
                                    input,
                                    saving: false,
                                    ..
                                }) = &mut this.workspace_dialog
                                {
                                    *input = cx.new(|cx| {
                                        TextareaState::new(window, cx).default_value(text.clone())
                                    });
                                    input.update(cx, |state, cx| state.focus(window, cx));
                                    cx.notify();
                                }
                            })),
                    );
                }
                div()
                    .flex()
                    .flex_col()
                    .p(px(16.))
                    .gap(px(12.))
                    .text_color(palette.fg)
                    .child("Global instructions")
                    .child("Select a version to replace the draft. Save adds a version.")
                    .child(versions)
                    .child(
                        div().h(px(255.)).child(
                            Textarea::new(input)
                                .size_full()
                                .bg(palette.code_background()),
                        ),
                    )
                    .child(error.clone().unwrap_or_default())
                    .child(
                        div()
                            .flex()
                            .justify_end()
                            .gap(px(14.))
                            .child(
                                div()
                                    .id("cancel-edit")
                                    .cursor_pointer()
                                    .child("Cancel")
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.dismiss_workspace_dialog(window, cx)
                                    })),
                            )
                            .child(
                                div()
                                    .id("save-edit")
                                    .cursor_pointer()
                                    .text_color(palette.accent)
                                    .child(if *saving { "Saving..." } else { "Save" })
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.confirm_workspace_dialog(window, cx)
                                    })),
                            ),
                    )
            }
            WorkspaceDialog::Project {
                action,
                input,
                selected,
                ..
            } => {
                let (title, confirm) = match action {
                    GroupAction::JoinTeam => ("Join team", "Join"),
                    GroupAction::Remove => ("Remove group", "Remove"),
                    GroupAction::Rename => ("Rename group", "Save"),
                    GroupAction::Create => ("New group", "Create"),
                    GroupAction::Folders => ("Group folders", "Save"),
                };
                let mut content = div()
                    .flex()
                    .flex_col()
                    .p(px(16.))
                    .gap(px(12.))
                    .text_color(palette.fg)
                    .child(title);
                if *action == GroupAction::Remove {
                    content = content.child(format!(
                        "Remove {}? Projects and files will stay in place.",
                        input.read(cx).value()
                    ));
                } else {
                    content = content.child(Input::new(input).w_full());
                }
                if matches!(action, GroupAction::Create | GroupAction::Folders) {
                    let mut list = div()
                        .id("group-folders")
                        .max_h(px(260.))
                        .overflow_y_scrollbar()
                        .flex()
                        .flex_col();
                    for project in self.controller.projects_arc().iter() {
                        let id = project.id.clone();
                        let checked = selected.contains(&id);
                        list = list.child(
                            div()
                                .id(SharedString::from(format!("group-project-{id}")))
                                .cursor_pointer()
                                .p(px(6.))
                                .text_size(px(12.))
                                .text_color(if checked {
                                    palette.accent
                                } else {
                                    palette.muted
                                })
                                .child(format!(
                                    "{} {}",
                                    if checked { "[x]" } else { "[ ]" },
                                    project.label()
                                ))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if let Some(WorkspaceDialog::Project { selected, .. }) =
                                        &mut this.workspace_dialog
                                        && !selected.remove(&id)
                                    {
                                        selected.insert(id.clone());
                                    }
                                    cx.notify();
                                })),
                        );
                    }
                    content = content.child("Select at least one project").child(list);
                }
                content.child(
                    div()
                        .flex()
                        .justify_end()
                        .gap(px(12.))
                        .child(
                            div()
                                .id("project-cancel")
                                .cursor_pointer()
                                .child("Cancel")
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.dismiss_workspace_dialog(window, cx)
                                })),
                        )
                        .child(
                            div()
                                .id("project-save")
                                .cursor_pointer()
                                .text_color(palette.accent)
                                .child(confirm)
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.confirm_workspace_dialog(window, cx)
                                })),
                        ),
                )
            }
            WorkspaceDialog::NamePrompt {
                kind,
                dir_rel,
                input,
                error,
                ..
            } => {
                let (title, action_label) = match kind {
                    FileNamePromptKind::NewFile => ("New file", "Create"),
                    FileNamePromptKind::NewFolder => ("New folder", "Create"),
                    FileNamePromptKind::Rename => ("Rename", "Rename"),
                };
                let border_color = if error.is_some() {
                    palette.err
                } else {
                    palette.border_strong
                };
                let input_box = div()
                    .w_full()
                    .h(px(32.0))
                    .px(px(8.0))
                    .rounded(px(RADIUS_SM))
                    .border_1()
                    .border_color(border_color)
                    .bg(palette.bg_base)
                    .flex()
                    .items_center()
                    .child(
                        Input::new(input)
                            .appearance(false)
                            .xsmall()
                            .w_full()
                            .font_family(mono_font())
                            .text_size(px(12.5))
                            .text_color(palette.fg),
                    );

                let mut content = div().p(px(16.0)).flex().flex_col().gap(px(10.0)).child(
                    div()
                        .font_family(sans_font())
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_size(px(14.0))
                        .text_color(palette.fg)
                        .child(title),
                );

                if !dir_rel.is_empty() && *kind != FileNamePromptKind::Rename {
                    content = content.child(
                        div()
                            .font_family(mono_font())
                            .text_size(px(11.0))
                            .text_color(palette.muted)
                            .truncate()
                            .child(SharedString::from(format!("in {dir_rel}"))),
                    );
                }

                content = content.child(input_box);

                if let Some(err_text) = error {
                    content = content.child(
                        div()
                            .id("file-dialog-error")
                            .font_family(sans_font())
                            .text_size(px(11.5))
                            .text_color(palette.err)
                            .child(SharedString::from(err_text.clone())),
                    );
                }

                let confirm_bg = palette.accent;
                let confirm_hover = palette.accent.opacity(0.88);
                let buttons = div()
                    .pt(px(4.0))
                    .flex()
                    .items_center()
                    .justify_end()
                    .gap(px(8.0))
                    .child(
                        Button::new("file-dialog-cancel")
                            .ghost()
                            .small()
                            .label("Cancel")
                            .on_click(cx.listener(|this, _, window, cx| {
                                cx.stop_propagation();
                                this.dismiss_workspace_dialog(window, cx);
                            })),
                    )
                    .child(
                        div()
                            .id("file-dialog-confirm")
                            .h(px(28.0))
                            .px(px(12.0))
                            .rounded(px(RADIUS_SM))
                            .bg(confirm_bg)
                            .cursor_pointer()
                            .hover(move |s| s.bg(confirm_hover))
                            .flex()
                            .items_center()
                            .justify_center()
                            .font_family(sans_font())
                            .font_weight(FontWeight::MEDIUM)
                            .text_size(px(12.5))
                            .text_color(palette.on_accent)
                            .on_click(cx.listener(|this, _, window, cx| {
                                cx.stop_propagation();
                                this.confirm_workspace_dialog(window, cx);
                            }))
                            .child(action_label),
                    );

                content.child(buttons)
            }
            WorkspaceDialog::ConfirmDelete { paths } => {
                let n = paths.len();
                let title = if n == 1 {
                    format!("Delete {} permanently?", paths[0])
                } else {
                    format!("Delete {n} items permanently?")
                };
                let action_label = if n == 1 {
                    "Delete 1 item".to_owned()
                } else {
                    format!("Delete {n} items")
                };

                let max_shown = 8usize;
                let mut list_box = div()
                    .w_full()
                    .px(px(10.0))
                    .py(px(8.0))
                    .rounded(px(RADIUS_SM))
                    .border_1()
                    .border_color(palette.border)
                    .bg(palette.bg_base)
                    .flex()
                    .flex_col()
                    .gap(px(3.0));
                for p in paths.iter().take(max_shown) {
                    list_box = list_box.child(
                        div()
                            .font_family(mono_font())
                            .text_size(px(11.5))
                            .text_color(palette.fg)
                            .truncate()
                            .child(SharedString::from(p.clone())),
                    );
                }
                if n > max_shown {
                    let extra = n - max_shown;
                    list_box = list_box.child(
                        div()
                            .font_family(chrome_font())
                            .text_size(px(11.0))
                            .text_color(palette.muted)
                            .child(SharedString::from(format!("...and {extra} more"))),
                    );
                }

                let delete_bg = palette.err;
                let delete_hover = palette.err.opacity(0.88);
                let buttons = div()
                    .pt(px(4.0))
                    .flex()
                    .items_center()
                    .justify_end()
                    .gap(px(8.0))
                    .child(
                        Button::new("file-dialog-cancel")
                            .ghost()
                            .small()
                            .label("Cancel")
                            .on_click(cx.listener(|this, _, window, cx| {
                                cx.stop_propagation();
                                this.dismiss_workspace_dialog(window, cx);
                            })),
                    )
                    .child(
                        div()
                            .id("file-dialog-confirm-delete")
                            .h(px(28.0))
                            .px(px(12.0))
                            .rounded(px(RADIUS_SM))
                            .bg(delete_bg)
                            .cursor_pointer()
                            .hover(move |s| s.bg(delete_hover))
                            .flex()
                            .items_center()
                            .justify_center()
                            .font_family(sans_font())
                            .font_weight(FontWeight::MEDIUM)
                            .text_size(px(12.5))
                            .text_color(Hsla::from(rgb(0xFFFFFF)))
                            .on_click(cx.listener(|this, _, window, cx| {
                                cx.stop_propagation();
                                this.confirm_workspace_dialog(window, cx);
                            }))
                            .child(SharedString::from(action_label)),
                    );

                div()
                    .p(px(16.0))
                    .flex()
                    .flex_col()
                    .gap(px(10.0))
                    .child(
                        div()
                            .font_family(sans_font())
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_size(px(14.0))
                            .text_color(palette.fg)
                            .truncate()
                            .child(SharedString::from(title)),
                    )
                    .child(list_box)
                    .child(
                        div()
                            .font_family(sans_font())
                            .text_size(px(12.0))
                            .text_color(palette.muted)
                            .child("Folders include everything inside. This cannot be undone."),
                    )
                    .child(buttons)
            }
        };

        let card = div()
            .id("file-dialog-card")
            .debug_selector(|| "file-dialog-card".into())
            .w(px(match dialog_state {
                WorkspaceDialog::Panel { width, .. } => *width,
                WorkspaceDialog::History(_) => PANEL_WIDTH_PX,
                _ => FILE_DIALOG_WIDTH_PX,
            }))
            .max_w(gpui_kit::relative(0.94))
            .rounded(px(RADIUS_MD))
            .border_1()
            .border_color(palette.border_strong)
            .bg(palette.bg_surface)
            .shadow_lg()
            .overflow_hidden()
            .flex()
            .flex_col()
            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                cx.stop_propagation();
            })
            .child(lit_top)
            .child(body);

        div()
            .id("file-dialog-backdrop")
            .absolute()
            .inset_0()
            .occlude()
            .bg(scrim_bg)
            .flex()
            .items_center()
            .justify_center()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    cx.stop_propagation();
                    this.dismiss_workspace_dialog(window, cx);
                }),
            )
            .child(panel_entry(card, "dialog-entry", cx))
            .into_any_element()
    }

    fn build_chat_handlers(workspace: &gpui_kit::WeakEntity<Self>) -> ChatPaneHandlers {
        ChatPaneHandlers {
            on_reopen_dock: Rc::new({
                let workspace = workspace.clone();
                move |_, cx| {
                    let _ = workspace.update(cx, |this, cx| this.reopen_right_dock(cx));
                }
            }),
            on_toggle_diff: Rc::new({
                let workspace = workspace.clone();
                move |_, cx| {
                    let _ = workspace.update(cx, |this, cx| this.toggle_diff(cx));
                }
            }),
            on_toggle_files: Rc::new({
                let workspace = workspace.clone();
                move |_, cx| {
                    let _ = workspace.update(cx, |this, cx| this.toggle_files(cx));
                }
            }),
            on_toggle_devices: Rc::new({
                let workspace = workspace.clone();
                move |_, cx| {
                    let _ = workspace.update(cx, |this, cx| this.toggle_devices(cx));
                }
            }),
            on_toggle_terminal: Rc::new({
                let workspace = workspace.clone();
                move |window, cx| {
                    let _ = workspace.update(cx, |this, cx| this.toggle_terminal(window, cx));
                }
            }),
            on_toggle_preview: Rc::new({
                let workspace = workspace.clone();
                move |window, cx| {
                    let _ = workspace.update(cx, |this, cx| this.toggle_preview(window, cx));
                }
            }),
            on_toggle_todos: Rc::new({
                let workspace = workspace.clone();
                move |_, cx| {
                    let _ = workspace.update(cx, |this, cx| {
                        this.todos_expanded = !this.todos_expanded;
                        cx.notify();
                    });
                }
            }),
            on_show_all_entries: Rc::new({
                let workspace = workspace.clone();
                move |_, cx| {
                    let _ = workspace.update(cx, |this, cx| {
                        this.show_all_entries = true;
                        cx.notify();
                    });
                }
            }),
            on_dismiss_error: Rc::new({
                let workspace = workspace.clone();
                move |_, cx| {
                    let _ = workspace.update(cx, |this, cx| {
                        this.last_error = None;
                        cx.notify();
                    });
                }
            }),
            on_answer_question: Some(Rc::new({
                let workspace = workspace.clone();
                move |question_id, option_id, _, cx| {
                    let _ = workspace.update(cx, |this, cx| {
                        this.answer_active_question(question_id, option_id, cx);
                    });
                }
            })),
            on_openui_action: Some(Rc::new({
                let workspace = workspace.clone();
                move |action, _, cx| {
                    let _ = workspace.update(cx, |this, cx| this.handle_openui_action(action, cx));
                }
            })),
            on_link_click: Some(Arc::new({
                let workspace = workspace.clone();
                move |url: &str, window, cx| {
                    let target = url.to_owned();
                    let _ = workspace.update(cx, |this, cx| {
                        this.open_markdown_link(&target, window, cx);
                    });
                }
            })),
        }
    }

    fn render_vertical_splitter(
        &self,
        id: &'static str,
        axis: ResizeAxis,
        overlaps_sidebar: bool,
        palette: &BeepPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let palette = *palette;
        let is_dragging = self.active_resize.is_some_and(|r| r.axis == axis);
        let highlight = palette.accent.opacity(0.45);
        // Both sidebar variants draw their own right edge under the resize target.
        let line_color = if is_dragging {
            highlight
        } else if overlaps_sidebar {
            Hsla::transparent_black()
        } else {
            palette.dark_tint(0.06, palette.border)
        };

        let mut splitter = div()
            .id(id)
            .group(id)
            .w(px(RESIZE_SPLITTER_THICKNESS_PX))
            .h_full()
            .flex_shrink_0()
            .cursor_col_resize()
            .flex()
            .items_center()
            .justify_center()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    this.begin_or_reset_pane_resize(axis, event, cx);
                }),
            )
            .child(
                div()
                    .w(px(1.0))
                    .h_full()
                    .bg(line_color)
                    .group_hover(id, move |s| s.bg(highlight)),
            );

        if overlaps_sidebar {
            splitter = splitter.ml(px(-3.0));
        }

        splitter.into_any_element()
    }

    fn render_horizontal_splitter(
        &self,
        axis: ResizeAxis,
        id: &'static str,
        palette: &BeepPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let palette = *palette;
        let is_dragging = self.active_resize.is_some_and(|r| r.axis == axis);
        let highlight = palette.accent.opacity(0.45);
        let line_color = if is_dragging {
            highlight
        } else {
            palette.dark_tint(0.06, palette.border)
        };

        div()
            .id(id)
            .group(id)
            .h(px(RESIZE_SPLITTER_THICKNESS_PX))
            .w_full()
            .flex_shrink_0()
            .cursor_row_resize()
            .flex()
            .items_center()
            .justify_center()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    this.begin_or_reset_pane_resize(axis, event, cx);
                }),
            )
            .child(
                div()
                    .h(px(1.0))
                    .w_full()
                    .bg(line_color)
                    .group_hover(id, move |s| s.bg(highlight)),
            )
            .into_any_element()
    }

    fn render_drop_zone(
        &self,
        target: DockDrop,
        top: f32,
        height: f32,
        palette: &BeepPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let accent = palette.accent;
        let label = match target {
            DockDrop::KeepTop => "Keep on top, split rest down",
            DockDrop::PushDown => "Split at top right",
            DockDrop::Place(DockSlot::Top) | DockDrop::RightEdge => "Dock on the right",
            DockDrop::Place(DockSlot::Below) => "Dock below conversation",
            DockDrop::Place(DockSlot::Bottom) => "Dock at bottom right",
        };
        div()
            .id(label)
            .absolute()
            .top(gpui_kit::relative(top))
            .h(gpui_kit::relative(height))
            .left(gpui_kit::relative(
                if matches!(target, DockDrop::RightEdge) {
                    0.8
                } else {
                    0.
                },
            ))
            .right(px(0.))
            .opacity(0.)
            .bg(palette.sheet.opacity(0.92))
            .border_1()
            .border_color(accent)
            .flex()
            .items_center()
            .justify_center()
            .drag_over::<DraggedDockTab>(|style, _, _, _| style.opacity(1.))
            .on_drop(
                cx.listener(move |this, drag: &DraggedDockTab, _, cx| match target {
                    DockDrop::Place(slot) => this.drop_dock_tab(*drag, slot, None, cx),
                    DockDrop::RightEdge => this.drop_dock_tab(*drag, DockSlot::Top, None, cx),
                    DockDrop::KeepTop | DockDrop::PushDown => this.split_at_top(*drag, cx),
                }),
            )
            .child(div().text_size(px(11.)).text_color(palette.fg).child(label))
            .into_any_element()
    }

    fn split_at_top(&mut self, drag: DraggedDockTab, cx: &mut Context<Self>) {
        if !self.bottom_dock_tabs.is_empty() || self.slot_for_tab(drag.tab) != Some(drag.from) {
            return;
        }
        let previous = self.right_dock;
        if drag.from != DockSlot::Top {
            self.drop_dock_tab(drag, DockSlot::Top, None, cx);
        }
        self.top_dock_tabs.retain(|t| *t != drag.tab);
        self.bottom_dock_tabs = std::mem::replace(&mut self.top_dock_tabs, vec![drag.tab]);
        self.right_dock = drag.tab.to_dock_mode();
        self.right_bottom_dock = if previous != self.right_dock && previous != RightDockMode::Closed
        {
            Some(previous)
        } else {
            self.bottom_dock_tabs.first().map(|t| t.to_dock_mode())
        };
        self.hydrate_dock_mode(self.right_dock, cx);
        if let Some(mode) = self.right_bottom_dock {
            self.hydrate_dock_mode(mode, cx);
        }
        self.save_dock_layout();
        cx.notify();
    }

    fn render_chat_find_bar(
        &self,
        query: &str,
        match_idx: usize,
        total_matches: usize,
        palette: &BeepPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let palette = *palette;
        let bar_bg = if palette.dark {
            palette.bg_base
        } else {
            palette.frame
        };
        let counter_label = format_chat_find_counter(query, match_idx, total_matches);
        let nav_enabled = total_matches > 0;
        let nav_fg = if nav_enabled {
            palette.muted
        } else {
            palette.dim.opacity(0.55)
        };

        let mut inner = div()
            .w_full()
            .max_w(px(CHAT_COLUMN_MAX_WIDTH_PX))
            .h_full()
            .flex()
            .items_center()
            .gap(px(8.0))
            .child(icons::render_glyph(
                icons::UiGlyph::Search,
                13.0,
                palette.muted,
            ))
            .child(
                div().flex_1().min_w_0().child(
                    Input::new(&self.chat_find_input)
                        .appearance(false)
                        .bordered(false)
                        .focus_bordered(false)
                        .xsmall()
                        .w_full()
                        .font_family(sans_font())
                        .text_size(px(12.5))
                        .text_color(palette.fg),
                ),
            );

        if !counter_label.is_empty() {
            inner = inner.child(
                div()
                    .flex_shrink_0()
                    .px(px(4.0))
                    .font_family(chrome_font())
                    .text_size(px(11.0))
                    .text_color(if total_matches == 0 {
                        palette.dim
                    } else {
                        palette.muted
                    })
                    .child(SharedString::from(counter_label)),
            );
        }

        let prev_btn = div()
            .id("chat-find-prev-btn")
            .w(px(22.0))
            .h(px(22.0))
            .flex_shrink_0()
            .rounded(px(RADIUS_XS))
            .cursor_pointer()
            .hover(move |s| if nav_enabled { s.bg(palette.hover) } else { s })
            .flex()
            .items_center()
            .justify_center()
            .on_click(cx.listener(|this, _, _, cx| {
                this.step_chat_find(false, cx);
            }))
            .child(icons::chevron_up(nav_fg));

        let next_btn = div()
            .id("chat-find-next-btn")
            .w(px(22.0))
            .h(px(22.0))
            .flex_shrink_0()
            .rounded(px(RADIUS_XS))
            .cursor_pointer()
            .hover(move |s| if nav_enabled { s.bg(palette.hover) } else { s })
            .flex()
            .items_center()
            .justify_center()
            .on_click(cx.listener(|this, _, _, cx| {
                this.step_chat_find(true, cx);
            }))
            .child(icons::chevron_down(nav_fg));

        let close_btn = div()
            .id("chat-find-close-btn")
            .w(px(22.0))
            .h(px(22.0))
            .flex_shrink_0()
            .rounded(px(RADIUS_XS))
            .cursor_pointer()
            .hover(move |s| s.bg(palette.hover))
            .flex()
            .items_center()
            .justify_center()
            .on_click(cx.listener(|this, _, window, cx| {
                this.close_chat_find(window, cx);
            }))
            .child(icons::close(palette.muted));

        inner = inner.child(
            div()
                .flex_shrink_0()
                .flex()
                .items_center()
                .gap(px(2.0))
                .child(prev_btn)
                .child(next_btn)
                .child(close_btn),
        );

        div()
            .id("chat-find-bar")
            .h(px(CHAT_FIND_BAR_HEIGHT_PX))
            .w_full()
            .px(px(20.0))
            .bg(bar_bg)
            .border_b_1()
            .border_color(palette.border)
            .flex()
            .items_center()
            .justify_center()
            .child(inner)
            .into_any_element()
    }

    #[allow(clippy::too_many_arguments)]
    fn render_active_right_dock(
        &self,
        active_detail: Option<&SessionDetail>,
        projects: &[ProjectSummary],
        sessions: &[SessionRow],
        open_diff: Option<&WorktreeDiff>,
        width_px: f32,
        bottom_height_px: f32,
        zoomed: bool,
        palette: &BeepPalette,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if self.right_dock == RightDockMode::Closed {
            return None;
        }
        if self.right_dock == RightDockMode::Terminal && self.screen == MainScreen::Terminals {
            return None;
        }

        let shown_diff = self.custom_diff.as_deref().or(open_diff);
        let artifacts: &[SessionArtifactItem] = if active_detail.is_some() {
            &self.cached_artifacts
        } else {
            &[]
        };
        let subagents_count = if active_detail.is_some() {
            self.cached_subagents_count
        } else {
            0
        };
        let changes_count = shown_diff.map(|d| d.file_count()).unwrap_or(0);

        let project_path = self
            .project_id
            .as_deref()
            .and_then(|pid| projects.iter().find(|p| p.id == pid))
            .and_then(|p| p.local_path.as_deref());
        let branch_label = compute_active_branch_label(active_detail, shown_diff, project_path);

        let top_tab_bar = self.render_dock_slot_tab_bar(
            DockSlot::Top,
            self.right_dock,
            &self.top_dock_tabs,
            changes_count,
            artifacts.len(),
            subagents_count,
            branch_label.as_deref(),
            palette,
            cx,
        );

        let top_body = self.render_dock_mode_body(
            self.right_dock,
            active_detail,
            sessions,
            artifacts,
            palette,
            cx,
        )?;

        let mut top_body_wrapper = div()
            .relative()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_hidden()
            .child(top_body);

        if cx.has_active_drag()
            && let Some(from) = self.drag_source.get()
        {
            if !self.bottom_dock_tabs.is_empty() {
                if from != DockSlot::Top {
                    top_body_wrapper = top_body_wrapper.child(self.render_drop_zone(
                        DockDrop::Place(DockSlot::Top),
                        0.,
                        1.,
                        palette,
                        cx,
                    ));
                }
            } else if from == DockSlot::Top && self.top_dock_tabs.len() > 1 {
                top_body_wrapper = top_body_wrapper
                    .child(self.render_drop_zone(DockDrop::KeepTop, 0., 0.45, palette, cx))
                    .child(self.render_drop_zone(
                        DockDrop::Place(DockSlot::Bottom),
                        0.45,
                        0.55,
                        palette,
                        cx,
                    ));
            } else if from != DockSlot::Top {
                top_body_wrapper = top_body_wrapper
                    .child(self.render_drop_zone(DockDrop::PushDown, 0., 0.28, palette, cx))
                    .child(self.render_drop_zone(
                        DockDrop::Place(DockSlot::Top),
                        0.28,
                        0.44,
                        palette,
                        cx,
                    ))
                    .child(self.render_drop_zone(
                        DockDrop::Place(DockSlot::Bottom),
                        0.72,
                        0.28,
                        palette,
                        cx,
                    ));
            }
        }

        let top_pane = div()
            .relative()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_hidden()
            .child(top_tab_bar)
            .child(top_body_wrapper);

        let mut dock = div()
            .id("beep-right-dock")
            .relative()
            .h_full()
            .bg(palette.sheet)
            .flex()
            .flex_col()
            .overflow_hidden()
            .child(top_pane);

        dock = if zoomed {
            dock.flex_1().min_w_0()
        } else {
            dock.w(px(width_px)).flex_shrink_0()
        };

        if !self.bottom_dock_tabs.is_empty() {
            let bottom_mode = self
                .right_bottom_dock
                .filter(|m| *m != RightDockMode::Closed && *m != self.right_dock)
                .or_else(|| {
                    self.bottom_dock_tabs
                        .iter()
                        .copied()
                        .map(DockTabKind::to_dock_mode)
                        .find(|m| *m != self.right_dock)
                });
            if let Some(bottom_mode) = bottom_mode
                && !(bottom_mode == RightDockMode::Terminal && self.screen == MainScreen::Terminals)
                && let Some(bottom_body) = self.render_dock_mode_body(
                    bottom_mode,
                    active_detail,
                    sessions,
                    artifacts,
                    palette,
                    cx,
                )
            {
                let bottom_tab_bar = self.render_dock_slot_tab_bar(
                    DockSlot::Bottom,
                    bottom_mode,
                    &self.bottom_dock_tabs,
                    changes_count,
                    artifacts.len(),
                    subagents_count,
                    None,
                    palette,
                    cx,
                );
                let bottom_pane = div()
                    .id("beep-right-bottom-dock")
                    .h(px(bottom_height_px))
                    .flex_shrink_0()
                    .w_full()
                    .bg(palette.sheet)
                    .flex()
                    .flex_col()
                    .overflow_hidden()
                    .child(bottom_tab_bar)
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_h_0()
                            .w_full()
                            .overflow_hidden()
                            .relative()
                            .child(bottom_body)
                            .when(
                                cx.has_active_drag()
                                    && self
                                        .drag_source
                                        .get()
                                        .is_some_and(|from| from != DockSlot::Bottom),
                                |body| {
                                    body.child(self.render_drop_zone(
                                        DockDrop::Place(DockSlot::Bottom),
                                        0.,
                                        1.,
                                        palette,
                                        cx,
                                    ))
                                },
                            ),
                    );
                dock = dock
                    .child(self.render_horizontal_splitter(
                        ResizeAxis::RightBottomSplit,
                        "right-dock-bottom-splitter",
                        palette,
                        cx,
                    ))
                    .child(bottom_pane);
            }
        }

        Some(panel_entry(dock, "dock-entry", cx))
    }

    fn render_dock_mode_body(
        &self,
        mode: RightDockMode,
        active_detail: Option<&SessionDetail>,
        sessions: &[SessionRow],
        artifacts: &[SessionArtifactItem],
        palette: &BeepPalette,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let body = match mode {
            RightDockMode::Document(id) => {
                let body = if let Some(term) = self.extra_terminals.get(&id) {
                    term.clone().into_any_element()
                } else if let Some(chat) = self.conversations.get(&id) {
                    self.render_conversation(id, chat, *palette, cx)
                } else if let Some(viewer) = self.viewers.get(&id) {
                    viewer.view.clone().into_any_element()
                } else {
                    self.render_local_file_preview(id, palette, cx)
                };
                div()
                    .id(("document", id))
                    .size_full()
                    .flex()
                    .flex_col()
                    .child(body)
                    .into_any_element()
            }
            RightDockMode::Closed => return None,
            RightDockMode::Files => self.file_tree.clone().into_any_element(),
            RightDockMode::Diff => self.diff_pane.clone().into_any_element(),
            RightDockMode::Artifacts => self.render_artifacts_dock_body(artifacts, palette, cx),
            RightDockMode::Subagents => {
                let subagents: Vec<&SessionRow> = match active_detail.map(|d| d.row.id.as_str()) {
                    Some(parent_id) => sessions
                        .iter()
                        .filter(|row| row.parent_id.as_deref() == Some(parent_id))
                        .collect(),
                    None => Vec::new(),
                };
                self.render_subagents_dock_body(active_detail, sessions, &subagents, palette, cx)
            }
            RightDockMode::Devices => self.device_pane.clone().into_any_element(),
            RightDockMode::Terminal => self.terminal.clone().into_any_element(),
            RightDockMode::HtmlPreview => self.preview.clone().into_any_element(),
            RightDockMode::PdfPreview => return None,
            RightDockMode::Model3dPreview => return None,
            RightDockMode::SvgPreview => return None,
            RightDockMode::FilePreview => return None,
        };
        if mode.is_preview()
            && mode != RightDockMode::PdfPreview
            && self.preview_origin == RightDockMode::Artifacts
            && let Some(path) = &self.selected_artifact
            && artifacts.iter().any(|item| item.resolved_path == *path)
        {
            let path_for_copy = path.to_string_lossy().into_owned();
            let mut actions = div()
                .flex()
                .gap(px(12.))
                .px(px(10.))
                .py(px(6.))
                .text_size(px(12.))
                .text_color(palette.accent)
                .child(
                    div()
                        .id("toggle-artifacts")
                        .cursor_pointer()
                        .child(if self.artifact_collapsed {
                            "Show list"
                        } else {
                            "Hide list"
                        })
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.artifact_collapsed = !this.artifact_collapsed;
                            cx.notify()
                        })),
                )
                .child(
                    div()
                        .id("fold-artifact")
                        .cursor_pointer()
                        .child("Fold preview")
                        .on_click(cx.listener(|this, _, _, cx| this.open_artifacts_dock(cx))),
                )
                .child(
                    div()
                        .id("copy-artifact-path")
                        .cursor_pointer()
                        .child("Copy path")
                        .on_click(move |_, _, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(path_for_copy.clone()))
                        }),
                );
            if let Ok(relative) = path.strip_prefix(self.active_workspace_root())
                && !relative.as_os_str().is_empty()
                && relative
                    .components()
                    .all(|c| matches!(c, std::path::Component::Normal(_)))
            {
                let selected = path.clone();
                actions = actions.child(
                    div()
                        .id("artifact-open-file")
                        .cursor_pointer()
                        .child("Open file")
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.open_artifacts_dock(cx);
                            this.open_files_dock(cx);
                            this.file_tree
                                .update(cx, |tree, cx| tree.select_file(selected.clone(), cx));
                        })),
                );
            }
            return Some(
                div()
                    .size_full()
                    .flex()
                    .flex_col()
                    .when(!self.artifact_collapsed, |el| {
                        el.child(
                            div()
                                .h(px(self.artifact_height))
                                .min_h(px(48.))
                                .max_h(gpui_kit::relative(0.7))
                                .overflow_hidden()
                                .child(self.render_artifacts_dock_body(artifacts, palette, cx)),
                        )
                        .child(self.render_horizontal_splitter(
                            ResizeAxis::ArtifactList,
                            "artifact-splitter",
                            palette,
                            cx,
                        ))
                    })
                    .child(actions)
                    .child(div().flex_1().min_h_0().overflow_hidden().child(body))
                    .into_any_element(),
            );
        }
        Some(body)
    }

    #[allow(clippy::too_many_arguments)]
    fn render_dock_slot_tab_bar(
        &self,
        slot: DockSlot,
        slot_mode: RightDockMode,
        tabs: &[DockTabKind],
        changes_count: usize,
        artifacts_count: usize,
        subagents_count: usize,
        branch_label: Option<&str>,
        palette: &BeepPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let palette = *palette;
        let accent = palette.accent;
        let bar_bg = if palette.dark {
            palette.bg_base
        } else {
            palette.frame
        };

        let (tabs_id, scroll, visual_slot_offset) = match slot {
            DockSlot::Below => (
                "below-tabs",
                &self.below_scroll,
                self.top_dock_tabs.len() + self.bottom_dock_tabs.len(),
            ),
            DockSlot::Top => ("right-dock-tabs", &self.top_tab_scroll, 0),
            DockSlot::Bottom => (
                "right-bottom-dock-tabs",
                &self.bottom_tab_scroll,
                self.top_dock_tabs.len(),
            ),
        };

        let mut left_tabs = div()
            .id(tabs_id)
            .track_scroll(&scroll.handle)
            .flex_1()
            .h_full()
            .min_w(px(84.0))
            .overflow_x_scroll()
            .flex()
            .items_center()
            .gap(px(2.0));

        for (idx, &tab) in tabs.iter().enumerate() {
            let active = tab.to_dock_mode() == slot_mode;
            if active {
                scroll.reveal(slot_mode, idx);
            }
            let count = match tab {
                DockTabKind::Document(_) => None,
                DockTabKind::Changes => (changes_count > 0).then_some(changes_count),
                DockTabKind::Artifacts => (artifacts_count > 0).then_some(artifacts_count),
                DockTabKind::Agents => (subagents_count > 0).then_some(subagents_count),
                DockTabKind::Files | DockTabKind::Terminal | DockTabKind::Devices => None,
            };
            let shortcut_hint =
                dock_tab_shortcut_label(visual_slot_offset + idx, cfg!(target_os = "macos"));
            let tab_el = self.render_draggable_dock_tab(
                tab,
                slot,
                count,
                shortcut_hint,
                active,
                &palette,
                cx,
            );
            left_tabs = left_tabs.child(tab_el);
        }

        if slot_mode.is_preview() {
            scroll.reveal(slot_mode, tabs.len());
            let (preview_id, close_id) = match slot {
                DockSlot::Below => ("below-preview", "below-preview-close"),
                DockSlot::Top => ("right-dock-tab-preview", "right-dock-tab-preview-close"),
                DockSlot::Bottom => (
                    "right-bottom-dock-tab-preview",
                    "right-bottom-dock-tab-preview-close",
                ),
            };
            let preview_label = label("Preview").to_string();
            let fg = dock_tab_color(true, &palette);
            let close_hover = palette.dark_tint(0.08, palette.hover);
            left_tabs = left_tabs.child(
                dock_tab_pill(true, &palette)
                    .id(preview_id)
                    .max_w(px(180.0))
                    .child(icons::render_glyph(
                        icons::UiGlyph::File,
                        11.0,
                        palette.muted,
                    ))
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .font_family(chrome_font())
                            .font_weight(FontWeight::MEDIUM)
                            .text_size(px(10.5))
                            .text_color(fg)
                            .child(SharedString::from(preview_label)),
                    )
                    .child(
                        div()
                            .id(close_id)
                            .size(px(14.0))
                            .flex_shrink_0()
                            .rounded(px(RADIUS_XS))
                            .cursor_pointer()
                            .hover(move |s| s.bg(close_hover))
                            .flex()
                            .items_center()
                            .justify_center()
                            .on_click(cx.listener(|this, _, _, cx| {
                                cx.stop_propagation();
                                if this.preview_origin == RightDockMode::Artifacts {
                                    this.open_artifacts_dock(cx);
                                } else {
                                    this.open_files_dock(cx);
                                }
                            }))
                            .child(icons::render_glyph(
                                icons::UiGlyph::Close,
                                9.5,
                                palette.muted,
                            )),
                    ),
            );
        }

        let spacer_id = match slot {
            DockSlot::Below => "below-tab-end",
            DockSlot::Top => "right-dock-tab-bar-empty",
            DockSlot::Bottom => "right-bottom-dock-tab-bar-empty",
        };
        let drop_spacer = div()
            .id(spacer_id)
            .h_full()
            .w(px(8.0))
            .flex_shrink_0()
            .drag_over::<DraggedDockTab>(move |style, _, _, _| style.bg(accent.opacity(0.10)))
            .on_drop(cx.listener(move |this, drag: &DraggedDockTab, _, cx| {
                this.drop_dock_tab(*drag, slot, None, cx);
            }));

        let mut right_actions = div()
            .flex_shrink_0()
            .max_w(gpui_kit::relative(0.66))
            .flex()
            .items_center()
            .justify_end()
            .gap(px(2.0));

        let move_button = dock_icon_button(&palette)
            .id(match slot {
                DockSlot::Top => "dock-below",
                DockSlot::Bottom => "dock-lower-below",
                DockSlot::Below => "dock-right",
            })
            .on_click(cx.listener(move |this, _, _, cx| this.move_dock(slot, cx)))
            .child(if slot == DockSlot::Below {
                icons::render_glyph(icons::UiGlyph::SidebarToggle, 14., palette.muted)
                    .into_any_element()
            } else {
                render_split_pane_glyph(palette.muted)
            });
        let primary = slot == DockSlot::Top
            || (slot == DockSlot::Below
                && self.top_dock_tabs.is_empty()
                && self.below_mode.is_some());
        if primary && let Some(branch) = branch_label {
            let menu_open = self.worktree_menu_open;
            let chip_fg = if menu_open { palette.fg } else { palette.muted };
            let mut chip = div()
                .id("right-dock-branch-chip")
                .min_w_0()
                .max_w(px(78.0))
                .bg(palette.dark_tint(0.035, palette.elevated))
                .h(px(24.0))
                .px(px(5.0))
                .rounded(px(RADIUS_SM))
                .cursor_pointer()
                .hover(move |s| {
                    s.bg(palette.dark_tint(0.05, palette.hover))
                        .text_color(palette.fg)
                })
                .flex()
                .items_center()
                .gap(px(4.0))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.worktree_menu_open = !this.worktree_menu_open;
                    if this.worktree_menu_open
                        && this
                            .controller
                            .open_session_arc()
                            .is_none_or(|d| d.worktrees.is_empty())
                    {
                        this.refresh_active_diff(cx);
                    } else {
                        cx.notify();
                    }
                }))
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .font_family(chrome_font())
                        .text_size(px(10.5))
                        .text_color(chip_fg)
                        .child(SharedString::from(branch.to_owned())),
                )
                .child(icons::chevron_down(chip_fg));
            if menu_open {
                chip = chip.bg(palette.active_pill);
            }
            right_actions = right_actions.child(chip);
        }
        if slot != DockSlot::Below || self.below_mode.is_some() {
            let term_btn =
                div()
                    .id(match slot {
                        DockSlot::Top => "right-dock-terminal-btn",
                        DockSlot::Bottom => "lower-new-terminal",
                        DockSlot::Below => "below-new-terminal",
                    })
                    .h(px(24.0))
                    .px(px(5.0))
                    .flex_shrink_0()
                    .whitespace_nowrap()
                    .rounded(px(RADIUS_SM))
                    .cursor_pointer()
                    .hover(move |s| {
                        s.bg(palette.dark_tint(0.05, palette.hover))
                            .text_color(palette.fg)
                    })
                    .flex()
                    .items_center()
                    .gap(px(3.5))
                    .font_family(chrome_font())
                    .text_size(px(10.5))
                    .text_color(palette.muted)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.new_dock_terminal(slot, window, cx)
                    }))
                    .child(icons::render_glyph(
                        icons::UiGlyph::Plus,
                        11.0,
                        palette.muted,
                    ))
                    .child("Terminal");
            right_actions = right_actions.child(term_btn);
        }
        if primary && !self.has_dock_tab(DockTabKind::Devices) {
            let devices_active = self.is_dock_mode_open(RightDockMode::Devices);
            let mut devices_btn = dock_icon_button(&palette)
                .id("right-dock-devices-btn")
                .on_click(cx.listener(|this, _, _, cx| this.toggle_devices(cx)))
                .child(render_device_phone_glyph(if devices_active {
                    palette.accent
                } else {
                    palette.muted
                }));
            if devices_active {
                devices_btn = devices_btn.bg(palette.active_pill);
            }
            right_actions = right_actions.child(devices_btn);
        }
        match slot {
            DockSlot::Top => {
                if self.top_dock_tabs.len() > 1 && self.bottom_dock_tabs.is_empty() {
                    let split_btn = dock_icon_button(&palette)
                        .id("right-dock-split-btn")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.split_active_top_tab_down(cx);
                        }))
                        .child(icons::render_glyph(
                            icons::UiGlyph::SplitDown,
                            14.,
                            palette.muted,
                        ));
                    right_actions = right_actions.child(split_btn);
                }

                let close_btn = dock_icon_button(&palette)
                    .id("right-dock-close-btn")
                    .on_click(cx.listener(|this, _, _, cx| this.close_right_dock(cx)))
                    .child(icons::render_glyph(
                        icons::UiGlyph::ChevronRight,
                        14.,
                        palette.muted,
                    ));
                right_actions = right_actions.child(move_button).child(close_btn);
            }
            DockSlot::Below if self.below_mode.is_none() => {}
            DockSlot::Below => {
                right_actions = right_actions.child(move_button).child(
                    dock_icon_button(&palette)
                        .id("below-fold")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.set_dock_slot_mode(DockSlot::Below, RightDockMode::Closed, cx);
                        }))
                        .child(icons::render_glyph(
                            icons::UiGlyph::ChevronDown,
                            14.,
                            palette.muted,
                        )),
                );
            }
            DockSlot::Bottom => {
                let merge_btn = dock_icon_button(&palette)
                    .id("right-bottom-dock-merge-btn")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.merge_bottom_dock_up(true, cx);
                    }))
                    .child(icons::render_glyph(
                        icons::UiGlyph::ChevronUp,
                        12.0,
                        palette.muted,
                    ));

                let close_bottom_btn = dock_icon_button(&palette)
                    .id("right-bottom-dock-close-btn")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.merge_bottom_dock_up(false, cx);
                    }))
                    .child(icons::close(palette.muted));

                right_actions = right_actions
                    .child(merge_btn)
                    .child(move_button)
                    .child(close_bottom_btn);
            }
        }

        div()
            .h(px(RIGHT_DOCK_TAB_BAR_HEIGHT_PX))
            .flex_shrink_0()
            .w_full()
            .px(px(6.0))
            .bg(bar_bg)
            .border_b_1()
            .border_color(palette.dark_tint(0.06, palette.border))
            .flex()
            .items_center()
            .gap(px(4.0))
            .child(left_tabs)
            .child(drop_spacer)
            .child(right_actions)
            .into_any_element()
    }

    fn activate_tab(&mut self, tab: DockTabKind, window: &mut Window, cx: &mut Context<Self>) {
        match tab {
            DockTabKind::Document(key) => {
                self.unfold_right_dock();
                self.switch_right_dock(RightDockMode::Document(key), cx);
                if let Some(term) = self.extra_terminals.get(&key) {
                    term.read(cx).focus_handle(cx).focus(window, cx);
                }
            }
            DockTabKind::Files => self.open_files_dock(cx),
            DockTabKind::Changes => self.open_diff_dock(cx),
            DockTabKind::Artifacts => self.open_artifacts_dock(cx),
            DockTabKind::Agents => self.open_subagents_dock(cx),
            DockTabKind::Terminal => self.open_terminal_dock(window, cx),
            DockTabKind::Devices => self.open_devices_dock(cx),
        }
        self.remember_tabs();
    }

    fn unfold_right_dock(&mut self) {
        if std::mem::take(&mut self.right_dock_dismissed) {
            self.save_dock_layout();
        }
    }

    fn tab_title(&self, tab: DockTabKind) -> SharedString {
        let DockTabKind::Document(key) = tab else {
            return label(tab.label());
        };
        let file = |file: &FileTab| match &file.file_preview {
            Some(LocalFilePreview::Code { title, .. } | LocalFilePreview::Image { title, .. }) => {
                Some(title.clone())
            }
            None => None,
        };

        self.conversations
            .get(&key)
            .map(|chat| chat.row.title.clone())
            .or_else(|| {
                self.extra_terminals
                    .contains_key(&key)
                    .then(|| label(DockTabKind::Terminal.label()).to_string())
            })
            .or_else(|| self.viewers.get(&key).map(|viewer| viewer.title.clone()))
            .or_else(|| self.files.get(&key).and_then(file))
            .map_or_else(|| label(tab.label()), SharedString::from)
    }

    fn tab_count(&self, tab: DockTabKind) -> Option<usize> {
        let count = match tab {
            DockTabKind::Changes => self
                .controller
                .open_diff_arc()
                .map_or(0, |diff| diff.file_count()),
            DockTabKind::Artifacts => self.cached_artifacts.len(),
            DockTabKind::Agents => self.cached_subagents_count,
            DockTabKind::Document(_)
            | DockTabKind::Files
            | DockTabKind::Terminal
            | DockTabKind::Devices => 0,
        };
        (count > 0).then_some(count)
    }

    /// The folded right pane: its tabs down the window's edge. Picking one opens the pane on it.
    fn render_dock_strip(&self, palette: &BeepPalette, cx: &mut Context<Self>) -> AnyElement {
        let palette = *palette;
        let tabs = self.top_dock_tabs.iter().chain(&self.bottom_dock_tabs);

        let mut strip = div()
            .id("right-dock-strip")
            .ml(px(SHEET_INSET_PX))
            .w(px(32.))
            .flex_none()
            .h_full()
            .py(px(6.))
            .flex()
            .flex_col()
            .items_center()
            .gap(px(2.))
            .overflow_y_scroll();
        for (at, &tab) in tabs.enumerate() {
            let title = self.tab_title(tab);
            strip = strip.child(
                div()
                    .id(("right-dock-strip-tab", at))
                    .w(px(26.))
                    .py(px(6.))
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(2.))
                    .rounded(px(RADIUS_SM))
                    .cursor_pointer()
                    .hover(move |s| s.bg(palette.hover))
                    .tooltip(move |window, cx| {
                        gpui_kit::component::tooltip::Tooltip::new(title.clone()).build(window, cx)
                    })
                    .on_click(
                        cx.listener(move |this, _, window, cx| this.activate_tab(tab, window, cx)),
                    )
                    .child(render_dock_tab_icon(self.tab_icon(tab), palette.muted))
                    .children(self.tab_count(tab).map(|count| {
                        div()
                            .font_family(chrome_font())
                            .text_size(px(10.))
                            .text_color(palette.dim)
                            .child(if count > 99 {
                                "99+".to_owned()
                            } else {
                                count.to_string()
                            })
                    })),
            );
        }
        strip.into_any_element()
    }

    fn tab_icon(&self, tab: DockTabKind) -> DockTabKind {
        match tab {
            DockTabKind::Document(key) if self.extra_terminals.contains_key(&key) => {
                DockTabKind::Terminal
            }
            _ => tab,
        }
    }

    /// At the start of a conversation's header: the button that shows the left column while it
    /// is hidden, and the one that leaves the conversation.
    fn render_chat_lead(&self, palette: &BeepPalette, cx: &mut Context<Self>) -> AnyElement {
        let palette = *palette;
        let hidden = self.sidebar_hidden();

        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(4.))
            .children(hidden.then(|| render_sidebar_reopen_button(&palette, cx)))
            .children(self.project_scope.is_none().then(|| {
                dock_icon_button(&palette)
                    .id("chat-back")
                    .size(px(26.))
                    .tooltip(|window, cx| {
                        gpui_kit::component::tooltip::Tooltip::new(if cfg!(target_os = "macos") {
                            "Back (⌘[)"
                        } else {
                            "Back (Ctrl+[)"
                        })
                        .build(window, cx)
                    })
                    .child(icons::render_glyph(
                        icons::UiGlyph::ChevronLeft,
                        16.,
                        palette.muted,
                    ))
                    .on_click(cx.listener(|this, _, window, cx| {
                        cx.stop_propagation();
                        this.leave_chat(window, cx);
                    }))
            }))
            .into_any_element()
    }

    /// The project a new conversation starts in, which opens the list of the others.
    fn render_start_project(
        &self,
        projects: &[ProjectSummary],
        palette: &BeepPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let palette = *palette;
        let chosen = self.project_id.clone();
        let name = projects
            .iter()
            .find(|project| Some(&project.id) == chosen.as_ref())
            .map_or("Pick a project", |project| project.label())
            .to_owned();
        let all: Vec<(String, String)> = projects
            .iter()
            .map(|project| (project.id.clone(), project.label().to_owned()))
            .collect();
        let workspace = cx.weak_entity();

        Button::new("start-project")
            .ghost()
            .h(px(28.))
            .px(px(8.))
            .rounded(px(RADIUS_SM))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .font_family(sans_font())
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_size(px(15.))
                    .text_color(palette.fg)
                    .child(name)
                    .child(icons::render_glyph(
                        icons::UiGlyph::ChevronDown,
                        12.,
                        palette.muted,
                    )),
            )
            .dropdown_menu_with_anchor(gpui_kit::Anchor::TopCenter, move |menu, _, _| {
                let mut menu = menu.max_h(px(320.)).scrollable(true);
                for (id, name) in all.clone() {
                    let workspace = workspace.clone();
                    let on = Some(&id) == chosen.as_ref();
                    menu = menu.item(PopupMenuItem::new(name).checked(on).on_click(
                        move |_, window, cx| {
                            let _ = workspace.update(cx, |this, cx| {
                                this.enter_new_session_mode(Some(id.clone()), cx);
                                this.focus_chat_composer(window, cx);
                            });
                        },
                    ));
                }
                menu
            })
            .into_any_element()
    }

    /// The machine a new conversation starts on, which opens the list of the others.
    fn render_start_machine(
        &self,
        machines: &[beep_controller::MachineSummary],
        palette: &BeepPalette,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if machines.is_empty() {
            return None;
        }
        let palette = *palette;
        let (chosen_id, _, _) = self.composer.read(cx).new_session_defaults();
        let name = machines
            .iter()
            .find(|m| m.id == chosen_id)
            .or_else(|| machines.first())
            .map_or("Pick a machine", |m| m.name.as_str())
            .to_owned();
        let all: Vec<(String, String, bool)> = machines
            .iter()
            .map(|m| (m.id.clone(), m.name.clone(), m.online))
            .collect();
        let workspace = cx.weak_entity();

        Some(
            Button::new("start-machine")
                .ghost()
                .h(px(28.))
                .px(px(8.))
                .rounded(px(RADIUS_SM))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .font_family(sans_font())
                        .font_weight(FontWeight::MEDIUM)
                        .text_size(px(14.))
                        .text_color(palette.muted)
                        .child(name)
                        .child(icons::render_glyph(
                            icons::UiGlyph::ChevronDown,
                            12.,
                            palette.dim,
                        )),
                )
                .dropdown_menu_with_anchor(gpui_kit::Anchor::TopCenter, move |menu, _, _| {
                    let mut menu = menu.max_h(px(320.)).scrollable(true);
                    for (id, label, online) in all.clone() {
                        let workspace = workspace.clone();
                        let on = id == chosen_id;
                        let display = if online {
                            label
                        } else {
                            format!("{label} (offline)")
                        };
                        menu = menu.item(PopupMenuItem::new(display).checked(on).on_click(
                            move |_, window, cx| {
                                let _ = workspace.update(cx, |this, cx| {
                                    this.composer.update(cx, |composer, cx| {
                                        composer.select_machine(id.clone(), cx)
                                    });
                                    this.focus_chat_composer(window, cx);
                                });
                            },
                        ));
                    }
                    menu
                })
                .into_any_element(),
        )
    }

    /// The menu at the end of a conversation's header: its tabs, what it has used and its other
    /// actions.
    fn render_chat_menu(
        &self,
        detail: &SessionDetail,
        palette: &BeepPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mac = cfg!(target_os = "macos");
        let keyed = move |name: &str, on_mac: &str, elsewhere: &str| {
            format!("{name}   {}", if mac { on_mac } else { elsewhere })
        };
        let tabs: Vec<(DockTabKind, String)> = self
            .top_dock_tabs
            .iter()
            .chain(&self.bottom_dock_tabs)
            .chain(&self.below_tabs)
            .map(|&tab| {
                let title = self.tab_title(tab);
                let name = match self.tab_count(tab) {
                    Some(count) => format!("{title}   {count}"),
                    None => title.to_string(),
                };
                (tab, name)
            })
            .collect();
        let mut used = Vec::new();
        if let Some(usage) = detail.context_usage.filter(|usage| usage.1 > 0) {
            used.push(format!(
                "Context   {:.0}% of {}",
                context_percent(usage),
                context_size_label(usage.1)
            ));
        }
        if detail.tokens > 0 {
            used.push(format!("Tokens   {}", context_size_label(detail.tokens)));
        }
        if let Some(spent) = detail.spent_micros {
            used.push(format!("Spend   ${:.2}", spent as f64 / 1e6));
        }
        let workspace = cx.weak_entity();
        let row = detail.row.clone();
        let act = move |name: String, run: MenuAction| {
            let workspace = workspace.clone();
            PopupMenuItem::new(name).on_click(move |_, window, cx| {
                let run = Rc::clone(&run);
                let _ = workspace.update(cx, |this, cx| run(this, window, cx));
            })
        };

        Button::new("session-menu")
            .ghost()
            .xsmall()
            .size(px(26.))
            .rounded(px(RADIUS_SM))
            .child(icons::render_glyph(
                icons::UiGlyph::More,
                14.,
                palette.muted,
            ))
            .dropdown_menu_with_anchor(gpui_kit::Anchor::TopRight, move |mut menu, _, _| {
                for (tab, name) in tabs.clone() {
                    menu = menu.item(act(
                        name,
                        Rc::new(move |this, window, cx| this.activate_tab(tab, window, cx)),
                    ));
                }
                menu = menu.item(act(
                    keyed("New terminal", "⌘T", "Ctrl+T"),
                    Rc::new(|this, window, cx| {
                        this.unfold_right_dock();
                        this.open_terminal_dock(window, cx);
                    }),
                ));
                if !used.is_empty() {
                    menu = menu.separator().label("Used");
                    for fact in used.clone() {
                        menu = menu.item(PopupMenuItem::new(fact).disabled(true));
                    }
                }
                let (continued, moved) = (row.clone(), row.clone());
                let link = format!("beep://session/{}@{}", row.id, row.machine_id);
                menu.separator()
                    .item(act(
                        keyed("Stash message", "⌃S", "Ctrl+S"),
                        Rc::new(|this, window, cx| {
                            this.composer
                                .update(cx, |composer, cx| composer.stash_message(window, cx));
                        }),
                    ))
                    .item(act(
                        "Stashed messages".to_owned(),
                        Rc::new(|this, _, cx| {
                            this.composer
                                .update(cx, |composer, cx| composer.toggle_stash(cx));
                        }),
                    ))
                    .item(act(
                        "Open in window".to_owned(),
                        Rc::new(|this, _, cx| {
                            cx.emit(WorkspaceWindowEvent::Open(this.window_target()));
                        }),
                    ))
                    .item(act(
                        keyed("Keyboard shortcuts", "⌘/", "Ctrl+/"),
                        Rc::new(|this, window, cx| this.toggle_shortcuts_sheet(window, cx)),
                    ))
                    .separator()
                    .item(act(
                        "Continue with".to_owned(),
                        Rc::new(move |this, window, cx| {
                            this.project_session_action(
                                continued.machine_id.clone(),
                                continued.id.clone(),
                                crate::projects_view::ProjectSessionAction::Continue,
                                window,
                                cx,
                            );
                        }),
                    ))
                    .item(act(
                        "Move session".to_owned(),
                        Rc::new(move |this, _, cx| this.open_move_dialog(&moved, cx)),
                    ))
                    .item(
                        PopupMenuItem::new("Copy session link").on_click(move |_, _, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(link.clone()));
                        }),
                    )
            })
            .into_any_element()
    }

    #[allow(clippy::too_many_arguments)]
    fn render_draggable_dock_tab(
        &self,
        tab: DockTabKind,
        slot: DockSlot,
        count: Option<usize>,
        shortcut_hint: Option<&'static str>,
        active: bool,
        palette: &BeepPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let palette = *palette;
        let accent = palette.accent;
        let id = if let DockTabKind::Document(key) = tab {
            format!("document-{key}")
        } else {
            tab.element_id(slot).to_owned()
        };
        let title = self.tab_title(tab);
        let ghost = title.clone();
        let source = self.drag_source.clone();
        let fg = dock_tab_color(active, &palette);
        let hint_color = match (palette.dark, active) {
            (true, true) => palette.muted,
            (true, false) => palette.dim,
            (false, true) => palette.muted,
            (false, false) => palette.dim,
        };

        let mut item = dock_tab_pill(active, &palette)
            .id(SharedString::from(id))
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, window, cx| this.activate_tab(tab, window, cx)))
            .on_drag(
                DraggedDockTab { tab, from: slot },
                move |_drag, _offset, _window, cx| {
                    source.set(Some(slot));
                    cx.new(|_| DragDockTabGhost {
                        label: ghost.clone(),
                        source: source.clone(),
                    })
                },
            )
            .drag_over::<DraggedDockTab>(move |style, _, _, _| {
                style
                    .border_l_2()
                    .border_color(accent)
                    .bg(accent.opacity(0.08))
            })
            .on_drop(cx.listener(move |this, drag: &DraggedDockTab, _, cx| {
                this.drop_dock_tab(*drag, slot, Some(tab), cx);
            }))
            .child(render_dock_tab_icon(self.tab_icon(tab), fg))
            .child(
                div()
                    .whitespace_nowrap()
                    .font_family(chrome_font())
                    .font_weight(if active {
                        FontWeight::MEDIUM
                    } else {
                        FontWeight::NORMAL
                    })
                    .text_size(px(10.0))
                    .text_color(fg)
                    .max_w(px(140.))
                    .truncate()
                    .child(title),
            );

        if let Some(n) = count {
            item = item.child(
                div()
                    .whitespace_nowrap()
                    .font_family(chrome_font())
                    .text_size(px(10.0))
                    .text_color(hint_color)
                    .child(SharedString::from(n.to_string())),
            );
        }

        if let Some(hint) = shortcut_hint {
            item = item.child(
                div()
                    .whitespace_nowrap()
                    .font_family(chrome_font())
                    .text_size(px(9.5))
                    .text_color(hint_color)
                    .child(hint),
            );
        }

        let workspace = cx.weak_entity();
        let self_top_empty = self.top_dock_tabs.is_empty();
        let movable = slot != DockSlot::Top || self.top_dock_tabs.len() > 1;
        let split = !self.bottom_dock_tabs.is_empty();
        let closable = matches!(
            tab,
            DockTabKind::Document(_) | DockTabKind::Terminal | DockTabKind::Devices
        );
        if let DockTabKind::Document(key) = tab {
            item = item.child(
                div()
                    .id(("close-document", key))
                    .text_color(fg)
                    .child("×")
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.close_tab(tab, cx);
                    })),
            );
        }
        if closable {
            item = item.on_mouse_down(
                MouseButton::Middle,
                cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.close_tab(tab, cx);
                }),
            );
        }
        let mut main = None;
        let mut copy_path = None;
        let mut save = None;
        if let DockTabKind::Document(key) = tab {
            if let Some(chat) = self.conversations.get(&key) {
                main = Some((chat.row.machine_id.clone(), chat.row.id.clone()));
            }
            if let Some(file) = self.files.get(&key)
                && let Some(LocalFilePreview::Code { root, rel_path, .. }) = &file.file_preview
            {
                copy_path = Some(
                    Path::new(root)
                        .join(rel_path)
                        .to_string_lossy()
                        .into_owned(),
                );
                if file.file_edit_dirty {
                    save = Some(key);
                }
            }
        }
        item.context_menu(move |mut menu, _, _| {
            for (dest, label) in [
                (DockSlot::Top, "Dock on the right"),
                (
                    DockSlot::Bottom,
                    if split {
                        "Dock at bottom right"
                    } else {
                        "Split down"
                    },
                ),
                (DockSlot::Below, "Dock below conversation"),
            ] {
                if dest == slot || (dest == DockSlot::Bottom && (!movable || self_top_empty)) {
                    continue;
                }
                let ws = workspace.clone();
                menu = menu.item(PopupMenuItem::new(label).on_click(move |_, _, cx| {
                    let _ = ws.update(cx, |this, cx| {
                        this.drop_dock_tab(DraggedDockTab { tab, from: slot }, dest, None, cx)
                    });
                }));
            }
            if split && slot != DockSlot::Below {
                let ws = workspace.clone();
                menu = menu.item(PopupMenuItem::new("Merge right panes").on_click(
                    move |_, _, cx| {
                        let _ = ws.update(cx, |this, cx| this.merge_bottom_dock_up(true, cx));
                    },
                ));
            }
            if let Some((machine, session)) = main.clone() {
                let ws = workspace.clone();
                menu = menu.item(PopupMenuItem::new("Open in main pane").on_click(
                    move |_, _, cx| {
                        let _ = ws.update(cx, |this, cx| {
                            this.close_tab(tab, cx);
                            this.select_session(machine.clone(), session.clone(), cx);
                        });
                    },
                ));
            }
            if let Some(path) = copy_path.clone() {
                menu = menu.item(PopupMenuItem::new("Copy path").on_click(move |_, _, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(path.clone()));
                }));
            }
            if let Some(key) = save {
                let ws = workspace.clone();
                menu = menu.item(PopupMenuItem::new("Save").on_click(move |_, _, cx| {
                    let _ = ws.update(cx, |this, cx| this.save_file_edit(key, cx));
                }));
            }
            if closable {
                let ws = workspace.clone();
                menu = menu.item(PopupMenuItem::new("Close").on_click(move |_, _, cx| {
                    let _ = ws.update(cx, |this, cx| this.close_tab(tab, cx));
                }));
            }
            menu
        })
        .into_any_element()
    }

    fn close_tab(&mut self, tab: DockTabKind, cx: &mut Context<Self>) {
        if let DockTabKind::Document(key) = tab {
            if self
                .files
                .get(&key)
                .is_some_and(|f| f.file_edit_dirty || f.file_edit_saving)
            {
                self.last_error =
                    Some("Save or discard your edits before closing the file.".into());
                cx.notify();
                return;
            }
            if self
                .viewers
                .get(&key)
                .and_then(|viewer| viewer.sheet.as_ref())
                .is_some_and(|sheet| sheet.read(cx).unsaved(cx))
            {
                self.last_error =
                    Some("Save or discard your edits before closing the file.".into());
                cx.notify();
                return;
            }
            if let Some(viewer) = self.viewers.remove(&key)
                && let Some(html) = viewer.html
            {
                html.update(cx, |v, cx| v.close(cx));
            }
            self.extra_terminals.remove(&key);
            self.files.remove(&key);
            self.conversations.remove(&key);
        }
        let mode = tab.to_dock_mode();
        self.top_dock_tabs.retain(|t| *t != tab);
        self.bottom_dock_tabs.retain(|t| *t != tab);
        self.below_tabs.retain(|t| *t != tab);
        if self.top_dock_tabs.is_empty() {
            self.promote_lower_dock();
        }
        if self.right_dock == mode {
            self.right_dock = self
                .top_dock_tabs
                .first()
                .map_or(RightDockMode::Closed, |t| t.to_dock_mode());
        }
        if self.right_bottom_dock == Some(mode) {
            self.right_bottom_dock = self.bottom_dock_tabs.first().map(|t| t.to_dock_mode());
        }
        if self.below_mode == Some(mode) {
            self.below_mode = self.below_tabs.first().map(|t| t.to_dock_mode());
        }
        if let DockTabKind::Document(id) = tab {
            self.document_paths.remove(&id);
        }
        self.remember_tabs();
        self.close_unmounted_dock_mode(mode, cx);
        for active in [
            Some(self.right_dock),
            self.right_bottom_dock,
            self.below_mode,
        ]
        .into_iter()
        .flatten()
        {
            self.hydrate_dock_mode(active, cx);
        }
        self.save_dock_layout();
        cx.notify();
    }

    fn render_worktree_popover(
        &self,
        detail: &SessionDetail,
        split_bottom: bool,
        palette: &BeepPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let palette = *palette;
        let menu_bg = if palette.dark {
            palette.bg_surface
        } else {
            palette.elevated
        };
        let menu_border = if palette.dark {
            Hsla::from(rgb(0x2D2F36))
        } else {
            palette.border_strong
        };

        let render_check_slot = |checked: bool| {
            let mut slot = div()
                .w(px(14.0))
                .h(px(14.0))
                .flex_shrink_0()
                .flex()
                .items_center()
                .justify_center();
            if checked {
                slot = slot.child(icons::check(palette.accent));
            }
            slot
        };

        let follow_active = !detail.manual_worktree;
        let mut follow_row = div()
            .id("worktree-menu-follow-agent")
            .mx(px(4.0))
            .px(px(8.0))
            .py(px(6.0))
            .rounded(px(RADIUS_XS))
            .cursor_pointer()
            .hover(move |s| s.bg(palette.hover))
            .flex()
            .items_center()
            .gap(px(8.0))
            .on_click(cx.listener(|this, _, _, cx| {
                this.worktree_menu_open = false;
                this.controller.select_worktree(None);
                this.sync_diff_pane(cx);
                cx.notify();
            }))
            .child(render_check_slot(follow_active))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .font_family(sans_font())
                    .font_weight(if follow_active {
                        FontWeight::MEDIUM
                    } else {
                        FontWeight::NORMAL
                    })
                    .text_size(px(12.0))
                    .text_color(palette.fg)
                    .child("Follow agent"),
            );
        if follow_active {
            follow_row = follow_row.bg(palette.active_pill);
        }

        let mut list = div().w_full().flex().flex_col().gap(px(1.0));

        for (idx, wt) in detail.worktrees.iter().enumerate() {
            let row_id = ElementId::Name(SharedString::from(format!("worktree-menu-item-{idx}")));
            let is_active = detail.active_worktree.as_deref().is_some_and(|active| {
                active == wt.path.as_path() || paths_match_ui(active, &wt.path)
            });
            let display = wt.display_name();
            let primary_label = if display.is_empty() { "HEAD" } else { display };
            let basename = wt
                .path
                .file_name()
                .and_then(|n| n.to_str())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| wt.path.to_str().unwrap_or(""));

            let mut label_row = div()
                .flex_1()
                .min_w_0()
                .flex()
                .items_center()
                .gap(px(6.0))
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .font_family(mono_font())
                        .font_weight(if is_active {
                            FontWeight::MEDIUM
                        } else {
                            FontWeight::NORMAL
                        })
                        .text_size(px(11.5))
                        .text_color(palette.fg)
                        .child(SharedString::from(primary_label.to_owned())),
                );

            if wt.created {
                label_row = label_row.child(
                    div()
                        .flex_shrink_0()
                        .px(px(4.0))
                        .py(px(1.0))
                        .rounded(px(RADIUS_SM))
                        .bg(palette.active_pill)
                        .border_1()
                        .border_color(palette.border)
                        .font_family(chrome_font())
                        .text_size(px(9.5))
                        .text_color(palette.accent)
                        .child("created"),
                );
            }

            let target_path = wt.path.clone();
            let mut wt_row = div()
                .id(row_id)
                .mx(px(4.0))
                .px(px(8.0))
                .py(px(5.5))
                .rounded(px(RADIUS_XS))
                .cursor_pointer()
                .hover(move |s| s.bg(palette.hover))
                .flex()
                .items_center()
                .gap(px(8.0))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.worktree_menu_open = false;
                    this.controller.select_worktree(Some(target_path.clone()));
                    this.sync_diff_pane(cx);
                    cx.notify();
                }))
                .child(render_check_slot(is_active))
                .child(label_row)
                .child(
                    div()
                        .max_w(px(96.0))
                        .flex_shrink_0()
                        .truncate()
                        .font_family(mono_font())
                        .text_size(px(10.5))
                        .text_color(palette.dim)
                        .child(SharedString::from(basename.to_owned())),
                );

            if is_active {
                wt_row = wt_row.bg(palette.active_pill);
            }
            list = list.child(wt_row);
        }

        let macos_collapsed_offset = if cfg!(target_os = "macos") && self.sidebar_hidden() {
            MACOS_TITLEBAR_SPACER_PX
        } else {
            0.0
        };
        let top_offset_px = if split_bottom {
            RIGHT_DOCK_TAB_BAR_HEIGHT_PX + 5.0
        } else if self.screen == MainScreen::Session {
            SESSION_TOP_BAR_HEIGHT_PX + RIGHT_DOCK_TAB_BAR_HEIGHT_PX + 4.0
        } else {
            macos_collapsed_offset + RIGHT_DOCK_TAB_BAR_HEIGHT_PX + 4.0
        };

        let mut card = div()
            .id("right-dock-worktree-menu")
            .absolute()
            .top(px(top_offset_px))
            .right(px(12.0))
            .w(px(288.0))
            .max_h(px(320.0))
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                cx.stop_propagation();
            })
            .on_click(|_, _, cx| {
                cx.stop_propagation();
            })
            .py(px(4.0))
            .rounded(px(6.0))
            .bg(menu_bg)
            .border_1()
            .border_color(menu_border)
            .shadow_lg()
            .flex()
            .flex_col()
            .overflow_hidden()
            .child(follow_row);

        if !detail.worktrees.is_empty() {
            card = card
                .child(div().w_full().h(px(1.0)).my(px(4.0)).bg(menu_border))
                .child(
                    div()
                        .id("right-dock-worktree-menu-scroll")
                        .flex_1()
                        .min_h_0()
                        .w_full()
                        .overflow_y_scrollbar()
                        .child(list),
                );
        }

        let anchored_card = if split_bottom {
            div()
                .absolute()
                .top(gpui_kit::relative(0.48))
                .left_0()
                .right_0()
                .bottom_0()
                .child(card)
                .into_any_element()
        } else {
            card.into_any_element()
        };

        div()
            .id("worktree-menu-backdrop")
            .absolute()
            .inset_0()
            .on_click(cx.listener(|this, _, _, cx| {
                this.worktree_menu_open = false;
                cx.notify();
            }))
            .child(anchored_card)
            .into_any_element()
    }

    fn render_artifacts_dock_body(
        &self,
        artifacts: &[SessionArtifactItem],
        palette: &BeepPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let palette = *palette;

        if artifacts.is_empty() {
            return div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .p(px(20.0))
                .child(
                    div()
                        .max_w(px(320.0))
                        .font_family(sans_font())
                        .text_size(px(12.5))
                        .line_height(px(18.5))
                        .text_color(palette.muted)
                        .child(
                            "Pages the agent publishes, writes outside its folder or makes with a command show here. Repo files it edits are in Files.",
                        ),
                )
                .into_any_element();
        }

        let row_hover = palette.dark_tint(0.05, palette.hover);
        let badge_border = palette.dark_tint(0.065, palette.border);
        let mut list = div().w_full().p(px(4.0)).flex().flex_col().gap(px(1.0));

        for (idx, item) in artifacts.iter().enumerate() {
            let row_id = ElementId::Name(SharedString::from(format!("dock-artifact-row-{idx}")));
            let is_md = item
                .raw_path
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("md") || e.eq_ignore_ascii_case("mdx"));
            let (badge_text, badge_fg) = match item.kind {
                ArtifactKind::Pdf => ("PDF", palette.err),
                ArtifactKind::Model3d => ("3D", palette.muted),
                ArtifactKind::Svg => ("SVG", palette.accent),
                ArtifactKind::Html => ("HTML", palette.warn),
                ArtifactKind::Media(mime) => (
                    if mime.starts_with("image/") {
                        "IMG"
                    } else {
                        "MEDIA"
                    },
                    palette.muted,
                ),
                ArtifactKind::Image => ("IMG", palette.muted),
                ArtifactKind::Sheet => ("SHEET", palette.ok),
                ArtifactKind::Diff => ("DIFF", palette.muted),
                ArtifactKind::CodeText if is_md => ("MD", Hsla::from(rgb(0x6FA8DC))),
                ArtifactKind::CodeText => ("FILE", palette.muted),
            };

            let meta_text = match item.timestamp_label.as_deref() {
                Some(ts) if !ts.is_empty() => format!("Turn {} · {ts}", item.turn_number),
                _ => format!("Turn {}", item.turn_number),
            };

            let resolved = item.resolved_path.clone();
            list = list.child(
                div()
                    .id(row_id)
                    .bg(if self.selected_artifact.as_ref() == Some(&resolved) {
                        palette.accent.opacity(0.10)
                    } else {
                        palette.bg_surface.opacity(0.)
                    })
                    .w_full()
                    .px(px(8.0))
                    .py(px(5.0))
                    .rounded(px(RADIUS_SM))
                    .cursor_pointer()
                    .hover(move |s| s.bg(row_hover))
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.preview_origin = RightDockMode::Artifacts;
                        this.open_artifact_path(&resolved, true, window, cx);
                    }))
                    .child(
                        div()
                            .w(px(52.0))
                            .flex_shrink_0()
                            .py(px(1.0))
                            .rounded(px(RADIUS_SM))
                            .border_1()
                            .border_color(badge_border)
                            .flex()
                            .items_center()
                            .justify_center()
                            .font_family(chrome_font())
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_size(px(10.0))
                            .text_color(badge_fg)
                            .child(badge_text),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .font_family(chrome_font())
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_size(px(12.0))
                                    .line_height(px(16.0))
                                    .text_color(palette.fg)
                                    .child(SharedString::from(item.display_name.clone())),
                            )
                            .child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .font_family(mono_font())
                                    .text_size(px(11.0))
                                    .line_height(px(15.0))
                                    .text_color(palette.dim)
                                    .child(SharedString::from(item.display_rel.clone())),
                            ),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .font_family(chrome_font())
                            .text_size(px(11.0))
                            .text_color(palette.muted)
                            .child(SharedString::from(meta_text)),
                    ),
            );
        }

        div()
            .id("right-dock-artifacts-scroll")
            .size_full()
            .overflow_y_scrollbar()
            .child(list)
            .into_any_element()
    }

    fn project_session_callback(
        &self,
        cx: &Context<Self>,
    ) -> crate::projects_view::ProjectSessionCallback {
        let workspace = cx.weak_entity();
        Rc::new(move |machine, session, action, window, cx| {
            let _ = workspace.update(cx, |this, cx| {
                this.project_session_action(machine, session, action, window, cx)
            });
        })
    }

    fn project_session_action(
        &mut self,
        machine: String,
        session: String,
        action: crate::projects_view::ProjectSessionAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use crate::projects_view::ProjectSessionAction;
        let sessions = self.controller.sessions_arc();
        let row = sessions
            .iter()
            .find(|r| r.id == session && r.machine_id == machine);
        match action {
            ProjectSessionAction::Open => {
                self.select_session(machine, session, cx);
                self.focus_chat_composer(window, cx);
            }
            ProjectSessionAction::Beside => {
                if let Some(row) = row
                    && self.controller.open_session_arc().is_some_and(|open| {
                        open.row.machine_id != machine || open.row.id != session
                    })
                {
                    self.navigate(MainScreen::Session, cx);
                    self.show_conversation(row.clone(), window, cx);
                } else {
                    self.select_session(machine, session, cx);
                }
            }
            ProjectSessionAction::Continue => {
                if let Some(row) = row {
                    self.workspace_dialog = Some(WorkspaceDialog::Continue {
                        row: Box::new(row.clone()),
                        agent: None,
                        model: None,
                    });
                    cx.notify();
                }
            }
            ProjectSessionAction::Move => {
                if let Some(row) = row {
                    self.open_move_dialog(row, cx);
                }
            }
            ProjectSessionAction::Close => {
                // As in Home, but only agents it started that still run are worth a question.
                let started = sessions.iter().any(|r| {
                    r.machine_id == machine
                        && r.parent_id.as_deref() == Some(session.as_str())
                        && (r.is_running
                            || matches!(r.status, RowStatus::Working | RowStatus::NeedsYou))
                });
                if started {
                    self.handle_home_view_event(
                        &HomeViewEvent::CloseSession {
                            machine_id: machine,
                            session_id: session,
                        },
                        window,
                        cx,
                    );
                } else {
                    self.close_conversation(machine, session, cx);
                }
            }
        }
    }

    fn show_conversation(&mut self, row: SessionRow, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((&id, _)) = self.conversations.iter().find(|(id, chat)| {
            self.has_dock_tab(DockTabKind::Document(**id))
                && chat.row.id == row.id
                && chat.row.machine_id == row.machine_id
        }) {
            self.switch_right_dock(RightDockMode::Document(id), cx);
            return;
        }
        self.next_document += 1;
        let id = self.next_document;
        self.new_tab_slot().insert(0, DockTabKind::Document(id));
        self.switch_right_dock(RightDockMode::Document(id), cx);
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("Message this session"));
        let subscription = cx.subscribe_in(
            &input,
            window,
            move |this, _, event: &InputEvent, window, cx| {
                if matches!(event, InputEvent::PressEnter { shift: false, .. }) {
                    this.send_conversation(id, window, cx);
                }
            },
        );
        input.update(cx, |field, cx| field.focus(window, cx));
        self.conversations.insert(
            id,
            DockConversation {
                row,
                input,
                shown: SideChat::default(),
                follow: None,
                _subscription: subscription,
            },
        );
        self.pick_conversation = false;
    }

    fn send_conversation(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(chat) = self.conversations.get(&id) else {
            return;
        };
        let text = chat.input.read(cx).value().trim().to_owned();
        if text.is_empty() {
            return;
        }
        self.controller.send_prompt(SendPromptRequest {
            machine_id: chat.row.machine_id.clone(),
            session_id: chat.row.id.clone(),
            text,
            images: Vec::new(),
        });
        chat.input.update(cx, |field, cx| field.clean(window, cx));
    }

    /// Whether `row` is the session on screen.
    fn on_screen(&self, row: &SessionRow) -> bool {
        self.controller
            .open_session_arc()
            .is_some_and(|open| open.row.machine_id == row.machine_id && open.row.id == row.id)
    }

    /// Keeps one live follow per conversation on view, as each holds a reader slot of its
    /// node. The session on screen is followed already.
    fn sync_side_follows(&mut self, cx: &mut Context<Self>) {
        if self.conversations.is_empty() {
            return;
        }
        let wanted: Vec<(u64, bool)> = self
            .conversations
            .iter()
            .map(|(&id, chat)| {
                let wanted = self.is_dock_mode_open(RightDockMode::Document(id))
                    && !self.on_screen(&chat.row);
                (id, wanted)
            })
            .collect();
        for (id, wanted) in wanted {
            let Some(chat) = self.conversations.get_mut(&id) else {
                continue;
            };
            if !wanted {
                chat.follow = None;
                continue;
            }
            if chat.follow.is_some() {
                continue;
            }

            chat.shown.over = false;
            chat.shown.loading = chat.shown.entries.is_empty();
            let mut follow = self.controller.follow_side(chat.row.clone());
            chat.follow = Some(cx.spawn(async move |weak, cx| {
                loop {
                    let shown = beep_proto::watched::read_and_update(&mut follow, SideChat::clone);
                    let updated = weak.update(cx, |this, cx| {
                        let Some(chat) = this.conversations.get_mut(&id) else {
                            return;
                        };
                        let empty = shown.entries.is_empty() && !chat.shown.entries.is_empty();
                        if empty && shown.error.is_some() {
                            // An offline machine leaves what was read on screen.
                            chat.shown.error = shown.error;
                        } else if !(empty && shown.loading) {
                            chat.shown = shown;
                        }
                        cx.notify();
                    });
                    if updated.is_err() || follow.changed().await.is_err() {
                        break;
                    }
                }
            }));
        }
    }

    fn render_conversation(
        &self,
        id: u64,
        chat: &DockConversation,
        palette: BeepPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut messages = div()
            .id("second-transcript")
            .flex_1()
            .min_h_0()
            .overflow_y_scrollbar()
            .flex()
            .flex_col()
            .gap(px(12.));
        let open = self
            .controller
            .open_session_arc()
            .filter(|_| self.on_screen(&chat.row));
        let entries = open
            .as_ref()
            .map_or(&chat.shown.entries, |open| &open.entries);
        for entry in entries {
            if entry.markdown.trim().is_empty() {
                continue;
            }
            let author = match &entry.kind {
                beep_controller::ChatEntryKind::User => "You",
                beep_controller::ChatEntryKind::Assistant { agent, .. } => agent.as_str(),
                beep_controller::ChatEntryKind::SystemNote => "System",
                beep_controller::ChatEntryKind::Error => "Error",
            };
            let markdown = crate::markdown::transcript_markdown(
                SharedString::from(format!(
                    "dock-{}-{}-{}",
                    chat.row.machine_id, chat.row.id, entry.id
                ))
                .into(),
                SharedString::from(entry.markdown.clone()),
                crate::markdown::beep_markdown_style(&palette),
                &palette,
            );
            messages = messages.child(
                div()
                    .flex_shrink_0()
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(palette.muted)
                            .child(author.to_owned()),
                    )
                    .child(markdown),
            );
        }
        let mut root = div()
            .size_full()
            .flex()
            .flex_col()
            .p(px(10.))
            .gap(px(10.))
            .text_color(palette.fg)
            .child(
                div()
                    .flex()
                    .gap(px(10.))
                    .text_size(px(12.))
                    .child(
                        div()
                            .id("back-agents")
                            .cursor_pointer()
                            .text_color(palette.accent)
                            .child("Agents")
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.close_tab(DockTabKind::Document(id), cx);
                                this.open_subagents_dock(cx);
                                cx.notify();
                            })),
                    )
                    .child(div().flex_1().truncate().child(chat.row.title.clone()))
                    .when(open.is_none() && chat.shown.loading, |head| {
                        head.child("Loading...")
                    }),
            )
            .child(messages);
        if let Some(error) = &chat.shown.error {
            root = root.child(div().text_color(palette.err).child(error.clone()));
        }
        root.child(
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(Input::new(&chat.input).w_full()),
                )
                .child(
                    div()
                        .id("send-secondary")
                        .cursor_pointer()
                        .text_color(palette.accent)
                        .child("Send")
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.send_conversation(id, window, cx)
                        })),
                ),
        )
        .into_any_element()
    }

    fn render_subagents_dock_body(
        &self,
        active_detail: Option<&SessionDetail>,
        all_sessions: &[SessionRow],
        subagents: &[&SessionRow],
        palette: &BeepPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let palette = *palette;

        let parent_row = active_detail
            .and_then(|d| d.row.parent_id.as_deref())
            .and_then(|pid| all_sessions.iter().find(|r| r.id == pid));

        let row_hover = palette.dark_tint(0.05, palette.hover);
        let hairline = palette.dark_tint(0.065, palette.border);
        let mut list = div().w_full().p(px(6.0)).flex().flex_col().gap(px(2.0));

        list = list.child(
            div()
                .id("choose-conversation")
                .cursor_pointer()
                .p(px(8.))
                .text_size(px(12.))
                .text_color(palette.accent)
                .child(if self.pick_conversation {
                    "Back to agents"
                } else {
                    "Open another conversation..."
                })
                .on_click(cx.listener(|this, _, _, cx| {
                    this.pick_conversation = !this.pick_conversation;
                    cx.notify();
                })),
        );
        if self.pick_conversation {
            for (idx, row) in all_sessions.iter().enumerate().filter(|(_, r)| {
                active_detail.is_none_or(|d| d.row.id != r.id || d.row.machine_id != r.machine_id)
            }) {
                let row = row.clone();
                list = list.child(
                    div()
                        .id(("second-session", idx))
                        .cursor_pointer()
                        .p(px(8.))
                        .text_size(px(12.))
                        .text_color(palette.fg)
                        .hover(move |s| s.bg(row_hover))
                        .child(format!("{} · {}", row.machine_name, row.title))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.show_conversation(row.clone(), window, cx)
                        })),
                );
            }
            return div()
                .id("choose-session-list")
                .size_full()
                .overflow_y_scrollbar()
                .child(list)
                .into_any_element();
        }
        if !self.hidden_children.is_empty() {
            list = list.child(
                div()
                    .id("show-hidden-children")
                    .cursor_pointer()
                    .text_size(px(12.))
                    .text_color(palette.muted)
                    .child("Show dismissed agents")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.hidden_children.clear();
                        cx.notify();
                    })),
            );
        }
        if subagents.is_empty() && parent_row.is_none() {
            list = list.child(
                div()
                    .p(px(8.))
                    .text_size(px(12.))
                    .text_color(palette.muted)
                    .child("Subagents spawned by this session appear here."),
            );
        }

        if let Some(parent) = parent_row {
            let p_machine = parent.machine_id.clone();
            let p_id = parent.id.clone();
            list = list.child(
                div()
                    .id("dock-subagent-parent-link")
                    .w_full()
                    .px(px(8.0))
                    .py(px(6.0))
                    .rounded(px(RADIUS_SM))
                    .cursor_pointer()
                    .hover(move |s| s.bg(row_hover))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.activate_session_preserving_screen(
                            p_machine.clone(),
                            p_id.clone(),
                            cx,
                        );
                    }))
                    .child(
                        div()
                            .min_w_0()
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .font_family(chrome_font())
                                    .text_size(px(11.0))
                                    .text_color(palette.dim)
                                    .child("Parent"),
                            )
                            .child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .font_family(sans_font())
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_size(px(12.5))
                                    .text_color(palette.fg)
                                    .child(SharedString::from(parent.title.clone())),
                            ),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .font_family(chrome_font())
                            .text_size(px(10.5))
                            .text_color(palette.muted)
                            .child("Open"),
                    ),
            );
            if !subagents.is_empty() {
                list = list.child(div().w_full().h(px(1.0)).my(px(2.0)).bg(hairline));
            }
        }

        for (idx, sub) in subagents.iter().enumerate() {
            let child_key = (sub.machine_id.clone(), sub.id.clone());
            if !sub.is_running && self.hidden_children.contains(&child_key) {
                continue;
            }
            let row_id = ElementId::Name(SharedString::from(format!(
                "dock-subagent-row-{idx}-{}",
                sub.id
            )));
            let base_subtitle = sub
                .doing
                .as_deref()
                .filter(|s| !s.trim().is_empty())
                .or_else(|| {
                    sub.last_message_preview
                        .as_deref()
                        .filter(|s| !s.trim().is_empty())
                })
                .map(str::trim)
                .unwrap_or(sub.machine_name.as_str());
            let meta_line = if sub.updated_label.trim().is_empty() {
                base_subtitle.to_owned()
            } else {
                format!("{base_subtitle} · {}", sub.updated_label.trim())
            };

            let sub_machine = sub.machine_id.clone();
            let sub_id = sub.id.clone();

            let mut title_row = div().min_w_0().flex().items_center().gap(px(6.0)).child(
                div()
                    .min_w_0()
                    .truncate()
                    .font_family(sans_font())
                    .font_weight(FontWeight::MEDIUM)
                    .text_size(px(13.0))
                    .line_height(px(18.0))
                    .text_color(palette.fg)
                    .child(SharedString::from(sub.title.clone())),
            );
            if !sub.agent.trim().is_empty() {
                title_row = title_row.child(
                    div()
                        .flex_shrink_0()
                        .px(px(5.0))
                        .rounded(px(RADIUS_SM))
                        .border_1()
                        .border_color(hairline)
                        .font_family(chrome_font())
                        .font_weight(FontWeight::MEDIUM)
                        .text_size(px(10.5))
                        .line_height(px(15.0))
                        .text_color(palette.muted)
                        .child(SharedString::from(sub.agent.clone())),
                );
            }

            let row = (*sub).clone();
            title_row = title_row.child(
                div()
                    .id(("child-details", idx))
                    .text_size(px(11.))
                    .cursor_pointer()
                    .text_color(palette.accent)
                    .child("Transcript")
                    .on_click(cx.listener(move |this, _, window, cx| {
                        cx.stop_propagation();
                        this.show_conversation(row.clone(), window, cx);
                    })),
            );
            if !sub.is_running && sub.status != RowStatus::Working {
                title_row = title_row.child(
                    div()
                        .id(("child-dismiss", idx))
                        .text_size(px(11.))
                        .cursor_pointer()
                        .text_color(palette.muted)
                        .child("Dismiss")
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.hidden_children.insert(child_key.clone());
                            cx.notify();
                        })),
                );
            }
            if sub.is_running || sub.status == RowStatus::Working {
                let machine = sub_machine.clone();
                let session = sub_id.clone();
                title_row = title_row.child(
                    div()
                        .id(("stop-child", idx))
                        .ml_auto()
                        .text_color(palette.err)
                        .text_size(px(11.))
                        .cursor_pointer()
                        .child("Stop")
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.controller
                                .stop_session(machine.clone(), session.clone());
                        })),
                );
            }
            list = list.child(
                div()
                    .id(row_id)
                    .w_full()
                    .px(px(8.0))
                    .py(px(6.0))
                    .rounded(px(RADIUS_SM))
                    .cursor_pointer()
                    .hover(move |s| s.bg(row_hover))
                    .flex()
                    .items_start()
                    .gap(px(8.0))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.activate_session_preserving_screen(
                            sub_machine.clone(),
                            sub_id.clone(),
                            cx,
                        );
                    }))
                    .child(
                        div()
                            .w(px(16.0))
                            .h(px(18.0))
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(render_status_indicator(sub.status, &palette)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(1.0))
                            .child(title_row)
                            .child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .font_family(sans_font())
                                    .text_size(px(11.5))
                                    .line_height(px(16.0))
                                    .text_color(palette.muted)
                                    .child(SharedString::from(meta_line)),
                            ),
                    ),
            );
        }

        div()
            .id("right-dock-subagents-scroll")
            .size_full()
            .overflow_y_scrollbar()
            .child(list)
            .into_any_element()
    }

    fn activate_session_preserving_screen(
        &mut self,
        machine_id: String,
        session_id: String,
        cx: &mut Context<Self>,
    ) {
        if self.screen == MainScreen::Timeline {
            self.select_timeline_session(machine_id, session_id, None, None, cx);
        } else {
            self.select_session(machine_id, session_id, cx);
        }
    }

    fn mount_viewer<V: gpui_kit::Render + 'static>(
        &mut self,
        title: String,
        view: Entity<V>,
        is_open: fn(&V) -> bool,
        html: Option<Entity<LazyHtmlPreview>>,
        cx: &mut Context<Self>,
    ) {
        self.next_document += 1;
        let id = self.next_document;
        let subscription = cx.observe(&view, move |this, pane, cx| {
            if !is_open(pane.read(cx)) {
                this.close_tab(DockTabKind::Document(id), cx);
            }
        });
        self.viewers.insert(
            id,
            ViewerTab {
                title,
                view: view.into(),
                html,
                sheet: None,
                _subscription: subscription,
            },
        );
        self.place_document(id, cx);
    }

    fn mount_file(&mut self, preview: LocalFilePreview, cx: &mut Context<Self>) {
        if let LocalFilePreview::Code {
            machine_id,
            root,
            rel_path,
            ..
        } = &preview
            && let Some((&id, _)) = self.files.iter().find(|(id, file)| {
                self.has_dock_tab(DockTabKind::Document(**id))
                    && matches!(&file.file_preview, Some(LocalFilePreview::Code {
                    machine_id: machine, root: base, rel_path: path, ..
                }) if machine == machine_id && base == root && path == rel_path)
            })
        {
            if let Some(file) = self.files.get_mut(&id)
                && !file.file_edit_active
            {
                file.file_preview = Some(preview);
            }
            self.switch_right_dock(RightDockMode::Document(id), cx);
            return;
        }
        self.next_document += 1;
        let id = self.next_document;
        self.files.insert(
            id,
            FileTab {
                file_preview: Some(preview),
                origin: self.preview_origin,
                ..Default::default()
            },
        );
        self.place_document(id, cx);
    }

    fn place_document(&mut self, id: u64, cx: &mut Context<Self>) {
        let path = self.opening.take();
        let saved = path
            .as_ref()
            .and_then(|path| self.reopening.iter().position(|tab| tab.path == *path))
            .map(|at| self.reopening.remove(at));
        if let Some(path) = path {
            self.document_paths.insert(id, path);
        }
        if let Some(saved) = saved {
            self.place_saved(id, &saved, cx);
            return;
        }

        let slot = self.slot_for_preview();
        let tabs = match slot {
            DockSlot::Top => &mut self.top_dock_tabs,
            DockSlot::Bottom => &mut self.bottom_dock_tabs,
            DockSlot::Below => &mut self.below_tabs,
        };
        tabs.insert(0, DockTabKind::Document(id));
        self.set_dock_slot_mode(slot, RightDockMode::Document(id), cx);
        self.remember_tabs();
    }

    fn place_saved(&mut self, id: u64, saved: &SavedTab, cx: &mut Context<Self>) {
        let tabs = match saved.slot {
            DockSlot::Top => &mut self.top_dock_tabs,
            DockSlot::Bottom => &mut self.bottom_dock_tabs,
            DockSlot::Below => &mut self.below_tabs,
        };
        tabs.insert(saved.position.min(tabs.len()), DockTabKind::Document(id));

        // A folded pane stays folded, and opens on the tab it had.
        let mode = RightDockMode::Document(id);
        let folded = saved.slot != DockSlot::Below && self.right_dock_dismissed;
        if saved.selected && folded {
            self.collapsed_tab = Some(DockTabKind::Document(id));
        } else if saved.selected {
            self.set_dock_slot_mode(saved.slot, mode, cx);
        }
        cx.notify();
    }

    fn focused_editor(&self, window: &Window, cx: &gpui_kit::App) -> Option<u64> {
        self.files.iter().find_map(|(&id, file)| {
            file.file_edit_textarea
                .as_ref()
                .is_some_and(|ta| ta.read(cx).focus_handle(cx).is_focused(window))
                .then_some(id)
        })
    }

    fn can_edit_preview_file(file: &FileTab) -> bool {
        matches!(
            &file.file_preview,
            Some(LocalFilePreview::Code {
                truncated: false,
                binary: false,
                root,
                rel_path,
                ..
            }) if !rel_path.is_empty() && (!root.is_empty() || Path::new(rel_path).is_absolute())
        )
    }

    fn resolve_preview_root_and_rel(&self, path: &Path) -> (String, String) {
        let mut candidates: Vec<PathBuf> = Vec::new();
        let mut push_root = |opt: Option<PathBuf>| {
            if let Some(buf) = opt
                && !buf.as_os_str().is_empty()
                && !candidates
                    .iter()
                    .any(|existing| paths_match_ui(existing, &buf))
            {
                candidates.push(buf);
            }
        };

        if !self.new_session_mode
            && let Some(detail) = self.controller.open_session_arc()
        {
            push_root(active_session_root(&detail));
            for wt in &detail.worktrees {
                push_root(Some(wt.path.clone()));
            }
            push_root(detail.row.cwd.clone());
        }
        push_root(self.controller.open_files_root());
        push_root(project_cwd(&self.controller, self.project_id.as_deref()));

        if path.is_absolute() {
            if let Some((root_str, rel_str)) = candidates
                .iter()
                .filter_map(|cand| {
                    path.strip_prefix(cand)
                        .ok()
                        .filter(|rel| !rel.as_os_str().is_empty())
                        .map(|rel| {
                            (
                                cand.to_string_lossy().into_owned(),
                                rel.to_string_lossy().replace('\\', "/"),
                            )
                        })
                })
                .max_by_key(|(root_str, _)| root_str.len())
            {
                return (root_str, rel_str);
            }
            if let (Some(parent), Some(name)) = (path.parent(), path.file_name()) {
                return (
                    parent.to_string_lossy().into_owned(),
                    name.to_string_lossy().into_owned(),
                );
            }
            return (String::new(), path.to_string_lossy().into_owned());
        }

        let clean_rel = path
            .to_string_lossy()
            .trim_start_matches("./")
            .replace('\\', "/");
        if let Some(primary) = candidates.first() {
            return (primary.to_string_lossy().into_owned(), clean_rel);
        }
        (String::new(), clean_rel)
    }

    fn handle_file_preview_mouse_down(
        &mut self,
        id: u64,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if event.click_count == 3 {
            self.start_file_edit(id, window, cx);
        }
    }

    pub fn start_file_edit(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(file) = self.files.get_mut(&id) else {
            return;
        };
        if file.file_edit_active || !Self::can_edit_preview_file(file) {
            return;
        }
        let Some(LocalFilePreview::Code { text, .. }) = &file.file_preview else {
            return;
        };
        let initial_text = text.clone();
        let textarea = cx.new(|cx| TextareaState::new(window, cx).default_value(initial_text));
        textarea.update(cx, |state, cx| state.focus(window, cx));
        let sub = cx.subscribe(
            &textarea,
            move |this, state, event: &InputEvent, cx| match event {
                InputEvent::Change => {
                    let Some(file) = this.files.get_mut(&id) else {
                        return;
                    };
                    let current = state.read(cx).value();
                    let matches_saved = matches!(
                        &file.file_preview,
                        Some(LocalFilePreview::Code { text, .. }) if text == current.as_ref()
                    );
                    let next_dirty = !matches_saved;
                    if file.file_edit_dirty != next_dirty
                        || (next_dirty && file.file_edit_status.is_some())
                    {
                        file.file_edit_dirty = next_dirty;
                        if next_dirty {
                            file.file_edit_status = None;
                        }
                        cx.notify();
                    }
                }
                InputEvent::Focus | InputEvent::Blur => cx.notify(),
                InputEvent::PressEnter { .. } => {}
            },
        );

        file.file_edit_active = true;
        file.file_edit_dirty = false;
        file.file_edit_saving = false;
        file.file_edit_status = None;
        file.file_edit_textarea = Some(textarea);
        file.file_edit_sub = Some(sub);
        cx.notify();
    }

    pub fn end_file_edit(&mut self, id: u64, cx: &mut Context<Self>) {
        let Some(file) = self.files.get_mut(&id) else {
            return;
        };
        if file.file_edit_saving {
            return;
        }
        file.file_edit_active = false;
        file.file_edit_dirty = false;
        file.file_edit_status = None;
        file.file_edit_textarea = None;
        file.file_edit_sub = None;

        cx.notify();
    }

    pub fn save_file_edit(&mut self, id: u64, cx: &mut Context<Self>) {
        let Some(file) = self.files.get_mut(&id) else {
            return;
        };
        if !file.file_edit_active || file.file_edit_saving {
            return;
        }
        let Some(ref textarea) = file.file_edit_textarea else {
            return;
        };
        let new_text = textarea.read(cx).value().to_string();
        let Some(LocalFilePreview::Code {
            machine_id,
            root,
            rel_path,
            ..
        }) = &file.file_preview
        else {
            return;
        };
        let machine_id = machine_id.clone();
        let root = root.clone();
        let rel_path = rel_path.clone();

        file.file_edit_saving = true;
        file.file_edit_status = Some("Saving...".to_owned());
        file.file_edit_save_seq = file.file_edit_save_seq.wrapping_add(1);
        let seq = file.file_edit_save_seq;
        cx.notify();

        let mut rx = self.controller.save_file_bytes(
            machine_id,
            root,
            rel_path,
            new_text.as_bytes().to_vec(),
        );
        if let Ok(outcome) = rx.try_recv() {
            self.finish_file_edit_save(id, seq, new_text, outcome, cx);
            return;
        }

        cx.spawn(async move |weak, cx| {
            let Ok(outcome) = rx.await else {
                return;
            };
            let _ = weak.update(cx, |this, cx| {
                this.finish_file_edit_save(id, seq, new_text, outcome, cx);
            });
        })
        .detach();
    }

    fn finish_file_edit_save(
        &mut self,
        id: u64,
        seq: u64,
        saved_text: String,
        outcome: anyhow::Result<String>,
        cx: &mut Context<Self>,
    ) {
        let Some(file) = self.files.get_mut(&id) else {
            return;
        };
        if file.file_edit_save_seq != seq {
            return;
        }
        file.file_edit_saving = false;
        match outcome {
            Ok(_) => {
                if let Some(LocalFilePreview::Code {
                    text,
                    lines,
                    truncated,
                    ..
                }) = &mut file.file_preview
                {
                    let (new_lines, new_truncated) =
                        collect_bounded_code_lines(&saved_text, false, MAX_LOCAL_CODE_LINES);
                    *text = saved_text.clone();
                    *lines = new_lines;
                    *truncated = new_truncated;
                }
                let still_matches = file
                    .file_edit_textarea
                    .as_ref()
                    .is_none_or(|ta| ta.read(cx).value().as_ref() == saved_text);
                file.file_edit_dirty = !still_matches;
                file.file_edit_status = Some("Saved".to_owned());
                self.refresh_active_diff(cx);
            }
            Err(err) => {
                file.file_edit_status = Some(format!("Save failed: {err}"));
                self.last_error = Some(format!("{err}"));
                cx.notify();
            }
        }
    }

    fn export_image(&mut self, id: u64, save: bool, cx: &mut Context<Self>) {
        let Some(file) = self.files.get_mut(&id) else {
            return;
        };
        let Some(LocalFilePreview::Image { title, bytes, .. }) = &file.file_preview else {
            return;
        };
        let bytes = bytes.clone();
        let target = if save {
            let Some(directory) = dirs::download_dir().or_else(dirs::home_dir) else {
                self.last_error = Some("Downloads folder unavailable".into());
                cx.notify();
                return;
            };
            Some(cx.prompt_for_new_path(&directory, Some(&crate::composer::png_file_name(title))))
        } else {
            None
        };
        cx.spawn(async move |weak, cx| {
            let result: anyhow::Result<()> = async {
                let path = match target {
                    Some(rx) => {
                        let Some(path) = rx.await?? else {
                            return Ok(());
                        };
                        Some(path)
                    }
                    None => None,
                };
                let image = cx
                    .background_executor()
                    .spawn(async move {
                        let png = crate::composer::convert_image_bytes_to_png(&bytes, None)
                            .map_err(anyhow::Error::msg)?;
                        if let Some(path) = path {
                            use std::io::Write as _;
                            std::fs::File::create_new(path)?.write_all(&png)?;
                            Ok::<_, anyhow::Error>(None)
                        } else {
                            Ok(Some(gpui_kit::Image::from_bytes(
                                gpui_kit::ImageFormat::Png,
                                png,
                            )))
                        }
                    })
                    .await?;
                if let Some(image) = image {
                    cx.update(|cx| {
                        cx.write_to_clipboard(gpui_kit::ClipboardItem::new_image(&image))
                    })
                }
                Ok(())
            }
            .await;
            if let Err(error) = result {
                let _ = weak.update(cx, |this, cx| {
                    this.last_error = Some(format!("Could not export image: {error}"));
                    cx.notify()
                });
            }
        })
        .detach();
    }

    fn render_local_file_preview(
        &self,
        id: u64,
        palette: &BeepPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(file) = self.files.get(&id) else {
            return div().into_any_element();
        };
        let origin = file.origin;
        let palette = *palette;
        let title = match &file.file_preview {
            Some(LocalFilePreview::Code { title, .. } | LocalFilePreview::Image { title, .. }) => {
                title.clone()
            }
            None => "Preview".to_owned(),
        };
        let editable = Self::can_edit_preview_file(file);
        let editing = file.file_edit_active && file.file_edit_textarea.is_some();

        let back_label = if origin == RightDockMode::Artifacts {
            "Back to Artifacts"
        } else {
            "Back to Files"
        };

        let mut controls = div().flex().items_center().gap(px(4.0)).flex_shrink_0();

        if matches!(file.file_preview, Some(LocalFilePreview::Image { .. })) {
            for (button_id, label, save) in [
                ("image-copy", "Copy image", false),
                ("image-save", "Save PNG", true),
            ] {
                controls = controls.child(
                    div()
                        .id(button_id)
                        .cursor_pointer()
                        .text_color(palette.accent)
                        .text_size(px(12.))
                        .child(label)
                        .on_click(
                            cx.listener(move |this, _, _, cx| this.export_image(id, save, cx)),
                        ),
                );
            }
        }
        if editing {
            let can_save = !file.file_edit_saving;
            let save_border = if file.file_edit_dirty && !file.file_edit_saving {
                palette.accent
            } else {
                palette.border_strong
            };
            let save_bg = if file.file_edit_dirty && !file.file_edit_saving {
                palette.active_pill
            } else {
                palette.elevated
            };
            let save_fg = if file.file_edit_dirty && !file.file_edit_saving {
                palette.fg
            } else {
                palette.muted
            };
            let mut save_btn = div()
                .id("local-file-preview-save")
                .debug_selector(|| "local-file-preview-save".into())
                .h(px(22.0))
                .px(px(8.0))
                .rounded(px(RADIUS_XS))
                .bg(save_bg)
                .border_1()
                .border_color(save_border)
                .flex()
                .items_center()
                .font_family(sans_font())
                .font_weight(FontWeight::MEDIUM)
                .text_size(px(11.5))
                .text_color(save_fg)
                .child("Save");
            if can_save {
                save_btn = save_btn
                    .cursor_pointer()
                    .hover(move |s| s.bg(palette.hover).border_color(palette.accent))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.save_file_edit(id, cx);
                    }));
            }

            controls = controls.child(save_btn).child(
                Button::new("local-file-preview-done")
                    .ghost()
                    .xsmall()
                    .label("Done")
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.end_file_edit(id, cx);
                    })),
            );
        } else if editable {
            controls = controls.child(
                Button::new("local-file-preview-edit")
                    .ghost()
                    .xsmall()
                    .label("Edit")
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.start_file_edit(id, window, cx);
                    })),
            );
        }

        controls = controls.child(
            Button::new("local-file-preview-back")
                .ghost()
                .xsmall()
                .label(back_label)
                .on_click(cx.listener(move |this, _, _, cx| {
                    if origin == RightDockMode::Artifacts {
                        this.open_artifacts_dock(cx);
                    } else {
                        this.open_files_dock(cx);
                    }
                })),
        );

        let mut left_title = div().min_w_0().flex().items_center().gap(px(6.0)).child(
            div()
                .min_w_0()
                .truncate()
                .font_family(mono_font())
                .text_size(px(11.5))
                .text_color(palette.fg)
                .child(SharedString::from(title)),
        );

        if editing {
            let status_text = if file.file_edit_saving {
                "Saving..."
            } else if let Some(ref status) = file.file_edit_status {
                status.as_str()
            } else if file.file_edit_dirty {
                "Editing · Unsaved"
            } else {
                "Editing"
            };
            left_title = left_title.child(
                div()
                    .flex_shrink_0()
                    .font_family(chrome_font())
                    .text_size(px(11.0))
                    .text_color(palette.muted)
                    .child(SharedString::from(status_text.to_owned())),
            );
        }

        let toolbar = div()
            .h(px(30.0))
            .flex_shrink_0()
            .w_full()
            .px(px(10.0))
            .bg(palette.sheet)
            .border_b_1()
            .border_color(palette.dark_tint(0.06, palette.border))
            .flex()
            .items_center()
            .justify_between()
            .gap(px(8.0))
            .child(left_title)
            .child(controls);

        let body = match (&file.file_preview, &file.file_edit_textarea) {
            (Some(LocalFilePreview::Code { .. }), Some(textarea)) if file.file_edit_active => {
                let editor_bg = if palette.dark {
                    Hsla::from(rgb(0x0B0C0E))
                } else {
                    palette.bg_base
                };
                div()
                    .id("local-file-preview-editor")
                    .debug_selector(|| "local-file-preview-editor".into())
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .p(px(8.0))
                    .bg(editor_bg)
                    .flex()
                    .flex_col()
                    .child(
                        Textarea::new(textarea)
                            .size_full()
                            .flex_1()
                            .min_h_0()
                            .bg(editor_bg)
                            .rounded(px(RADIUS_XS))
                            .font_family(mono_font())
                            .text_size(px(12.5))
                            .text_color(palette.fg),
                    )
                    .into_any_element()
            }
            (Some(LocalFilePreview::Image { image, .. }), _) => {
                let sz = image.size(0);
                let raw_w = i32::from(sz.width).max(1) as u32;
                let raw_h = i32::from(sz.height).max(1) as u32;
                let (fitted_w, fitted_h) = fit_screenshot_dimensions(
                    raw_w,
                    raw_h,
                    (self.right_dock_width_px - 24.0).max(64.0),
                    560.0,
                )
                .unwrap_or((240.0, 240.0));
                let deep_bg = if palette.dark {
                    Hsla::from(rgb(0x0B0C0E))
                } else {
                    palette.bg_base
                };

                div()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .p(px(10.0))
                    .bg(deep_bg)
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(img(image.clone()).w(px(fitted_w)).h(px(fitted_h)))
                    .into_any_element()
            }
            (Some(LocalFilePreview::Code{title,text,truncated:false,binary:false,..}),_) if title.to_ascii_lowercase().ends_with(".md") || title.to_ascii_lowercase().ends_with(".markdown")=>{
                let markdown=crate::markdown::transcript_markdown(SharedString::from(format!("preview-{title}")).into(),SharedString::from(text.clone()),crate::markdown::beep_markdown_style(&palette),&palette);
                div().id("markdown-preview").flex_1().min_h_0().p(px(14.)).overflow_y_scrollbar().child(markdown).into_any_element()
            }
            (
                Some(LocalFilePreview::Code {
                    lines, truncated, ..
                }),
                _,
            ) => {
                let mut code_list = div().w_full().py(px(8.0)).flex().flex_col();
                for (idx, line) in lines.iter().enumerate() {
                    code_list = code_list.child(
                        div()
                            .w_full()
                            .px(px(10.0))
                            .flex()
                            .items_start()
                            .gap(px(10.0))
                            .font_family(mono_font())
                            .text_size(px(12.0))
                            .line_height(px(18.0))
                            .child(
                                div()
                                    .w(px(36.0))
                                    .flex_shrink_0()
                                    .text_right()
                                    .text_color(palette.dim)
                                    .child(SharedString::from((idx + 1).to_string())),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_color(palette.fg)
                                    .child(SharedString::from(line.clone())),
                            ),
                    );
                }
                if *truncated {
                    code_list = code_list.child(
                        div()
                            .px(px(12.0))
                            .pt(px(8.0))
                            .font_family(chrome_font())
                            .text_size(px(11.0))
                            .text_color(palette.muted)
                            .child("Preview truncated."),
                    );
                }

                div()
                    .id("local-file-preview-scroll")
                    .debug_selector(|| "local-file-preview-scroll".into())
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .overflow_y_scrollbar()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this,event,window,cx|this.handle_file_preview_mouse_down(id,event,window,cx)),
                    )
                    .child(code_list)
                    .into_any_element()
            }
            (None, _) => div()
                .flex_1()
                .min_h_0()
                .w_full()
                .flex()
                .items_center()
                .justify_center()
                .p(px(20.0))
                .child(
                    div()
                        .max_w(px(320.0))
                        .font_family(sans_font())
                        .text_size(px(12.5))
                        .line_height(px(18.5))
                        .text_color(palette.muted)
                        .child(
                            "Click an HTML, PDF, SVG, or 3D file in the Files dock or chat to open it here.",
                        ),
                )
                .into_any_element(),
        };

        div()
            .flex()
            .flex_col()
            .size_full()
            .min_w_0()
            .bg(palette.sheet)
            .child(toolbar)
            .child(body)
            .into_any_element()
    }
}

fn dock_tab_color(active: bool, palette: &BeepPalette) -> Hsla {
    match (palette.dark, active) {
        (true, true) => Hsla::from(rgb(0xE6E8EC)),
        (false, true) => palette.fg,
        (_, false) => palette.muted,
    }
}

fn dock_tab_pill(active: bool, palette: &BeepPalette) -> gpui_kit::Div {
    let hover = palette.dark_tint(0.05, palette.hover);
    let tab = div()
        .h(px(24.0))
        .px(px(7.0))
        .flex_shrink_0()
        .whitespace_nowrap()
        .rounded(px(RADIUS_SM))
        .flex()
        .items_center()
        .gap(px(4.0));

    if active {
        tab.bg(palette.dark_tint(0.08, palette.active_pill))
    } else {
        tab.hover(move |s| s.bg(hover))
    }
}

fn dock_icon_button(palette: &BeepPalette) -> gpui_kit::Div {
    let hover = palette.dark_tint(0.05, palette.hover);
    div()
        .size(px(24.0))
        .flex_shrink_0()
        .rounded(px(RADIUS_SM))
        .cursor_pointer()
        .hover(move |s| s.bg(hover))
        .flex()
        .items_center()
        .justify_center()
}

fn render_dock_tab_icon(tab: DockTabKind, color: Hsla) -> AnyElement {
    match tab {
        DockTabKind::Document(_) => icons::render_glyph(icons::UiGlyph::File, 11., color),
        DockTabKind::Files => icons::render_glyph(icons::UiGlyph::Folder, 11.0, color),
        DockTabKind::Changes => icons::render_glyph(icons::UiGlyph::Changes, 11.0, color),
        DockTabKind::Artifacts => icons::render_glyph(icons::UiGlyph::Artifacts, 11.0, color),
        DockTabKind::Agents => icons::render_glyph(icons::UiGlyph::Subagents, 11.0, color),
        DockTabKind::Terminal => icons::render_glyph(icons::UiGlyph::Terminals, 11.0, color),
        DockTabKind::Devices => render_device_phone_glyph(color),
    }
}

fn render_device_phone_glyph(color: Hsla) -> AnyElement {
    div()
        .w(px(11.0))
        .h(px(11.0))
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .child(
            div()
                .w(px(7.5))
                .h(px(11.0))
                .rounded(px(1.5))
                .border_1()
                .border_color(color)
                .pb(px(1.5))
                .flex()
                .items_end()
                .justify_center()
                .child(div().w(px(2.5)).h(px(1.0)).rounded_full().bg(color)),
        )
        .into_any_element()
}

fn render_split_pane_glyph(color: Hsla) -> AnyElement {
    div()
        .w(px(12.0))
        .h(px(11.0))
        .rounded(px(2.0))
        .border_1()
        .border_color(color)
        .flex()
        .flex_col()
        .justify_end()
        .child(div().w_full().h(px(4.5)).border_t_1().border_color(color))
        .into_any_element()
}

/// Extracts unique previewable artifacts linked across the active session's transcript entries.
pub fn extract_session_artifacts(
    detail: Option<&SessionDetail>,
    base_cwd: Option<&Path>,
) -> Vec<SessionArtifactItem> {
    let Some(open) = detail else {
        return Vec::new();
    };

    let active_root = active_session_root(open).or_else(|| base_cwd.map(Path::to_path_buf));
    let session_cwd = open.row.cwd.as_deref().or(base_cwd);

    let mut items = Vec::new();
    let mut seen_resolved = HashSet::new();

    for (idx, entry) in open.entries.iter().enumerate() {
        let turn_number = idx + 1;
        for raw in extract_artifact_links(&entry.markdown) {
            let resolved = resolve_session_relative_path(&raw, active_root.as_deref(), session_cwd);

            if !seen_resolved.insert(resolved.clone()) {
                continue;
            }

            let display_name = raw
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("artifact")
                .to_owned();
            let display_rel = raw.to_string_lossy().into_owned();
            let kind = classify_artifact_path(&raw);

            items.push(SessionArtifactItem {
                raw_path: raw,
                resolved_path: resolved,
                display_name,
                display_rel,
                kind,
                turn_number,
                timestamp_label: entry.timestamp_label.clone(),
            });
        }
    }

    items
}

fn active_session_root(detail: &SessionDetail) -> Option<PathBuf> {
    detail
        .active_worktree
        .clone()
        .or_else(|| detail.row.cwd.clone())
}

fn session_diff_root(detail: &SessionDetail) -> Option<PathBuf> {
    detail
        .row
        .cwd
        .clone()
        .or_else(|| active_session_root(detail))
}

fn normalize_comparable_path(path: &Path) -> String {
    let slashed = path.to_string_lossy().trim().replace('\\', "/");
    let trimmed = slashed.trim_end_matches('/');
    let norm = if trimmed.is_empty() && slashed.starts_with('/') {
        "/"
    } else {
        trimmed
    };
    if let Some(rest) = norm.strip_prefix("/private/var/") {
        format!("/var/{rest}")
    } else if norm == "/private/var" {
        "/var".to_owned()
    } else if let Some(rest) = norm.strip_prefix("/private/tmp/") {
        format!("/tmp/{rest}")
    } else if norm == "/private/tmp" {
        "/tmp".to_owned()
    } else {
        norm.to_owned()
    }
}

/// Whether `path` is `folder` or inside it. Windows machines send backslashes.
fn in_folder(path: &Path, folder: &Path) -> bool {
    let (path, folder) = (
        normalize_comparable_path(path),
        normalize_comparable_path(folder),
    );
    !folder.is_empty()
        && path
            .strip_prefix(folder.as_str())
            .is_some_and(|rest| rest.is_empty() || rest.starts_with('/') || folder.ends_with('/'))
}

fn paths_match_ui(a: &Path, b: &Path) -> bool {
    normalize_comparable_path(a) == normalize_comparable_path(b)
}

fn find_active_worktree_summary<'a>(
    detail: &'a SessionDetail,
    active_root: &Path,
) -> Option<&'a WorktreeSummary> {
    detail
        .worktrees
        .iter()
        .find(|wt| paths_match_ui(&wt.path, active_root))
        .or_else(|| {
            detail
                .row
                .cwd
                .as_deref()
                .filter(|cwd| paths_match_ui(cwd, active_root))
                .and_then(|_| detail.worktrees.iter().find(|wt| wt.own))
        })
}

fn strip_trailing_worktree_dir(path: &Path) -> Option<PathBuf> {
    let parts: Vec<Component<'_>> = path.components().collect();
    let is_named =
        |at: usize, name: &str| parts.get(at).is_some_and(|part| part.as_os_str() == name);
    let split_at = (0..parts.len()).find(|&at| {
        (is_named(at, ".worktrees") && parts.len() > at + 1)
            || (is_named(at, ".claude") && is_named(at + 1, "worktrees") && parts.len() > at + 2)
    })?;
    let checkout: PathBuf = parts[..split_at].iter().collect();
    (!checkout.as_os_str().is_empty()).then_some(checkout)
}

fn resolve_session_relative_path(
    candidate: &Path,
    active_root: Option<&Path>,
    session_cwd: Option<&Path>,
) -> PathBuf {
    if candidate.is_absolute() {
        return candidate.to_path_buf();
    }

    let raw = candidate.to_string_lossy();
    let cleaned = raw
        .trim()
        .trim_start_matches("./")
        .trim_start_matches(".\\");
    let rel_norm = cleaned.replace('\\', "/");
    let clean_path = Path::new(cleaned);

    let has_worktree_prefix = rel_norm.starts_with(".worktrees/")
        || rel_norm == ".worktrees"
        || rel_norm.starts_with(".claude/worktrees/")
        || rel_norm == ".claude/worktrees";

    if has_worktree_prefix {
        if let Some(base) = session_cwd.or(active_root) {
            if let Some(checkout_root) = strip_trailing_worktree_dir(base) {
                return checkout_root.join(clean_path);
            }
            return base.join(clean_path);
        }
        return clean_path.to_path_buf();
    }

    if let Some(root) = active_root {
        let primary = root.join(clean_path);
        if !primary.exists()
            && let Some(cwd) = session_cwd
            && !paths_match_ui(cwd, root)
        {
            let fallback = cwd.join(clean_path);
            if fallback.exists() {
                return fallback;
            }
        }
        return primary;
    }

    if let Some(cwd) = session_cwd {
        return cwd.join(clean_path);
    }

    clean_path.to_path_buf()
}

fn decode_bounded_utf8_checked(bytes: &[u8], max_bytes: usize) -> (String, bool, bool) {
    let truncated = bytes.len() > max_bytes;
    let slice = if truncated {
        &bytes[..max_bytes]
    } else {
        bytes
    };
    let binary = if truncated {
        slice.contains(&0)
    } else {
        bytes.contains(&0) || std::str::from_utf8(bytes).is_err()
    };
    (
        String::from_utf8_lossy(slice).into_owned(),
        truncated,
        binary,
    )
}

fn decode_bounded_utf8(bytes: &[u8], max_bytes: usize) -> (String, bool) {
    let (text, truncated, _) = decode_bounded_utf8_checked(bytes, max_bytes);
    (text, truncated)
}

fn collect_bounded_code_lines(
    raw: &str,
    byte_truncated: bool,
    max_lines: usize,
) -> (Vec<String>, bool) {
    let mut lines = Vec::new();
    let mut line_truncated = byte_truncated;
    for (idx, line) in raw.lines().enumerate() {
        if idx >= max_lines {
            line_truncated = true;
            break;
        }
        lines.push(line.to_owned());
    }
    (lines, line_truncated)
}

fn read_bounded_utf8_checked(
    path: &Path,
    max_bytes: usize,
) -> std::io::Result<(String, bool, bool)> {
    let file = std::fs::File::open(path)?;
    let mut buf = Vec::with_capacity(max_bytes.min(16 * 1024));
    file.take((max_bytes + 1) as u64).read_to_end(&mut buf)?;
    Ok(decode_bounded_utf8_checked(&buf, max_bytes))
}

fn read_bounded_utf8(path: &Path, max_bytes: usize) -> std::io::Result<(String, bool)> {
    let (text, truncated, _) = read_bounded_utf8_checked(path, max_bytes)?;
    Ok((text, truncated))
}

fn compute_active_branch_label<'a>(
    active_detail: Option<&'a SessionDetail>,
    shown_diff: Option<&'a WorktreeDiff>,
    fallback_cwd: Option<&Path>,
) -> Option<Cow<'a, str>> {
    let active_root = active_detail.and_then(active_session_root);
    let active_wt = active_detail
        .zip(active_root.as_deref())
        .and_then(|(d, root)| find_active_worktree_summary(d, root));

    if let Some(branch) = active_wt
        .and_then(|wt| wt.branch.as_deref())
        .filter(|b| !b.is_empty())
    {
        return Some(Cow::Borrowed(branch));
    }
    if let Some(branch) = active_detail
        .and_then(|d| d.row.branch.as_deref())
        .filter(|b| !b.is_empty())
    {
        return Some(Cow::Borrowed(branch));
    }
    if let Some(branch) = shown_diff
        .and_then(|d| d.branch.as_deref())
        .filter(|b| !b.is_empty())
    {
        return Some(Cow::Borrowed(branch));
    }
    if let Some(inferred) = active_detail
        .and_then(|d| {
            infer_worktree_branch(d.active_worktree.as_deref())
                .or_else(|| infer_worktree_branch(d.row.cwd.as_deref()))
        })
        .or_else(|| infer_worktree_branch(fallback_cwd))
    {
        return Some(Cow::Owned(inferred));
    }
    active_wt
        .map(|wt| wt.head.as_str())
        .filter(|h| !h.is_empty())
        .map(Cow::Borrowed)
}

fn project_cwd(controller: &ControllerHandle, project_id: Option<&str>) -> Option<PathBuf> {
    let pid = project_id?;
    controller
        .projects_arc()
        .iter()
        .find(|p| p.id == pid)
        .and_then(|p| p.local_path.clone())
}

fn populate_default_collapsed_groups(
    projects: &[ProjectSummary],
    collapsed_groups: &mut HashSet<String>,
    seen_groups: &mut HashSet<String>,
) {
    let (_, unpinned) = split_pinned_projects(projects);
    for node in group_project_refs_tree(&unpinned) {
        if let ProjectTreeNode::Group(group) = node
            && seen_groups.insert(group.key.clone())
            && group.total_active_count == 0
        {
            collapsed_groups.insert(group.key);
        }
    }
}

fn compute_attention_count(sessions: &[SessionRow], forge_notices: &[ForgeNotice]) -> usize {
    notification_items(sessions, forge_notices).len()
}

fn note_ids(notes: &[Note], which: impl Fn(&Note) -> bool) -> Vec<String> {
    notes
        .iter()
        .filter(|note| which(note))
        .map(|note| note.id.clone())
        .collect()
}

fn format_local_node_status(banner: &MeshBanner) -> String {
    match banner {
        MeshBanner::Opening => "Embedded desktop node · connecting".to_owned(),
        MeshBanner::Ready { .. } => "Embedded desktop node · online".to_owned(),
        MeshBanner::Unpaired => "Embedded desktop node · unpaired".to_owned(),
        MeshBanner::Failed(_) => "Embedded desktop node · offline".to_owned(),
    }
}

fn apply_mesh_settings(settings: &mut SettingsState, controller: &ControllerHandle) {
    if let Some(saved) = controller.desktop_settings() {
        settings.skills = saved
            .libraries
            .into_iter()
            .map(|(name, count)| SkillPackSummary {
                name,
                scope: "Mesh".into(),
                description: format!("{count} skills"),
            })
            .collect();
        for account in &mut settings.accounts {
            account.default_model = saved
                .models
                .get(&account.id)
                .cloned()
                .unwrap_or_else(|| "Harness default".into());
            let count = saved
                .named_accounts
                .get(&account.id)
                .copied()
                .unwrap_or_default();
            account.connected = count > 0;
            account.status_label = if count == 0 {
                "No named accounts".into()
            } else {
                format!("{count} named")
            };
        }
        settings.quantizations = saved.quantizations;
        settings.api_routing_mode = saved
            .provider_sort
            .unwrap_or_else(|| "OpenRouter default".into());
        settings.language = saved.language;
        settings.mistral = saved.mistral;
        settings.skills_sync_enabled = saved.skill_sync;
        settings.project_sync = saved.project_sync;
        settings.docker_containers = saved.docker_containers;
        settings.tool_updates = saved.tool_updates;
        settings.openrouter_zdr_only = saved.flsh_zdr.unwrap_or(false);
        settings.instructions_preview = saved.instructions;
    }
}

fn apply_voice_to_settings(settings: &mut SettingsState, voice: &VoiceState) {
    if !voice.model_label.trim().is_empty() {
        settings.voice_model_label = voice.model_label.clone();
    }
    settings.voice_model_ready = !matches!(
        voice.status,
        VoiceStatus::Unavailable(_) | VoiceStatus::Error(_)
    );
}

/// The port of a link to a server on the machine that wrote it; `None` for any other link.
fn loopback_port(url: &str) -> Option<u16> {
    let url = url::Url::parse(url).ok()?;
    let local = matches!(url.scheme(), "http" | "https")
        && match url.host()? {
            url::Host::Domain(name) => name == "localhost",
            url::Host::Ipv4(ip) => ip.is_loopback() || ip.is_unspecified(),
            url::Host::Ipv6(ip) => ip.is_loopback(),
        };

    local.then(|| url.port_or_known_default()).flatten()
}

/// `url` on this computer's `port`. A forward listens on the IPv4 loopback alone.
fn with_loopback_port(url: &str, port: u16) -> String {
    let Ok(mut parsed) = url::Url::parse(url) else {
        return url.to_owned();
    };
    let kept = matches!(parsed.host_str(), Some("localhost" | "127.0.0.1"));
    if !kept && parsed.set_host(Some("localhost")).is_err() {
        return url.to_owned();
    }
    let _ = parsed.set_port(Some(port));

    parsed.into()
}

/// What an entry of a menu on the workspace does.
type MenuAction = Rc<dyn Fn(&mut BeepWorkspace, &mut Window, &mut Context<BeepWorkspace>)>;

fn render_sidebar_reopen_button(
    palette: &BeepPalette,
    cx: &mut Context<BeepWorkspace>,
) -> AnyElement {
    let palette = *palette;
    div()
        .id("sidebar-expand-btn")
        .w(px(26.0))
        .h(px(26.0))
        .flex_shrink_0()
        .rounded(px(RADIUS_XS))
        .cursor_pointer()
        .hover(move |s| s.bg(palette.bg_hover))
        .flex()
        .items_center()
        .justify_center()
        .on_click(cx.listener(|this, _, _, cx| {
            this.toggle_sidebar(cx);
        }))
        .child(icons::sidebar_toggle(palette.muted))
        .into_any_element()
}

fn render_collapsed_sidebar_rail(
    palette: &BeepPalette,
    cx: &mut Context<BeepWorkspace>,
) -> AnyElement {
    let palette = *palette;
    let expand_btn = render_sidebar_reopen_button(&palette, cx);

    div()
        .id("beep-sidebar-collapsed-rail")
        .w(px(COLLAPSED_SIDEBAR_RAIL_PX))
        .flex_shrink_0()
        .h_full()
        .pt(px(8.0))
        .pb(px(8.0))
        .bg(palette.bg_sidebar)
        .border_r_1()
        .border_color(palette.border)
        .flex()
        .flex_col()
        .items_center()
        .child(expand_btn)
        .into_any_element()
}

fn render_macos_collapsed_sidebar_shell(
    center_pane: AnyElement,
    palette: &BeepPalette,
    cx: &mut Context<BeepWorkspace>,
) -> AnyElement {
    let palette = *palette;
    let expand_btn = render_sidebar_reopen_button(&palette, cx);

    let top_strip = div()
        .id("beep-macos-collapsed-titlebar")
        .h(px(MACOS_TITLEBAR_SPACER_PX))
        .flex_shrink_0()
        .w_full()
        .pl(px(78.0))
        .pr(px(12.0))
        .bg(palette.sheet)
        .window_control_area(WindowControlArea::Drag)
        .flex()
        .items_center()
        .child(expand_btn);

    div()
        .flex_1()
        .min_w_0()
        .h_full()
        .flex()
        .flex_col()
        .child(top_strip)
        .child(div().flex_1().min_h_0().w_full().flex().child(center_pane))
        .into_any_element()
}

fn prepend_nav_history_parent(
    history: &mut Vec<NavEntry>,
    idx: &mut usize,
    current: NavEntry,
    parent: NavEntry,
) {
    if history.is_empty() {
        history.push(parent);
        history.push(current);
    } else {
        history[0] = current;
        history.insert(0, parent);
    }
    if history.len() > MAX_NAV_HISTORY {
        history.truncate(MAX_NAV_HISTORY);
    }
    *idx = 0;
}

fn push_nav_history(history: &mut Vec<NavEntry>, idx: &mut usize, entry: NavEntry) {
    if history.is_empty() {
        history.push(entry);
        *idx = 0;
        return;
    }

    let clamped = (*idx).min(history.len() - 1);
    if history[clamped] == entry {
        *idx = clamped;
        return;
    }

    if clamped + 1 < history.len() {
        history.truncate(clamped + 1);
    }

    history.push(entry);
    if history.len() > MAX_NAV_HISTORY {
        let overflow = history.len() - MAX_NAV_HISTORY;
        history.drain(0..overflow);
    }
    *idx = history.len() - 1;
}

fn step_nav_history_back<'a>(history: &'a [NavEntry], idx: &mut usize) -> Option<&'a NavEntry> {
    if history.is_empty() {
        return None;
    }
    let clamped = (*idx).min(history.len() - 1);
    if clamped == 0 {
        *idx = 0;
        return None;
    }
    *idx = clamped - 1;
    history.get(*idx)
}

fn step_nav_history_forward<'a>(history: &'a [NavEntry], idx: &mut usize) -> Option<&'a NavEntry> {
    if history.is_empty() {
        return None;
    }
    let clamped = (*idx).min(history.len() - 1);
    if clamped + 1 >= history.len() {
        *idx = clamped;
        return None;
    }
    *idx = clamped + 1;
    history.get(*idx)
}

fn session_priority_rank(row: &SessionRow) -> u8 {
    if row.status == RowStatus::NeedsYou {
        0
    } else if row.is_running || row.status == RowStatus::Working {
        1
    } else if row.status == RowStatus::Failed {
        2
    } else if row.status == RowStatus::Unread {
        3
    } else {
        4
    }
}

fn ordered_active_sessions(sessions: &[SessionRow]) -> Vec<&SessionRow> {
    let mut ordered: Vec<&SessionRow> = sessions
        .iter()
        .filter(|row| is_open_conversation(row))
        .collect();
    ordered.sort_by(|left, right| {
        session_priority_rank(left)
            .cmp(&session_priority_rank(right))
            .then_with(|| right.updated_ms.cmp(&left.updated_ms))
            .then_with(|| left.id.cmp(&right.id))
    });
    ordered
}

fn ordered_project_sessions<'a>(
    sessions: &'a [SessionRow],
    project_id: &str,
) -> Vec<&'a SessionRow> {
    let mut ordered: Vec<&SessionRow> = sessions
        .iter()
        .filter(|row| row.project_id.as_deref() == Some(project_id) && is_open_conversation(row))
        .collect();
    ordered.sort_by(|left, right| {
        session_priority_rank(left)
            .cmp(&session_priority_rank(right))
            .then_with(|| right.updated_ms.cmp(&left.updated_ms))
            .then_with(|| left.id.cmp(&right.id))
    });
    ordered
}

fn cycle_session_pair(
    ordered: &[&SessionRow],
    current: Option<(&str, &str)>,
    forward: bool,
) -> Option<(String, String)> {
    if ordered.is_empty() {
        return None;
    }

    let target_idx = match current.and_then(|(m, s)| {
        ordered
            .iter()
            .position(|row| row.machine_id == m && row.id == s)
    }) {
        Some(idx) if forward => (idx + 1) % ordered.len(),
        Some(idx) => (idx + ordered.len() - 1) % ordered.len(),
        None if forward => 0,
        None => ordered.len() - 1,
    };

    let row = ordered[target_idx];
    Some((row.machine_id.clone(), row.id.clone()))
}

fn cycle_right_dock_tab(
    current: RightDockMode,
    preview_origin: RightDockMode,
    forward: bool,
) -> RightDockMode {
    let effective = if current.is_preview() {
        preview_origin
    } else {
        current
    };

    match DOCK_CYCLE_TABS.iter().position(|tab| *tab == effective) {
        Some(idx) if forward => DOCK_CYCLE_TABS[(idx + 1) % DOCK_CYCLE_TABS.len()],
        Some(idx) => DOCK_CYCLE_TABS[(idx + DOCK_CYCLE_TABS.len() - 1) % DOCK_CYCLE_TABS.len()],
        None if forward => DOCK_CYCLE_TABS[0],
        None => DOCK_CYCLE_TABS[DOCK_CYCLE_TABS.len() - 1],
    }
}

fn is_deny_keyword(text: &str) -> bool {
    let lower = text.trim().to_ascii_lowercase();
    lower.starts_with("deny")
        || lower.starts_with("decline")
        || lower.starts_with("reject")
        || lower.starts_with("cancel")
        || lower == "no"
}

fn is_allow_keyword(text: &str) -> bool {
    let lower = text.trim().to_ascii_lowercase();
    (lower.starts_with("allow")
        || lower.starts_with("approve")
        || lower.starts_with("accept")
        || lower == "yes")
        && !is_deny_keyword(&lower)
}

fn pick_approve_answer(question: &PendingQuestion) -> String {
    if let Some(opt) = question.options.iter().find(|opt| {
        is_allow_keyword(&opt.id)
            || is_allow_keyword(&opt.label)
            || opt.description.as_deref().is_some_and(is_allow_keyword)
    }) {
        return opt.id.clone();
    }

    if let Some(opt) = question
        .options
        .iter()
        .find(|opt| !is_deny_keyword(&opt.id) && !is_deny_keyword(&opt.label))
    {
        return opt.id.clone();
    }

    question
        .options
        .first()
        .map(|opt| opt.id.clone())
        .unwrap_or_else(|| "Allow".to_owned())
}

fn pick_deny_answer(question: &PendingQuestion) -> String {
    if let Some(opt) = question.options.iter().find(|opt| {
        is_deny_keyword(&opt.id)
            || is_deny_keyword(&opt.label)
            || opt.description.as_deref().is_some_and(is_deny_keyword)
    }) {
        return opt.id.clone();
    }

    "Decline".to_owned()
}

fn clamp_ui_zoom(zoom: f32) -> f32 {
    if !zoom.is_finite() {
        return UI_ZOOM_DEFAULT;
    }
    zoom.clamp(UI_ZOOM_MIN, UI_ZOOM_MAX)
}

fn step_ui_zoom(current: f32, delta: f32) -> f32 {
    let raw = current + delta;
    let rounded = (raw * 100.0).round() / 100.0;
    clamp_ui_zoom(rounded)
}

const fn toggle_right_dock_zoom(dock_open: bool, currently_zoomed: bool) -> (bool, bool) {
    if !dock_open {
        (true, true)
    } else {
        (false, !currently_zoomed)
    }
}

fn resolve_visual_dock_tab(
    top_tabs: &[DockTabKind],
    bottom_tabs: &[DockTabKind],
    slot_idx: usize,
) -> Option<(DockSlot, DockTabKind)> {
    if let Some(&tab) = top_tabs.get(slot_idx) {
        return Some((DockSlot::Top, tab));
    }
    let bottom_idx = slot_idx.checked_sub(top_tabs.len())?;
    bottom_tabs
        .get(bottom_idx)
        .copied()
        .map(|tab| (DockSlot::Bottom, tab))
}

const fn dock_tab_shortcut_label(visual_slot_idx: usize, is_macos: bool) -> Option<&'static str> {
    match (visual_slot_idx, is_macos) {
        (0, true) => Some("⌘2"),
        (1, true) => Some("⌘3"),
        (2, true) => Some("⌘4"),
        (3, true) => Some("⌘5"),
        (4, true) => Some("⌘6"),
        (5, true) => Some("⌘7"),
        (6, true) => Some("⌘8"),
        (7, true) => Some("⌘9"),
        (0, false) => Some("^2"),
        (1, false) => Some("^3"),
        (2, false) => Some("^4"),
        (3, false) => Some("^5"),
        (4, false) => Some("^6"),
        (5, false) => Some("^7"),
        (6, false) => Some("^8"),
        (7, false) => Some("^9"),
        _ => None,
    }
}

fn visible_transcript_entries(
    entries: &[ChatEntry],
    show_all_entries: bool,
) -> (&[ChatEntry], usize) {
    let hidden_count = if show_all_entries || entries.len() <= MAX_INITIAL_VISIBLE_ENTRIES {
        0
    } else {
        entries.len() - MAX_INITIAL_VISIBLE_ENTRIES
    };
    (&entries[hidden_count..], hidden_count)
}

fn find_matching_visible_entry_indices(
    entries: &[ChatEntry],
    show_all_entries: bool,
    query: &str,
) -> Vec<usize> {
    let trimmed = query.trim();
    if trimmed.is_empty() {
        return Vec::new();
    }
    let (visible, hidden_count) = visible_transcript_entries(entries, show_all_entries);
    let item_offset = usize::from(hidden_count > 0);
    visible
        .iter()
        .enumerate()
        .filter_map(|(idx, entry)| {
            chat_entry_matches_query(entry, trimmed).then_some(item_offset + idx)
        })
        .collect()
}

const fn step_chat_find_match(
    current_idx: usize,
    total_matches: usize,
    forward: bool,
) -> Option<usize> {
    if total_matches == 0 {
        return None;
    }
    let clamped = current_idx % total_matches;
    Some(if forward {
        (clamped + 1) % total_matches
    } else {
        (clamped + total_matches - 1) % total_matches
    })
}

fn format_chat_find_counter(query: &str, match_idx: usize, total_matches: usize) -> String {
    if query.trim().is_empty() {
        String::new()
    } else if total_matches == 0 {
        "0 matches".to_owned()
    } else {
        format!("{} / {total_matches}", (match_idx % total_matches) + 1)
    }
}

fn next_all_tool_fold_state(
    current_gen: u64,
    current_state: Option<(u64, ToolFoldOverride)>,
) -> (u64, ToolFoldOverride) {
    let next_gen = current_gen.wrapping_add(1).max(1);
    let next_mode = match current_state.map(|(_, mode)| mode) {
        Some(ToolFoldOverride::ExpandAll) => ToolFoldOverride::CollapseAll,
        _ => ToolFoldOverride::ExpandAll,
    };
    (next_gen, next_mode)
}

fn resolve_session_project<'a>(
    projects: &'a [ProjectSummary],
    open_session: Option<&SessionDetail>,
    selected_session_id: Option<&str>,
    fallback_project_id: Option<&str>,
    new_session_mode: bool,
) -> Option<&'a ProjectSummary> {
    if !new_session_mode
        && let Some(detail) =
            open_session.filter(|d| selected_session_id.is_none_or(|sid| d.row.id == sid))
    {
        if let Some(pid) = detail.row.project_id.as_deref().filter(|s| !s.is_empty())
            && let Some(proj) = projects.iter().find(|p| p.id == pid)
        {
            return Some(proj);
        }
        if let Some(pname) = detail
            .row
            .project_name
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            && let Some(proj) = projects.iter().find(|p| p.name.eq_ignore_ascii_case(pname))
        {
            return Some(proj);
        }
        let active_root = active_session_root(detail);
        let checkout_root = active_root.as_deref().and_then(strip_trailing_worktree_dir);
        if let Some(proj) = projects.iter().find(|p| {
            p.local_path.as_deref().is_some_and(|lp| {
                active_root
                    .as_deref()
                    .is_some_and(|cr| paths_match_ui(lp, cr) || cr.starts_with(lp))
                    || checkout_root
                        .as_deref()
                        .is_some_and(|co| paths_match_ui(lp, co))
            })
        }) {
            return Some(proj);
        }
        if detail.row.project_id.is_none()
            && detail.row.project_name.is_none()
            && detail.row.cwd.is_none()
            && let Some(pid) = fallback_project_id.filter(|s| !s.is_empty())
        {
            return projects.iter().find(|p| p.id == pid);
        }
        return None;
    }

    let pid = fallback_project_id.filter(|s| !s.is_empty())?;
    projects.iter().find(|p| p.id == pid)
}

fn clamp_sidebar_width(width_px: f32) -> f32 {
    width_px.clamp(SIDEBAR_MIN_WIDTH_PX, SIDEBAR_MAX_WIDTH_PX)
}

fn clamp_right_dock_width(width_px: f32, window_width_px: f32) -> f32 {
    let max_width = (window_width_px - RIGHT_DOCK_CENTER_RESERVE_PX).max(RIGHT_DOCK_MIN_WIDTH_PX);
    width_px.clamp(RIGHT_DOCK_MIN_WIDTH_PX, max_width)
}

fn clamp_right_bottom_height(height_px: f32, window_height_px: f32) -> f32 {
    let max_height =
        (window_height_px - RIGHT_BOTTOM_TOP_RESERVE_PX).max(RIGHT_BOTTOM_MIN_HEIGHT_PX);
    height_px.clamp(RIGHT_BOTTOM_MIN_HEIGHT_PX, max_height)
}

const fn default_pane_size(axis: ResizeAxis) -> f32 {
    match axis {
        ResizeAxis::Sidebar => SIDEBAR_WIDTH_PX,
        ResizeAxis::RightDock => RIGHT_DOCK_WIDTH_PX,
        ResizeAxis::ArtifactList => 148.,
        ResizeAxis::BelowSplit | ResizeAxis::RightBottomSplit => DEFAULT_RIGHT_BOTTOM_HEIGHT_PX,
    }
}

fn compute_resized_pane_size(
    resize: ActivePaneResize,
    mouse_x: f32,
    mouse_y: f32,
    window_width_px: f32,
    window_height_px: f32,
) -> f32 {
    match resize.axis {
        ResizeAxis::Sidebar => clamp_sidebar_width(resize.start_size + (mouse_x - resize.start_x)),
        ResizeAxis::RightDock => {
            let raw = resize.start_size - (mouse_x - resize.start_x);
            if window_width_px > 1.0 {
                clamp_right_dock_width(raw, window_width_px)
            } else {
                raw.max(RIGHT_DOCK_MIN_WIDTH_PX)
            }
        }
        ResizeAxis::ArtifactList => (resize.start_size + mouse_y - resize.start_y)
            .clamp(48., (window_height_px * 0.65).max(48.)),
        ResizeAxis::BelowSplit | ResizeAxis::RightBottomSplit => {
            let raw = resize.start_size - (mouse_y - resize.start_y);
            if window_height_px > 1.0 {
                clamp_right_bottom_height(raw, window_height_px)
            } else {
                raw.max(RIGHT_BOTTOM_MIN_HEIGHT_PX)
            }
        }
    }
}

fn sanitize_dock_tab_lists(
    raw_top: Vec<DockTabKind>,
    raw_bottom: Vec<DockTabKind>,
) -> (Vec<DockTabKind>, Vec<DockTabKind>) {
    let mut seen = HashSet::new();
    let mut top = Vec::new();
    let mut bottom = Vec::new();

    for tab in raw_top {
        if seen.insert(tab) {
            top.push(tab);
        }
    }
    for tab in raw_bottom {
        if seen.insert(tab) {
            bottom.push(tab);
        }
    }

    for core in DockTabKind::DEFAULT_TOP {
        if seen.insert(core) {
            top.push(core);
        }
    }

    if top.is_empty() {
        if !bottom.is_empty() {
            top.push(bottom.remove(0));
        } else {
            top.extend(DockTabKind::DEFAULT_TOP);
        }
    }

    (top, bottom)
}

#[allow(clippy::too_many_arguments)]
fn apply_dock_tab_drop(
    top_tabs: &mut Vec<DockTabKind>,
    bottom_tabs: &mut Vec<DockTabKind>,
    top_mode: &mut RightDockMode,
    bottom_mode: &mut Option<RightDockMode>,
    preview_origin: RightDockMode,
    drag: DraggedDockTab,
    target_slot: DockSlot,
    before_tab: Option<DockTabKind>,
) -> bool {
    let tab = drag.tab;
    let target_mode = tab.to_dock_mode();

    if drag.from == target_slot {
        let list = match target_slot {
            DockSlot::Below => return false,
            DockSlot::Top => &mut *top_tabs,
            DockSlot::Bottom => &mut *bottom_tabs,
        };
        if before_tab == Some(tab) {
            match target_slot {
                DockSlot::Below => return false,
                DockSlot::Top => *top_mode = target_mode,
                DockSlot::Bottom => *bottom_mode = Some(target_mode),
            }
            return false;
        }
        let orig_idx = list.iter().position(|t| *t == tab);
        let target_orig_idx = before_tab.and_then(|bt| list.iter().position(|t| *t == bt));
        let prev_order = list.clone();

        list.retain(|t| *t != tab);
        match before_tab.and_then(|bt| list.iter().position(|t| *t == bt)) {
            Some(insert_at) => {
                let adjusted = match (orig_idx, target_orig_idx) {
                    (Some(from_i), Some(to_i)) if from_i + 1 == to_i => {
                        (insert_at + 1).min(list.len())
                    }
                    _ => insert_at,
                };
                list.insert(adjusted, tab);
            }
            None => list.push(tab),
        }

        match target_slot {
            DockSlot::Below => return false,
            DockSlot::Top => *top_mode = target_mode,
            DockSlot::Bottom => *bottom_mode = Some(target_mode),
        }
        return *list != prev_order;
    }

    match target_slot {
        DockSlot::Below => false,
        DockSlot::Bottom => {
            if top_tabs.contains(&tab) && top_tabs.len() <= 1 {
                return false;
            }
            top_tabs.retain(|t| *t != tab);
            bottom_tabs.retain(|t| *t != tab);
            match before_tab.and_then(|bt| bottom_tabs.iter().position(|t| *t == bt)) {
                Some(idx) => bottom_tabs.insert(idx, tab),
                None => bottom_tabs.push(tab),
            }
            *bottom_mode = Some(target_mode);

            let top_showing_moved =
                DockTabKind::from_dock_mode(*top_mode, preview_origin) == Some(tab);
            if top_showing_moved || *top_mode == RightDockMode::Closed {
                *top_mode = top_tabs
                    .first()
                    .map_or(RightDockMode::Closed, |t| t.to_dock_mode());
            }
            true
        }
        DockSlot::Top => {
            bottom_tabs.retain(|t| *t != tab);
            top_tabs.retain(|t| *t != tab);
            match before_tab.and_then(|bt| top_tabs.iter().position(|t| *t == bt)) {
                Some(idx) => top_tabs.insert(idx, tab),
                None => top_tabs.push(tab),
            }
            *top_mode = target_mode;

            if bottom_tabs.is_empty() {
                *bottom_mode = None;
            } else {
                let still_valid = bottom_mode
                    .and_then(|m| DockTabKind::from_dock_mode(m, preview_origin))
                    .is_some_and(|bt| bottom_tabs.contains(&bt) && bt != tab);
                if !still_valid {
                    *bottom_mode = Some(bottom_tabs[0].to_dock_mode());
                }
            }
            true
        }
    }
}

fn split_tab_to_bottom_slot(
    top_tabs: &mut Vec<DockTabKind>,
    bottom_tabs: &mut Vec<DockTabKind>,
    top_mode: &mut RightDockMode,
    bottom_mode: &mut Option<RightDockMode>,
    preview_origin: RightDockMode,
) -> bool {
    if top_tabs.len() <= 1 {
        return false;
    }
    let candidate = DockTabKind::from_dock_mode(*top_mode, preview_origin)
        .filter(|t| top_tabs.contains(t))
        .or_else(|| top_tabs.last().copied());
    let Some(tab) = candidate else {
        return false;
    };
    apply_dock_tab_drop(
        top_tabs,
        bottom_tabs,
        top_mode,
        bottom_mode,
        preview_origin,
        DraggedDockTab {
            tab,
            from: DockSlot::Top,
        },
        DockSlot::Bottom,
        None,
    )
}

fn merge_bottom_slot_into_top(
    top_tabs: &mut Vec<DockTabKind>,
    bottom_tabs: &mut Vec<DockTabKind>,
    top_mode: &mut RightDockMode,
    bottom_mode: &mut Option<RightDockMode>,
    activate_bottom: bool,
) -> bool {
    if bottom_tabs.is_empty() && bottom_mode.is_none() {
        return false;
    }
    let active_bottom = *bottom_mode;
    for tab in bottom_tabs.drain(..) {
        if !top_tabs.contains(&tab) {
            top_tabs.push(tab);
        }
    }
    *bottom_mode = None;
    if activate_bottom
        && let Some(bm) = active_bottom
        && bm != RightDockMode::Closed
    {
        *top_mode = bm;
    } else if *top_mode == RightDockMode::Closed
        && let Some(first) = top_tabs.first()
    {
        *top_mode = first.to_dock_mode();
    }
    true
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;
    use std::path::{Path, PathBuf};
    use std::sync::Arc;

    use beep_controller::{
        AppController, AppEvent, AppPaths, ChatEntry, ChatEntryKind, NullSink, PendingQuestion,
        ProjectSummary, QuestionOption, RowStatus, SessionDetail, SessionRow, TranscriptLoad,
        WorktreeSummary,
    };
    use gpui_kit::{
        Focusable as _, Modifiers, MouseButton, MouseDownEvent, TestAppContext, point, px,
    };
    use tokio::sync::mpsc;

    use crate::home_view::HomeTab;
    use crate::projects_view::ProjectTab;
    use crate::settings_view::SettingsSection;
    use crate::theme::apply_beep_theme;
    use crate::top_bar_popovers::TopBarPopover;

    use super::{
        ActivePaneResize, BeepWorkspace, DEFAULT_RIGHT_BOTTOM_HEIGHT_PX, DockSlot, DockTabKind,
        DraggedDockTab, KEPT_SESSION_TABS, MAX_NAV_HISTORY, MainScreen, NavEntry,
        RIGHT_DOCK_WIDTH_PX, ResizeAxis, RightDockMode, SIDEBAR_WIDTH_PX, SavedDockLayout,
        SavedSessionTabs, SavedTab, UI_ZOOM_DEFAULT, UI_ZOOM_MAX, UI_ZOOM_MIN, UI_ZOOM_STEP,
        active_session_root, apply_dock_tab_drop, clamp_right_bottom_height,
        clamp_right_dock_width, clamp_sidebar_width, clamp_ui_zoom, compute_resized_pane_size,
        cycle_right_dock_tab, cycle_session_pair, default_pane_size, dock_tab_shortcut_label,
        extract_session_artifacts, find_active_worktree_summary,
        find_matching_visible_entry_indices, format_chat_find_counter, loopback_port,
        merge_bottom_slot_into_top, ordered_active_sessions, ordered_project_sessions,
        pick_approve_answer, pick_deny_answer, populate_default_collapsed_groups, push_nav_history,
        resolve_session_project, resolve_session_relative_path, resolve_visual_dock_tab,
        session_diff_root, split_tab_to_bottom_slot, step_chat_find_match, step_nav_history_back,
        step_nav_history_forward, step_ui_zoom, strip_artifact_anchor, toggle_right_dock_zoom,
        with_loopback_port,
    };

    #[test]
    fn strips_line_and_fragment_anchors_from_file_links() {
        assert_eq!(
            strip_artifact_anchor("docs/spec.pdf#page=2"),
            "docs/spec.pdf"
        );
        assert_eq!(strip_artifact_anchor("src/main.rs:42"), "src/main.rs");
        assert_eq!(strip_artifact_anchor("models/part.stl"), "models/part.stl");
    }

    #[test]
    fn navigation_and_dock_defaults_are_home_and_closed() {
        assert_eq!(MainScreen::default(), MainScreen::Home);
        assert_eq!(RightDockMode::default(), RightDockMode::Closed);
        assert_eq!(RightDockMode::Changes, RightDockMode::Diff);
        assert!(!RightDockMode::Files.is_preview());
        assert!(!RightDockMode::Artifacts.is_preview());
        assert!(!RightDockMode::Subagents.is_preview());
        assert!(!RightDockMode::Devices.is_preview());
        assert!(RightDockMode::PdfPreview.is_preview());
        assert!(RightDockMode::FilePreview.is_preview());
    }

    #[test]
    fn extracts_unique_artifacts_from_session_transcript_entries() {
        let detail = SessionDetail {
            context_usage: None,
            tokens: 0,
            spent_micros: None,
            row: SessionRow {
                is_idle: false,
                manager: false,
                id: "s-parent".into(),
                machine_id: "m1".into(),
                machine_name: "build-box".into(),
                project_id: Some("p1".into()),
                project_name: Some("acme/widget".into()),
                parent_id: None,
                title: "Generate report".into(),
                agent: "claude".into(),
                model: Some("claude-sonnet-4-6".into()),
                status: RowStatus::Idle,
                doing: None,
                updated_label: "now".into(),
                updated_ms: 100,
                changed_files: 1,
                cwd: None,
                branch: Some("native-gpui".into()),
                last_message_preview: None,
                last_command: None,
                is_running: false,
            },
            entries: vec![
                ChatEntry {
                    id: "e1".into(),
                    kind: ChatEntryKind::User,
                    markdown: "Render architecture diagram".into(),
                    timestamp_label: Some("12:01".into()),
                },
                ChatEntry {
                    id: "e2".into(),
                    kind: ChatEntryKind::Assistant {
                        agent: "claude".into(),
                        model: None,
                        tools: Vec::new(),
                    },
                    markdown: "Saved [diagram](artifacts/arch.svg) and `out/spec.pdf`.".into(),
                    timestamp_label: Some("12:02".into()),
                },
            ],
            todos: Vec::new(),
            load: TranscriptLoad::Loaded,
            can_reply: true,
            pending_question: None,
            queued_messages: Vec::new(),
            worktrees: Vec::new(),
            active_worktree: None,
            manual_worktree: false,
        };

        let items = extract_session_artifacts(Some(&detail), Some(Path::new("/srv/project")));
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].display_name, "arch.svg");
        assert_eq!(items[0].turn_number, 2);
        assert_eq!(items[1].display_name, "spec.pdf");
    }

    #[test]
    fn folds_idle_groups_by_default() {
        let projects = vec![
            ProjectSummary {
                last_activity_ms: 0,
                primary_machine_name: None,
                synced: false,
                id: "p1".into(),
                name: "active-org/api".into(),
                local_path: None,
                group: None,
                active_count: 1,
                needs_you_count: 1,
                pinned: false,
                color_index: 0,
                machine_count: 1,
                display_name: None,
                url: None,
                harnesses: None,
            },
            ProjectSummary {
                last_activity_ms: 0,
                primary_machine_name: None,
                synced: false,
                id: "p2".into(),
                name: "idle-org/docs".into(),
                local_path: None,
                group: None,
                active_count: 0,
                needs_you_count: 0,
                pinned: false,
                color_index: 1,
                machine_count: 1,
                display_name: None,
                url: None,
                harnesses: None,
            },
        ];

        let mut collapsed = HashSet::new();
        let mut seen = HashSet::new();
        populate_default_collapsed_groups(&projects, &mut collapsed, &mut seen);
        assert!(!collapsed.contains("active-org"));
        assert!(collapsed.contains("idle-org"));

        // User expands `idle-org`; subsequent project refresh preserves user choice.
        collapsed.remove("idle-org");
        populate_default_collapsed_groups(&projects, &mut collapsed, &mut seen);
        assert!(!collapsed.contains("idle-org"));
    }

    #[test]
    fn nav_history_steps_back_forward_truncates_branches_and_caps_at_fifty() {
        let mut history = vec![NavEntry::Home(HomeTab::Board)];
        let mut idx = 0usize;

        // Consecutive duplicate entries are ignored.
        push_nav_history(&mut history, &mut idx, NavEntry::Home(HomeTab::Board));
        assert_eq!(history.len(), 1);
        assert_eq!(idx, 0);
        assert_eq!(step_nav_history_back(&history, &mut idx), None);

        let proj = NavEntry::Projects {
            project_id: Some("p1".into()),
            tab: ProjectTab::Overview,
        };
        let sess = NavEntry::Session {
            machine_id: "m1".into(),
            session_id: "s1".into(),
        };
        let settings = NavEntry::Settings(SettingsSection::General);

        push_nav_history(&mut history, &mut idx, proj.clone());
        push_nav_history(&mut history, &mut idx, sess.clone());
        push_nav_history(&mut history, &mut idx, settings.clone());
        assert_eq!(history.len(), 4);
        assert_eq!(idx, 3);

        assert_eq!(step_nav_history_back(&history, &mut idx), Some(&sess));
        assert_eq!(step_nav_history_back(&history, &mut idx), Some(&proj));
        assert_eq!(step_nav_history_forward(&history, &mut idx), Some(&sess));
        assert_eq!(idx, 2);

        // Navigating to a new screen after stepping back truncates forward entries.
        push_nav_history(&mut history, &mut idx, NavEntry::Timeline);
        assert_eq!(history.len(), 4);
        assert_eq!(history[3], NavEntry::Timeline);
        assert_eq!(step_nav_history_forward(&history, &mut idx), None);

        // Exceeding MAX_NAV_HISTORY evicts the oldest entries and stays capped at 50.
        for n in 0..60 {
            push_nav_history(
                &mut history,
                &mut idx,
                NavEntry::Session {
                    machine_id: "m1".into(),
                    session_id: format!("s-cap-{n}"),
                },
            );
        }
        assert_eq!(history.len(), MAX_NAV_HISTORY);
        assert_eq!(idx, MAX_NAV_HISTORY - 1);
        assert_eq!(
            history[0],
            NavEntry::Session {
                machine_id: "m1".into(),
                session_id: "s-cap-10".into(),
            }
        );
    }

    #[test]
    fn cycles_active_and_project_sessions_and_right_dock_tabs() {
        let make_row =
            |id: &str, project_id: &str, status: RowStatus, running: bool, ms: i64| SessionRow {
                is_idle: status == RowStatus::Idle,
                manager: false,
                id: id.into(),
                machine_id: "m1".into(),
                machine_name: "build-box".into(),
                project_id: Some(project_id.into()),
                project_name: Some("acme/app".into()),
                parent_id: None,
                title: id.into(),
                agent: "claude".into(),
                model: None,
                status,
                doing: None,
                updated_label: "now".into(),
                updated_ms: ms,
                changed_files: 0,
                cwd: None,
                branch: None,
                last_message_preview: None,
                last_command: None,
                is_running: running,
            };

        let sessions = vec![
            make_row("s-idle-new", "p1", RowStatus::Idle, false, 500),
            make_row("s-running", "p2", RowStatus::Working, true, 200),
            make_row("s-needs-you", "p1", RowStatus::NeedsYou, false, 100),
            make_row("s-idle-old", "p1", RowStatus::Idle, false, 50),
            SessionRow {
                is_idle: false,
                ..make_row("s-ended", "p1", RowStatus::Idle, false, 500)
            },
        ];

        let active = ordered_active_sessions(&sessions);
        let ids: Vec<&str> = active.iter().map(|r| r.id.as_str()).collect();
        assert_eq!(
            ids,
            vec!["s-needs-you", "s-running", "s-idle-new", "s-idle-old"]
        );

        assert_eq!(
            cycle_session_pair(&active, Some(("m1", "s-needs-you")), true),
            Some(("m1".into(), "s-running".into()))
        );
        assert_eq!(
            cycle_session_pair(&active, Some(("m1", "s-needs-you")), false),
            Some(("m1".into(), "s-idle-old".into()))
        );

        let p1_sessions = ordered_project_sessions(&sessions, "p1");
        let p1_ids: Vec<&str> = p1_sessions.iter().map(|r| r.id.as_str()).collect();
        assert_eq!(p1_ids, vec!["s-needs-you", "s-idle-new", "s-idle-old"]);

        assert_eq!(
            cycle_right_dock_tab(RightDockMode::Files, RightDockMode::Files, true),
            RightDockMode::Diff
        );
        assert_eq!(
            cycle_right_dock_tab(RightDockMode::Files, RightDockMode::Files, false),
            RightDockMode::Terminal
        );
        assert_eq!(
            cycle_right_dock_tab(RightDockMode::PdfPreview, RightDockMode::Artifacts, true),
            RightDockMode::Subagents
        );
    }

    #[test]
    fn picks_allow_and_deny_answers_from_pending_questions() {
        let question = PendingQuestion {
            id: "q1".into(),
            text: "Run cargo test?".into(),
            detail: None,
            options: vec![
                QuestionOption {
                    id: "reject_once".into(),
                    label: "Reject".into(),
                    description: Some("Decline this action".into()),
                },
                QuestionOption {
                    id: "allow_once".into(),
                    label: "Allow once".into(),
                    description: Some("Allow this action once".into()),
                },
            ],
            allow_free_text: true,
        };

        assert_eq!(pick_approve_answer(&question), "allow_once");
        assert_eq!(pick_deny_answer(&question), "reject_once");

        let free_text_only = PendingQuestion {
            id: "q2".into(),
            text: "Confirm?".into(),
            detail: None,
            options: Vec::new(),
            allow_free_text: true,
        };
        assert_eq!(pick_approve_answer(&free_text_only), "Allow");
        assert_eq!(pick_deny_answer(&free_text_only), "Decline");
    }

    #[test]
    fn resolves_active_worktree_roots_and_avoids_double_worktree_prefixes() {
        let cwd = Path::new("/srv/project");
        let wt_path = PathBuf::from("/srv/project/.worktrees/native-gpui");
        let detail = SessionDetail {
            context_usage: None,
            tokens: 0,
            spent_micros: None,
            row: SessionRow {
                is_idle: false,
                manager: false,
                id: "s1".into(),
                machine_id: "m1".into(),
                machine_name: "build-box".into(),
                project_id: Some("p1".into()),
                project_name: Some("acme/widget".into()),
                parent_id: None,
                title: "Wire worktrees".into(),
                agent: "agy".into(),
                model: None,
                status: RowStatus::Working,
                doing: None,
                updated_label: "now".into(),
                updated_ms: 100,
                changed_files: 2,
                cwd: Some(cwd.to_path_buf()),
                branch: Some("main".into()),
                last_message_preview: None,
                last_command: None,
                is_running: true,
            },
            entries: Vec::new(),
            todos: Vec::new(),
            load: TranscriptLoad::Loaded,
            can_reply: true,
            pending_question: None,
            queued_messages: Vec::new(),
            worktrees: vec![
                WorktreeSummary {
                    path: cwd.to_path_buf(),
                    branch: Some("main".into()),
                    head: "1111111".into(),
                    own: true,
                    created: false,
                },
                WorktreeSummary {
                    path: wt_path.clone(),
                    branch: Some("native-gpui".into()),
                    head: "2222222".into(),
                    own: false,
                    created: true,
                },
            ],
            active_worktree: Some(wt_path.clone()),
            manual_worktree: false,
        };

        assert_eq!(active_session_root(&detail), Some(wt_path.clone()));
        assert_eq!(
            find_active_worktree_summary(&detail, &wt_path).and_then(|wt| wt.branch.as_deref()),
            Some("native-gpui")
        );

        assert_eq!(
            resolve_session_relative_path(
                Path::new("apps/gpui/src/file_tree.rs"),
                Some(&wt_path),
                Some(cwd),
            ),
            PathBuf::from("/srv/project/.worktrees/native-gpui/apps/gpui/src/file_tree.rs")
        );
        assert_eq!(
            resolve_session_relative_path(
                Path::new(".worktrees/native-gpui/apps/gpui/src/file_tree.rs"),
                Some(&wt_path),
                Some(cwd),
            ),
            PathBuf::from("/srv/project/.worktrees/native-gpui/apps/gpui/src/file_tree.rs")
        );
        assert_eq!(
            resolve_session_relative_path(
                Path::new(".worktrees/native-gpui/apps/gpui/src/file_tree.rs"),
                Some(&wt_path),
                Some(&wt_path),
            ),
            PathBuf::from("/srv/project/.worktrees/native-gpui/apps/gpui/src/file_tree.rs")
        );
        assert_eq!(session_diff_root(&detail), Some(cwd.to_path_buf()));
    }

    #[test]
    fn reorders_tabs_within_top_dock_slot() {
        let mut top_tabs = DockTabKind::DEFAULT_TOP.to_vec();
        let mut bottom_tabs = Vec::new();
        let mut top_mode = RightDockMode::Files;
        let mut bottom_mode = None;

        // Drag Changes before Files in Top slot.
        let changed = apply_dock_tab_drop(
            &mut top_tabs,
            &mut bottom_tabs,
            &mut top_mode,
            &mut bottom_mode,
            RightDockMode::Files,
            DraggedDockTab {
                tab: DockTabKind::Changes,
                from: DockSlot::Top,
            },
            DockSlot::Top,
            Some(DockTabKind::Files),
        );
        assert!(changed);
        assert_eq!(
            top_tabs,
            vec![
                DockTabKind::Changes,
                DockTabKind::Files,
                DockTabKind::Artifacts,
                DockTabKind::Agents,
            ]
        );
        assert_eq!(top_mode, RightDockMode::Diff);
        assert_eq!(bottom_mode, None);

        // Dropping onto empty tab-bar space appends the dragged tab at the end.
        let appended = apply_dock_tab_drop(
            &mut top_tabs,
            &mut bottom_tabs,
            &mut top_mode,
            &mut bottom_mode,
            RightDockMode::Files,
            DraggedDockTab {
                tab: DockTabKind::Changes,
                from: DockSlot::Top,
            },
            DockSlot::Top,
            None,
        );
        assert!(appended);
        assert_eq!(
            top_tabs,
            vec![
                DockTabKind::Files,
                DockTabKind::Artifacts,
                DockTabKind::Agents,
                DockTabKind::Changes,
            ]
        );

        // Dropping a tab onto itself preserves order.
        let noop = apply_dock_tab_drop(
            &mut top_tabs,
            &mut bottom_tabs,
            &mut top_mode,
            &mut bottom_mode,
            RightDockMode::Files,
            DraggedDockTab {
                tab: DockTabKind::Files,
                from: DockSlot::Top,
            },
            DockSlot::Top,
            Some(DockTabKind::Files),
        );
        assert!(!noop);
        assert_eq!(top_mode, RightDockMode::Files);
    }

    #[test]
    fn desktop_preferences_round_trip_and_require_opt_in_for_voice() {
        let dir = tempfile::tempdir().expect("preferences test directory");
        let prefs = super::DesktopPreferences::load(dir.path());
        assert!(!prefs.push_to_talk);
        let next = super::DesktopPreferences {
            push_to_talk: true,
            skin: crate::theme::Skin::Linear,
            hide_sidebar_in_chats: false,
            window_restoration: false,
            dark: false,
            notifications: false,
            forge_notifications: false,
            node_auto_update: Some(false),
            developer: Some(true),
            panel: super::PanelDock::Bottom,
            save_folder: None,
            use_computer: Some(true),
        };
        next.save(dir.path()).expect("write preferences");
        assert_eq!(super::DesktopPreferences::load(dir.path()), next);
    }

    #[test]
    fn a_window_saves_only_the_preferences_it_changed() {
        let dir = tempfile::tempdir().expect("tempdir");
        let first = super::DesktopPreferences {
            node_auto_update: Some(true),
            developer: Some(false),
            ..Default::default()
        };
        first.save(dir.path()).expect("write preferences");

        // One window turns updates off; another, which still shows them on, picks a theme.
        let off = super::DesktopPreferences {
            node_auto_update: Some(false),
            ..first.clone()
        };
        off.save_over(&first, dir.path()).expect("saved");
        let light = super::DesktopPreferences {
            dark: false,
            ..first.clone()
        };
        let saved = light.save_over(&first, dir.path()).expect("saved");

        assert_eq!(saved.node_auto_update, Some(false));
        assert!(!saved.dark);
        assert_eq!(super::DesktopPreferences::load(dir.path()), saved);
    }

    #[test]
    fn keeps_the_update_settings_of_the_desktop_app_before_this_one() {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::write(
            dir.path().join("state.json"),
            r#"{"node_auto_update":false,"developer":true}"#,
        )
        .expect("write state");

        let prefs = super::DesktopPreferences::load(dir.path());

        assert_eq!(prefs.node_auto_update, Some(false));
        assert_eq!(prefs.developer, Some(true));
    }

    #[test]
    fn splits_tabs_to_bottom_dock_collapses_on_return_and_persists_layout() {
        let mut top_tabs = DockTabKind::DEFAULT_TOP.to_vec();
        let mut bottom_tabs = Vec::new();
        let mut top_mode = RightDockMode::Diff;
        let mut bottom_mode = None;

        // Split active Changes tab down into Bottom dock; Top falls back to Files so entities
        // never duplicate across Top and Bottom simultaneously.
        assert!(split_tab_to_bottom_slot(
            &mut top_tabs,
            &mut bottom_tabs,
            &mut top_mode,
            &mut bottom_mode,
            RightDockMode::Files,
        ));
        assert_eq!(
            top_tabs,
            vec![
                DockTabKind::Files,
                DockTabKind::Artifacts,
                DockTabKind::Agents,
            ]
        );
        assert_eq!(bottom_tabs, vec![DockTabKind::Changes]);
        assert_eq!(top_mode, RightDockMode::Files);
        assert_eq!(bottom_mode, Some(RightDockMode::Diff));
        assert_ne!(Some(top_mode), bottom_mode);

        // Persist and reload layout from disk.
        let tmp = tempfile::tempdir().expect("tempdir");
        let saved = SavedDockLayout {
            sidebar_width_px: 310.0,
            right_dock_width_px: 540.0,
            right_bottom_height_px: 260.0,
            top_tabs: top_tabs.clone(),
            bottom_tabs: bottom_tabs.clone(),
            ..Default::default()
        };
        saved.save(tmp.path());
        let loaded = SavedDockLayout::load(tmp.path());
        assert_eq!(loaded, saved);

        // Drag the last Bottom tab (Changes) back to Top before Artifacts -> collapses split.
        assert!(apply_dock_tab_drop(
            &mut top_tabs,
            &mut bottom_tabs,
            &mut top_mode,
            &mut bottom_mode,
            RightDockMode::Files,
            DraggedDockTab {
                tab: DockTabKind::Changes,
                from: DockSlot::Bottom,
            },
            DockSlot::Top,
            Some(DockTabKind::Artifacts),
        ));
        assert!(bottom_tabs.is_empty());
        assert_eq!(bottom_mode, None);
        assert_eq!(top_mode, RightDockMode::Diff);
        assert_eq!(
            top_tabs,
            vec![
                DockTabKind::Files,
                DockTabKind::Changes,
                DockTabKind::Artifacts,
                DockTabKind::Agents,
            ]
        );

        // Splitting again and merging up via header action restores single-dock state.
        assert!(split_tab_to_bottom_slot(
            &mut top_tabs,
            &mut bottom_tabs,
            &mut top_mode,
            &mut bottom_mode,
            RightDockMode::Files,
        ));
        assert!(merge_bottom_slot_into_top(
            &mut top_tabs,
            &mut bottom_tabs,
            &mut top_mode,
            &mut bottom_mode,
            true,
        ));
        assert!(bottom_tabs.is_empty());
        assert_eq!(bottom_mode, None);
        assert_eq!(top_mode, RightDockMode::Diff);

        // A single remaining Top tab refuses to split down.
        let mut single_top = vec![DockTabKind::Files];
        let mut empty_bottom = Vec::new();
        let mut single_mode = RightDockMode::Files;
        let mut single_bottom_mode = None;
        assert!(!split_tab_to_bottom_slot(
            &mut single_top,
            &mut empty_bottom,
            &mut single_mode,
            &mut single_bottom_mode,
            RightDockMode::Files,
        ));
        assert_eq!(single_top, vec![DockTabKind::Files]);
        assert!(empty_bottom.is_empty());
    }

    #[test]
    fn clamps_pane_resize_bounds_and_resets_defaults() {
        assert_eq!(clamp_sidebar_width(110.0), 180.0);
        assert_eq!(clamp_sidebar_width(246.0), 246.0);
        assert_eq!(clamp_sidebar_width(520.0), 420.0);

        assert_eq!(clamp_right_dock_width(180.0, 1200.0), 280.0);
        assert_eq!(clamp_right_dock_width(520.0, 1200.0), 520.0);
        assert_eq!(clamp_right_dock_width(980.0, 1200.0), 840.0);
        assert_eq!(clamp_right_dock_width(400.0, 500.0), 280.0);

        assert_eq!(clamp_right_bottom_height(90.0, 800.0), 150.0);
        assert_eq!(clamp_right_bottom_height(320.0, 800.0), 320.0);
        assert_eq!(clamp_right_bottom_height(750.0, 800.0), 600.0);
        assert_eq!(clamp_right_bottom_height(260.0, 300.0), 150.0);

        assert_eq!(
            compute_resized_pane_size(
                ActivePaneResize {
                    axis: ResizeAxis::Sidebar,
                    start_x: 246.0,
                    start_y: 100.0,
                    start_size: 246.0,
                },
                320.0,
                100.0,
                1400.0,
                900.0,
            ),
            320.0
        );
        assert_eq!(
            compute_resized_pane_size(
                ActivePaneResize {
                    axis: ResizeAxis::RightDock,
                    start_x: 900.0,
                    start_y: 100.0,
                    start_size: 496.0,
                },
                820.0,
                100.0,
                1400.0,
                900.0,
            ),
            576.0
        );
        assert_eq!(
            compute_resized_pane_size(
                ActivePaneResize {
                    axis: ResizeAxis::RightBottomSplit,
                    start_x: 1100.0,
                    start_y: 500.0,
                    start_size: 300.0,
                },
                1100.0,
                420.0,
                1400.0,
                900.0,
            ),
            380.0
        );

        assert_eq!(default_pane_size(ResizeAxis::Sidebar), SIDEBAR_WIDTH_PX);
        assert_eq!(
            default_pane_size(ResizeAxis::RightDock),
            RIGHT_DOCK_WIDTH_PX
        );
        assert_eq!(
            default_pane_size(ResizeAxis::RightBottomSplit),
            DEFAULT_RIGHT_BOTTOM_HEIGHT_PX
        );
    }

    #[gpui_kit::test]
    fn a_conversation_has_the_window_until_its_column_is_asked_for(cx: &mut TestAppContext) {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()
            .expect("tokio runtime");
        let tmp = tempfile::tempdir().expect("tempdir");
        let paths = AppPaths::new(tmp.path().to_path_buf()).expect("app paths");
        let controller =
            AppController::start_offline_preview(paths, Arc::new(NullSink), rt.handle().clone())
                .expect("offline preview controller");
        let (_tx, rx) = mpsc::unbounded_channel::<AppEvent>();
        cx.update(|cx| {
            gpui_kit::init(cx);
            apply_beep_theme(true, cx);
        });
        let rows = controller.sessions();
        let (workspace, cx) =
            cx.add_window_view(move |window, cx| BeepWorkspace::new(controller, rx, window, cx));

        workspace.update_in(cx, |ws, window, cx| {
            let open = |ws: &mut BeepWorkspace, at: usize, cx: &mut _| {
                ws.select_session(rows[at].machine_id.clone(), rows[at].id.clone(), cx);
            };
            assert!(!ws.sidebar_hidden());
            open(ws, 0, cx);
            assert!(ws.sidebar_hidden());

            // Asked for, the column stays from one conversation to the next.
            ws.toggle_sidebar(cx);
            assert!(!ws.sidebar_hidden());
            open(ws, 1, cx);
            assert!(!ws.sidebar_hidden());

            // It steps aside again for a conversation opened from another page.
            ws.navigate(MainScreen::Timeline, cx);
            assert!(!ws.sidebar_hidden());
            open(ws, 0, cx);
            assert!(ws.sidebar_hidden());
            ws.leave_chat(window, cx);
            assert_eq!(ws.active_screen(), MainScreen::Timeline);

            ws.settings.hide_sidebar_in_chats = false;
            open(ws, 0, cx);
            assert!(!ws.sidebar_hidden());
        });
    }

    #[test]
    fn only_loopback_links_are_forwarded() {
        assert_eq!(loopback_port("http://localhost:5173/app"), Some(5173));
        assert_eq!(loopback_port("https://127.0.0.1"), Some(443));
        assert_eq!(loopback_port("http://[::1]:80/"), Some(80));
        assert_eq!(loopback_port("http://0.0.0.0:8080"), Some(8080));
        assert_eq!(loopback_port("https://example.com:8080"), None);
        assert_eq!(loopback_port("file:///srv/index.html"), None);

        let moved = |url| with_loopback_port(url, 4000);
        assert_eq!(
            moved("http://localhost:5173/a?b#c"),
            "http://localhost:4000/a?b#c"
        );
        assert_eq!(moved("http://0.0.0.0:8080/"), "http://localhost:4000/");
        assert_eq!(moved("http://[::1]:80/"), "http://localhost:4000/");
    }

    #[test]
    fn kept_tabs_are_the_newest_sessions_ones() {
        let tab = |path: &str| SavedTab {
            path: path.into(),
            slot: DockSlot::Below,
            position: 0,
            selected: true,
        };
        let key = |session: usize| ("build-box".to_owned(), format!("s{session}"));
        let dir = tempfile::tempdir().expect("a folder");
        let mut kept = SavedSessionTabs::default();
        for session in 0..KEPT_SESSION_TABS + 1 {
            assert!(kept.keep(key(session), vec![tab("a.md")]));
        }
        assert!(!kept.keep(key(5), vec![tab("a.md")]));
        kept.save(dir.path());

        let mut read = SavedSessionTabs::load(dir.path());
        assert_eq!(read.of(&key(0)), None);
        assert_eq!(read.of(&key(5)), Some(vec![tab("a.md")]));
        assert!(read.keep(key(5), Vec::new()));
        assert_eq!(read.of(&key(5)), None);
    }

    #[test]
    fn layouts_from_before_the_pane_waited_to_be_asked_for_start_folded() {
        let mut old = serde_json::to_value(SavedDockLayout::default()).expect("a layout");
        old.as_object_mut().expect("fields").remove("folded");
        let read: SavedDockLayout = serde_json::from_value(old).expect("an old layout reads");
        assert!(read.folded);

        let opened = SavedDockLayout {
            folded: false,
            ..SavedDockLayout::default()
        };
        assert!(!opened.sanitized().folded);
    }

    #[gpui_kit::test]
    fn open_diff_dock_preserves_loaded_diff_and_double_click_resets_splitters(
        cx: &mut TestAppContext,
    ) {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()
            .expect("tokio runtime");
        let tmp = tempfile::tempdir().expect("tempdir");
        let paths = AppPaths::new(tmp.path().to_path_buf()).expect("app paths");
        let controller =
            AppController::start_offline_preview(paths, Arc::new(NullSink), rt.handle().clone())
                .expect("offline preview controller");
        let (_tx, rx) = mpsc::unbounded_channel::<AppEvent>();

        let initial_diff = controller
            .open_diff_arc()
            .expect("offline preview seeds an open diff");
        let initial_rev = controller.diff_revision();

        cx.update(|cx| {
            gpui_kit::init(cx);
            apply_beep_theme(true, cx);
        });

        let controller_for_ws = controller.clone();
        let (workspace, cx) = cx.add_window_view(move |window, cx| {
            BeepWorkspace::new(controller_for_ws, rx, window, cx)
        });

        workspace.update(cx, |ws, cx| {
            assert_eq!(ws.active_screen(), MainScreen::Home);
            assert!(
                !ws.file_tree.read(cx).is_open(),
                "file_tree must remain unscanned on Home startup"
            );
            assert!(!ws.home_view_dirty);
            assert_eq!(
                ws.right_dock_mode(),
                RightDockMode::Closed,
                "the pane waits to be asked for"
            );
            ws.open_diff_dock(cx);
            assert_eq!(ws.right_dock_mode(), RightDockMode::Diff);
            assert_eq!(ws.diff_pane.read(cx).revision(), initial_rev);
            assert!(ws.diff_pane.read(cx).row_count() > 0);

            ws.navigate(MainScreen::Settings, cx);
            ws.handle_controller_events(&[AppEvent::UsageChanged], cx);
            assert!(
                ws.home_view_dirty,
                "events off Home mark home_view_dirty instead of syncing HomeView eagerly"
            );
            ws.navigate(MainScreen::Home, cx);
            assert!(
                !ws.home_view_dirty,
                "navigating back to Home flushes home_view_dirty immediately"
            );

            let after_diff = controller
                .open_diff_arc()
                .expect("open diff preserved on tab switch");
            assert!(Arc::ptr_eq(&initial_diff, &after_diff));
            assert_eq!(controller.diff_revision(), initial_rev);
            assert!(!controller.is_diff_loading());

            ws.sidebar_width_px = 340.0;
            ws.right_dock_width_px = 620.0;
            ws.right_bottom_height_px = 410.0;
            let dbl_click = MouseDownEvent {
                button: MouseButton::Left,
                position: point(px(250.0), px(200.0)),
                modifiers: Modifiers::default(),
                click_count: 2,
                first_mouse: false,
            };
            ws.begin_or_reset_pane_resize(ResizeAxis::Sidebar, &dbl_click, cx);
            ws.begin_or_reset_pane_resize(ResizeAxis::RightDock, &dbl_click, cx);
            ws.begin_or_reset_pane_resize(ResizeAxis::RightBottomSplit, &dbl_click, cx);
            assert_eq!(ws.sidebar_width_px, SIDEBAR_WIDTH_PX);
            assert_eq!(ws.right_dock_width_px, RIGHT_DOCK_WIDTH_PX);
            assert_eq!(ws.right_bottom_height_px, DEFAULT_RIGHT_BOTTOM_HEIGHT_PX);
        });
    }

    #[test]
    fn shift_esc_right_dock_zoom_helper_opens_when_closed_and_unzooms_when_zoomed() {
        assert_eq!(toggle_right_dock_zoom(false, false), (true, true));
        assert_eq!(toggle_right_dock_zoom(true, true), (false, false));
        assert_eq!(toggle_right_dock_zoom(true, false), (false, true));
    }

    #[test]
    fn select_dock_tab_resolves_visual_slot_after_drag_reorder_and_split() {
        let mut top_tabs = DockTabKind::DEFAULT_TOP.to_vec();
        let mut bottom_tabs = Vec::new();
        let mut top_mode = RightDockMode::Files;
        let mut bottom_mode = None;

        // Drag Artifacts before Files -> [Artifacts, Files, Changes, Agents].
        assert!(apply_dock_tab_drop(
            &mut top_tabs,
            &mut bottom_tabs,
            &mut top_mode,
            &mut bottom_mode,
            RightDockMode::Files,
            DraggedDockTab {
                tab: DockTabKind::Artifacts,
                from: DockSlot::Top,
            },
            DockSlot::Top,
            Some(DockTabKind::Files),
        ));

        // Drag Agents into Bottom split -> top: [Artifacts, Files, Changes], bottom: [Agents].
        assert!(apply_dock_tab_drop(
            &mut top_tabs,
            &mut bottom_tabs,
            &mut top_mode,
            &mut bottom_mode,
            RightDockMode::Files,
            DraggedDockTab {
                tab: DockTabKind::Agents,
                from: DockSlot::Top,
            },
            DockSlot::Bottom,
            None,
        ));

        assert_eq!(
            resolve_visual_dock_tab(&top_tabs, &bottom_tabs, 0),
            Some((DockSlot::Top, DockTabKind::Artifacts))
        );
        assert_eq!(
            resolve_visual_dock_tab(&top_tabs, &bottom_tabs, 1),
            Some((DockSlot::Top, DockTabKind::Files))
        );
        assert_eq!(
            resolve_visual_dock_tab(&top_tabs, &bottom_tabs, 2),
            Some((DockSlot::Top, DockTabKind::Changes))
        );
        assert_eq!(
            resolve_visual_dock_tab(&top_tabs, &bottom_tabs, 3),
            Some((DockSlot::Bottom, DockTabKind::Agents))
        );
        assert_eq!(resolve_visual_dock_tab(&top_tabs, &bottom_tabs, 4), None);

        assert_eq!(dock_tab_shortcut_label(0, true), Some("⌘2"));
        assert_eq!(dock_tab_shortcut_label(7, true), Some("⌘9"));
        assert_eq!(dock_tab_shortcut_label(8, true), None);
        assert_eq!(dock_tab_shortcut_label(0, false), Some("^2"));
        assert_eq!(dock_tab_shortcut_label(7, false), Some("^9"));
        assert_eq!(dock_tab_shortcut_label(8, false), None);
    }

    #[test]
    fn ui_zoom_clamps_to_bounds_and_resets_cleanly() {
        let mut z = UI_ZOOM_DEFAULT;
        assert_eq!(z, 1.0);

        for _ in 0..20 {
            z = step_ui_zoom(z, UI_ZOOM_STEP);
        }
        assert_eq!(z, UI_ZOOM_MAX);
        assert_eq!(z, 1.50);

        for _ in 0..20 {
            z = step_ui_zoom(z, -UI_ZOOM_STEP);
        }
        assert_eq!(z, UI_ZOOM_MIN);
        assert_eq!(z, 0.75);

        assert_eq!(clamp_ui_zoom(0.20), 0.75);
        assert_eq!(clamp_ui_zoom(2.40), 1.50);
        assert_eq!(clamp_ui_zoom(f32::NAN), UI_ZOOM_DEFAULT);
        assert_eq!(clamp_ui_zoom(UI_ZOOM_DEFAULT), 1.0);
    }

    #[test]
    fn chat_find_match_stepping_wraps_forward_and_backward() {
        assert_eq!(step_chat_find_match(0, 0, true), None);
        assert_eq!(step_chat_find_match(0, 0, false), None);

        assert_eq!(step_chat_find_match(0, 3, true), Some(1));
        assert_eq!(step_chat_find_match(1, 3, true), Some(2));
        assert_eq!(step_chat_find_match(2, 3, true), Some(0));

        assert_eq!(step_chat_find_match(0, 3, false), Some(2));
        assert_eq!(step_chat_find_match(2, 3, false), Some(1));
        assert_eq!(step_chat_find_match(1, 3, false), Some(0));

        assert_eq!(format_chat_find_counter("", 0, 0), "");
        assert_eq!(format_chat_find_counter("needle", 0, 0), "0 matches");
        assert_eq!(format_chat_find_counter("needle", 0, 3), "1 / 3");
        assert_eq!(format_chat_find_counter("needle", 2, 3), "3 / 3");

        let entries = vec![
            ChatEntry {
                id: "e0".into(),
                kind: ChatEntryKind::User,
                markdown: "Inspect workspace shortcuts".into(),
                timestamp_label: None,
            },
            ChatEntry {
                id: "e1".into(),
                kind: ChatEntryKind::User,
                markdown: "Unrelated line".into(),
                timestamp_label: None,
            },
            ChatEntry {
                id: "e2".into(),
                kind: ChatEntryKind::Assistant {
                    agent: "claude".into(),
                    model: None,
                    tools: Vec::new(),
                },
                markdown: "Wired WORKSPACE zoom and find".into(),
                timestamp_label: None,
            },
        ];
        assert_eq!(
            find_matching_visible_entry_indices(&entries, true, "workspace"),
            vec![0, 2]
        );
    }

    #[test]
    fn resolves_session_project_by_id_name_and_worktree_path_with_fallback() {
        let projects = vec![ProjectSummary {
            last_activity_ms: 0,
            primary_machine_name: None,
            synced: false,
            id: "p-beep".into(),
            name: "acme/beep".into(),
            local_path: Some(PathBuf::from("/srv/project")),
            group: None,
            active_count: 1,
            needs_you_count: 0,
            pinned: true,
            color_index: 2,
            machine_count: 1,
            display_name: None,
            url: None,
            harnesses: None,
        }];

        let mut detail = SessionDetail {
            context_usage: None,
            tokens: 0,
            spent_micros: None,
            row: SessionRow {
                is_idle: false,
                manager: false,
                id: "s1".into(),
                machine_id: "m1".into(),
                machine_name: "build-box".into(),
                project_id: None,
                project_name: None,
                parent_id: None,
                title: "Session layout".into(),
                agent: "agy".into(),
                model: None,
                status: RowStatus::Working,
                doing: None,
                updated_label: "now".into(),
                updated_ms: 100,
                changed_files: 0,
                cwd: Some(PathBuf::from("/srv/project/.worktrees/native-gpui")),
                branch: Some("native-gpui".into()),
                last_message_preview: None,
                last_command: None,
                is_running: true,
            },
            entries: Vec::new(),
            todos: Vec::new(),
            load: TranscriptLoad::Loaded,
            can_reply: true,
            pending_question: None,
            queued_messages: Vec::new(),
            worktrees: Vec::new(),
            active_worktree: None,
            manual_worktree: false,
        };

        assert_eq!(
            resolve_session_project(&projects, Some(&detail), Some("s1"), None, false)
                .map(|p| p.id.as_str()),
            Some("p-beep")
        );

        detail.row.cwd = Some(PathBuf::from("/tmp/untracked"));
        assert!(
            resolve_session_project(&projects, Some(&detail), Some("s1"), Some("p-beep"), false)
                .is_none()
        );
    }

    fn with_preview_workspace(
        cx: &mut TestAppContext,
        test: impl FnOnce(gpui_kit::Entity<BeepWorkspace>, &mut gpui_kit::VisualTestContext),
    ) {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()
            .expect("tokio runtime");
        let tmp = tempfile::tempdir().expect("tempdir");
        let paths = AppPaths::new(tmp.path().to_path_buf()).expect("app paths");
        let controller =
            AppController::start_offline_preview(paths, Arc::new(NullSink), rt.handle().clone())
                .expect("offline preview controller");
        let (_tx, rx) = mpsc::unbounded_channel::<AppEvent>();

        cx.update(|cx| {
            gpui_kit::init(cx);
            apply_beep_theme(true, cx);
            // A slide stays at its start until the test clock moves, where a click would miss.
            cx.set_reduce_motion(true);
        });

        let (workspace, cx) =
            cx.add_window_view(move |window, cx| BeepWorkspace::new(controller, rx, window, cx));

        test(workspace, cx);
    }

    #[gpui_kit::test]
    fn restores_chat_by_id_outside_the_session_catalog(cx: &mut TestAppContext) {
        with_preview_workspace(cx, |workspace, cx| {
            workspace.update_in(cx, |ws, _, cx| {
                let machine = ws
                    .controller
                    .machines_arc()
                    .iter()
                    .find(|m| m.online)
                    .unwrap()
                    .id
                    .clone();
                let target = super::WindowTarget::Session {
                    machine,
                    session: "closed-chat".into(),
                };
                ws.restore_window(target.clone(), cx);
                assert_eq!(ws.active_screen(), MainScreen::Session);
                assert_eq!(ws.window_target(), target);
                assert_eq!(
                    ws.controller.open_session_arc().unwrap().row.id,
                    "closed-chat"
                );
            });
        });
    }

    #[gpui_kit::test]
    fn opening_an_add_project_dialog_or_secondary_conversation_preserves_the_main_session(
        cx: &mut TestAppContext,
    ) {
        with_preview_workspace(cx, |workspace, cx| {
            workspace.update_in(cx, |ws, window, cx| {
                let rows = ws.controller.sessions_arc();
                let first = &rows[0];
                ws.select_session(first.machine_id.clone(), first.id.clone(), cx);
                ws.add_project(window, cx);
                assert!(matches!(
                    ws.workspace_dialog,
                    Some(super::WorkspaceDialog::AddProject { .. })
                ));
                ws.dismiss_workspace_dialog(window, cx);
                ws.project_session_action(
                    rows[1].machine_id.clone(),
                    rows[1].id.clone(),
                    crate::projects_view::ProjectSessionAction::Beside,
                    window,
                    cx,
                );
                assert_eq!(
                    ws.conversations.values().next().expect("secondary").row.id,
                    rows[1].id
                );
                assert_eq!(
                    ws.controller.open_session_arc().expect("primary").row.id,
                    first.id
                );
                let tab = ws.active_top_dock_tab().expect("secondary tab");
                ws.drop_dock_tab(
                    super::DraggedDockTab {
                        tab,
                        from: super::DockSlot::Top,
                    },
                    super::DockSlot::Below,
                    None,
                    cx,
                );
                let followed = |ws: &super::BeepWorkspace| {
                    ws.conversations
                        .values()
                        .next()
                        .expect("secondary")
                        .follow
                        .is_some()
                };
                ws.sync_side_follows(cx);
                assert!(followed(ws));
                ws.select_session(rows[1].machine_id.clone(), rows[1].id.clone(), cx);
                assert!(!ws.has_dock_tab(tab));
                ws.sync_side_follows(cx);
                assert!(!followed(ws), "a hidden tab is not followed");
                ws.select_session(first.machine_id.clone(), first.id.clone(), cx);
                assert_eq!(ws.below_mode, Some(tab.to_dock_mode()));
                assert!(!ws.new_session_mode);
            });
            cx.run_until_parked();
        });
    }

    #[cfg(debug_assertions)]
    #[gpui_kit::test]
    fn top_bar_popovers_switch_and_dismiss_on_each_header(cx: &mut TestAppContext) {
        use crate::top_bar_popovers::{TopBarPopover, UsagePeriodTab};

        with_preview_workspace(cx, |workspace, cx| {
            let click = |cx: &mut gpui_kit::VisualTestContext, selector| {
                let bounds = cx.debug_bounds(selector).expect("visible control");
                cx.simulate_click(bounds.center(), Modifiers::default());
            };
            for screen in [
                MainScreen::Home,
                MainScreen::Session,
                MainScreen::Projects,
                MainScreen::Timeline,
            ] {
                workspace.update(cx, |ws, cx| ws.navigate(screen, cx));
                cx.run_until_parked();
                click(cx, "top-bar-usage-pill");
                assert_eq!(
                    workspace.update(cx, |ws, _| ws.top_bar_popover),
                    Some(TopBarPopover::Usage)
                );
                click(cx, "This week");
                assert_eq!(
                    workspace.update(cx, |ws, _| ws.usage_popover_state.period),
                    UsagePeriodTab::Week
                );
                click(cx, "Today");
                assert_eq!(
                    workspace.update(cx, |ws, _| ws.usage_popover_state.period),
                    UsagePeriodTab::Today
                );
                click(cx, "top-bar-notifications-btn");
                assert_eq!(
                    workspace.update(cx, |ws, _| ws.top_bar_popover),
                    Some(TopBarPopover::Notifications)
                );
                cx.simulate_keystrokes("escape");
                assert_eq!(workspace.update(cx, |ws, _| ws.top_bar_popover), None);
            }

            workspace.update(cx, |ws, cx| {
                let project = ws.controller.projects_arc()[0].id.clone();
                ws.open_project_view(project, cx);
            });
            cx.run_until_parked();
            click(cx, "top-bar-usage-pill");
            click(cx, "top-bar-usage-pill");
            assert_eq!(workspace.update(cx, |ws, _| ws.top_bar_popover), None);
            click(cx, "top-bar-notifications-btn");
            assert_eq!(
                workspace.update(cx, |ws, _| ws.top_bar_popover),
                Some(TopBarPopover::Notifications)
            );
            if let Some(clear_bounds) = cx.debug_bounds("notifications-clear-btn") {
                cx.simulate_click(clear_bounds.center(), Modifiers::default());
                cx.run_until_parked();
                assert!(workspace.update(cx, |ws, _| ws.controller.notes().is_empty()));
            }
            cx.simulate_click(point(px(10.0), px(120.0)), Modifiers::default());
            assert_eq!(workspace.update(cx, |ws, _| ws.top_bar_popover), None);
        });
    }

    #[gpui_kit::test]
    fn arrow_up_takes_the_newest_queued_message_back(cx: &mut TestAppContext) {
        with_preview_workspace(cx, |workspace, cx| {
            let running = workspace
                .update(cx, |ws, _| ws.controller.sessions_arc())
                .iter()
                .find(|row| row.is_running)
                .expect("running session")
                .clone();
            workspace.update_in(cx, |ws, window, cx| {
                ws.select_session(running.machine_id.clone(), running.id.clone(), cx);
                for text in ["One", "Two"] {
                    ws.controller
                        .send_prompt(beep_controller::state::SendPromptRequest {
                            machine_id: running.machine_id.clone(),
                            session_id: running.id.clone(),
                            text: text.into(),
                            images: Vec::new(),
                        });
                }
                ws.composer
                    .update(cx, |composer, cx| composer.focus_input(window, cx));
            });
            cx.run_until_parked();

            let queued = |cx: &mut gpui_kit::VisualTestContext| {
                workspace.update(cx, |ws, _| {
                    ws.controller
                        .open_session_arc()
                        .expect("open")
                        .queued_messages
                        .clone()
                })
            };
            let before = queued(cx);

            cx.simulate_keystrokes("up");
            cx.run_until_parked();
            assert_eq!(queued(cx), before[..before.len() - 1].to_vec());

            // What the node let go of goes before the text typed since.
            workspace.update_in(cx, |ws, window, cx| {
                ws.composer.update(cx, |composer, cx| {
                    composer.give_back("Next", vec![], window, cx)
                });
                ws.handle_controller_events(
                    &[AppEvent::SteerTaken(
                        beep_controller::state::SendPromptRequest {
                            machine_id: running.machine_id.clone(),
                            session_id: running.id.clone(),
                            text: "Two".into(),
                            images: Vec::new(),
                        },
                    )],
                    cx,
                );
            });
            cx.run_until_parked();
            workspace.update(cx, |ws, cx| {
                assert_eq!(ws.composer.read(cx).text(cx), "Two\nNext");
            });

            // With text in the field Arrow Up only moves the cursor.
            cx.simulate_keystrokes("up");
            cx.run_until_parked();
            assert_eq!(queued(cx).len(), before.len() - 1);
        });
    }

    #[gpui_kit::test]
    fn the_session_panel_setting_moves_the_panel(cx: &mut TestAppContext) {
        with_preview_workspace(cx, |workspace, cx| {
            workspace.update(cx, |ws, cx| {
                ws.right_dock = RightDockMode::Closed;
                let tabs = ws.top_dock_tabs.len() + ws.bottom_dock_tabs.len();

                ws.set_panel_dock(super::PanelDock::Bottom, cx);
                assert!(ws.top_dock_tabs.is_empty());
                assert_eq!(ws.below_tabs.len(), tabs);
                assert_eq!(ws.below_mode, None, "a folded panel stays folded");

                ws.set_panel_dock(super::PanelDock::Right, cx);
                assert!(ws.below_tabs.is_empty());
                assert_eq!(ws.top_dock_tabs.len(), tabs);
                assert_eq!(ws.right_dock, RightDockMode::Closed);
            });
        });
    }

    #[gpui_kit::test]
    fn a_drawing_goes_into_the_message(cx: &mut TestAppContext) {
        with_preview_workspace(cx, |workspace, cx| {
            workspace.update_in(cx, |ws, window, cx| {
                let row = ws.controller.sessions_arc()[0].clone();
                ws.select_session(row.machine_id, row.id, cx);
                ws.set_screen(MainScreen::Session);
                ws.open_drawing(window, cx);
            });
            cx.run_until_parked();
            let paper = cx.debug_bounds("draw-paper").expect("paper");
            let from = paper.center();
            let to = from + point(px(120.0), px(40.0));
            cx.simulate_mouse_down(from, gpui_kit::MouseButton::Left, Modifiers::default());
            cx.simulate_mouse_move(to, gpui_kit::MouseButton::Left, Modifiers::default());
            cx.simulate_mouse_up(to, gpui_kit::MouseButton::Left, Modifiers::default());
            cx.run_until_parked();

            let add = cx.debug_bounds("draw-add").expect("add");
            cx.simulate_click(add.center(), Modifiers::default());
            cx.run_until_parked();
            workspace.update(cx, |ws, cx| {
                assert!(ws.workspace_dialog.is_none());
                assert_eq!(ws.composer.read(cx).pending_image_count(), 1);
            });
        });
    }

    #[gpui_kit::test]
    fn the_sidebar_slides_when_it_comes_and_goes(cx: &mut TestAppContext) {
        with_preview_workspace(cx, |workspace, cx| {
            cx.update(|_, cx| cx.set_reduce_motion(false));
            cx.run_until_parked();
            let sliding = |cx: &mut gpui_kit::VisualTestContext| {
                workspace.update(cx, |ws, cx| {
                    ws.sidebar_slide_at(cx).map(|(showing, _)| showing)
                })
            };
            assert_eq!(sliding(cx), None, "nothing slides on the first frame");

            workspace.update(cx, |ws, cx| ws.toggle_sidebar(cx));
            cx.run_until_parked();
            assert_eq!(sliding(cx), Some(false));
            cx.executor().advance_clock(super::SIDEBAR_SLIDE);
            cx.run_until_parked();
            assert_eq!(sliding(cx), None);

            workspace.update(cx, |ws, cx| ws.toggle_sidebar(cx));
            cx.run_until_parked();
            assert_eq!(sliding(cx), Some(true));
            cx.executor().advance_clock(super::SIDEBAR_SLIDE);

            cx.update(|_, cx| cx.set_reduce_motion(true));
            workspace.update(cx, |ws, cx| ws.toggle_sidebar(cx));
            cx.run_until_parked();
            assert_eq!(sliding(cx), None, "nothing slides with Reduce Motion");
        });
    }

    #[gpui_kit::test]
    fn a_refused_message_waits_for_its_conversation(cx: &mut TestAppContext) {
        with_preview_workspace(cx, |workspace, cx| {
            let typed = |cx: &mut gpui_kit::VisualTestContext| {
                workspace.update(cx, |ws, cx| ws.composer.read(cx).text(cx))
            };
            let rows = workspace.update(cx, |ws, _| ws.controller.sessions_arc());
            let (here, other) = (rows[0].clone(), rows[1].clone());
            workspace.update_in(cx, |ws, window, cx| {
                ws.select_session(here.machine_id.clone(), here.id.clone(), cx);
                let refused = |row: &SessionRow, text: &str| {
                    AppEvent::PromptRefused(beep_controller::state::SendPromptRequest {
                        machine_id: row.machine_id.clone(),
                        session_id: row.id.clone(),
                        text: text.into(),
                        images: Vec::new(),
                    })
                };
                ws.composer.update(cx, |composer, cx| {
                    composer.give_back("Next", vec![], window, cx)
                });
                ws.handle_controller_events(
                    &[refused(&here, "Fix it"), refused(&other, "Elsewhere")],
                    cx,
                );
            });
            cx.run_until_parked();
            assert_eq!(typed(cx), "Fix it\n\nNext");

            workspace.update(cx, |ws, cx| {
                ws.select_session(other.machine_id.clone(), other.id.clone(), cx);
            });
            cx.run_until_parked();
            assert!(typed(cx).starts_with("Elsewhere"));
        });
    }

    #[gpui_kit::test]
    fn dock_shortcuts_toggle_each_pane(cx: &mut TestAppContext) {
        with_preview_workspace(cx, |workspace, cx| {
            workspace.update(cx, |ws, cx| {
                ws.navigate(MainScreen::Session, cx);
                ws.open_files_dock(cx);
            });
            cx.simulate_keystrokes("cmd-j right");
            assert!(!workspace.update(cx, |ws, _| ws.right_dock_open()));
            cx.simulate_keystrokes("cmd-j right");
            workspace.update(cx, |ws, cx| {
                assert!(ws.right_dock_open());
                ws.move_dock(DockSlot::Top, cx);
            });
            cx.simulate_keystrokes("cmd-j down");
            assert!(workspace.update(cx, |ws, _| ws.below_mode.is_none()));
            cx.simulate_keystrokes("cmd-j down");
            assert_eq!(
                workspace.update(cx, |ws, _| ws.below_mode),
                Some(RightDockMode::Files)
            );
        });
    }

    #[gpui_kit::test]
    fn detached_project_keeps_selection_on_back(cx: &mut TestAppContext) {
        with_preview_workspace(cx, |workspace, cx| {
            workspace.update_in(cx, |ws, window, cx| {
                let project = ws.controller.projects_arc()[0].clone();
                ws.set_detached(true);
                ws.restore_window(super::WindowTarget::Project(project.name.clone()), cx);
                ws.close_project_selection(window, cx);
                ws.navigate(MainScreen::Projects, cx);
                assert_eq!(ws.projects_view_selection.as_ref(), Some(&project.id));
            });
        });
    }

    #[gpui_kit::test]
    fn move_whole_dock_keeps_last_terminal_and_restores_below_layout(cx: &mut TestAppContext) {
        with_preview_workspace(cx, |workspace, cx| {
            workspace.update_in(cx, |ws, window, cx| {
                ws.navigate(MainScreen::Session, cx);
                ws.terminal
                    .update(cx, |pane, _| pane.show_idle_for_focus_test());
                ws.open_terminal_dock(window, cx);
                ws.top_dock_tabs = vec![DockTabKind::Terminal];
                ws.bottom_dock_tabs.clear();
                ws.right_bottom_dock = None;
                ws.below_tabs = DockTabKind::DEFAULT_TOP.to_vec();
                ws.below_mode = Some(RightDockMode::Diff);
                ws.move_dock(DockSlot::Top, cx);
                ws.ensure_default_files_dock(cx);
                assert!(!ws.right_dock_open());
                assert_eq!(ws.below_mode, Some(RightDockMode::Terminal));
                assert!(ws.terminal.read(cx).is_open());
                let saved = SavedDockLayout::load(ws.controller.paths().root());
                assert!(saved.top_tabs.is_empty());
                assert_eq!(saved.below_tabs, ws.below_tabs);
                ws.move_dock(DockSlot::Below, cx);
                assert_eq!(ws.right_dock, RightDockMode::Terminal);
                assert!(ws.below_tabs.is_empty());
                ws.split_active_top_tab_down(cx);
                ws.move_dock(DockSlot::Bottom, cx);
                assert_eq!(ws.below_mode, Some(RightDockMode::Terminal));
                assert!(ws.right_dock_open());
                ws.move_dock(DockSlot::Top, cx);
                assert_eq!(ws.below_tabs.len(), 5);
                assert!(!ws.right_dock_open());
            });
        });
    }

    #[gpui_kit::test]
    fn workspace_zoom_pane_ui_zoom_and_reordered_dock_slots_work_end_to_end(
        cx: &mut TestAppContext,
    ) {
        with_preview_workspace(cx, |workspace, cx| {
            workspace.update_in(cx, |ws, window, cx| {
                ws.navigate(MainScreen::Session, cx);
                ws.open_artifacts_dock(cx);
                ws.close_right_dock(cx);
                ws.reopen_right_dock(cx);
                assert_eq!(ws.right_dock_mode(), RightDockMode::Artifacts);
                ws.close_right_dock(cx);
                assert!(!ws.right_dock_open());
                assert!(!ws.is_right_dock_zoomed());

                // Shift+Esc when dock is closed opens Files and zooms right dock.
                ws.toggle_zoom_pane(window, cx);
                assert!(ws.right_dock_open());
                assert_eq!(ws.right_dock_mode(), RightDockMode::Files);
                assert!(ws.is_right_dock_zoomed());

                // Shift+Esc again unzooms while keeping dock open.
                ws.toggle_zoom_pane(window, cx);
                assert!(ws.right_dock_open());
                assert!(!ws.is_right_dock_zoomed());

                // Closing dock or changing screen resets zoom.
                ws.toggle_zoom_pane(window, cx);
                assert!(ws.is_right_dock_zoomed());
                ws.close_right_dock(cx);
                assert!(!ws.is_right_dock_zoomed());

                ws.toggle_zoom_pane(window, cx);
                assert!(ws.is_right_dock_zoomed());
                ws.navigate(MainScreen::Home, cx);
                assert!(!ws.is_right_dock_zoomed());

                // Drag Artifacts to visual slot 0 and select via SelectDockTab(0).
                ws.navigate(MainScreen::Session, cx);
                ws.drop_dock_tab(
                    DraggedDockTab {
                        tab: DockTabKind::Artifacts,
                        from: DockSlot::Top,
                    },
                    DockSlot::Top,
                    Some(DockTabKind::Files),
                    cx,
                );
                ws.close_right_dock(cx);
                ws.select_dock_tab_by_visual_slot(0, window, cx);
                assert!(ws.right_dock_open());
                assert_eq!(ws.right_dock_mode(), RightDockMode::Artifacts);

                // UI zoom clamps and resets cleanly.
                ws.apply_ui_zoom(2.0, window, cx);
                assert_eq!(ws.ui_zoom(), UI_ZOOM_MAX);
                ws.apply_ui_zoom(0.4, window, cx);
                assert_eq!(ws.ui_zoom(), UI_ZOOM_MIN);
                ws.apply_ui_zoom(UI_ZOOM_DEFAULT, window, cx);
                assert_eq!(ws.ui_zoom(), UI_ZOOM_DEFAULT);
            });
        });
    }

    #[gpui_kit::test]
    fn file_preview_triple_click_enters_edit_mode_and_saving_updates_code_lines(
        cx: &mut TestAppContext,
    ) {
        let work_dir = tempfile::tempdir().expect("temp workdir");
        let file_path = work_dir.path().join("notes.rs");
        std::fs::write(&file_path, "fn greet() {\n    println!(\"old\");\n}\n").expect("seed file");

        with_preview_workspace(cx, |workspace, cx| {
            workspace.update_in(cx, |ws, window, cx| {
                ws.navigate(MainScreen::Session, cx);
                ws.open_artifact_path(&file_path, false, window, cx);
                let RightDockMode::Document(id) = ws.right_dock_mode() else {
                    panic!("expected a file tab")
                };
                assert!(!ws.files[&id].file_edit_active);

                // Single and double clicks do NOT enter edit mode.
                for count in [1usize, 2usize] {
                    let ev = MouseDownEvent {
                        button: MouseButton::Left,
                        position: point(px(120.0), px(120.0)),
                        modifiers: Modifiers::default(),
                        click_count: count,
                        first_mouse: false,
                    };
                    ws.handle_file_preview_mouse_down(id, &ev, window, cx);
                    assert!(
                        !ws.files[&id].file_edit_active,
                        "click_count={count} must not edit"
                    );
                }

                // Triple-click enters edit mode on LocalFilePreview::Code.
                let triple = MouseDownEvent {
                    button: MouseButton::Left,
                    position: point(px(120.0), px(120.0)),
                    modifiers: Modifiers::default(),
                    click_count: 3,
                    first_mouse: false,
                };
                ws.handle_file_preview_mouse_down(id, &triple, window, cx);
                assert!(ws.files[&id].file_edit_active);
                assert!(!ws.files[&id].file_edit_dirty);
                assert!(ws.files[&id].file_edit_textarea.is_some());

                // Modify buffer in textarea and save.
                let updated = "fn greet() {\n    println!(\"new\");\n    println!(\"done\");\n}\n";
                if let Some(ref ta) = ws.files[&id].file_edit_textarea {
                    ta.update(cx, |state, cx| {
                        state.set_value(updated, window, cx);
                    });
                }
                ws.files.get_mut(&id).unwrap().file_edit_dirty = true;
                let second = work_dir.path().join("second.rs");
                std::fs::write(&second, "// second").expect("seed second file");
                ws.open_artifact_path(&second, false, window, cx);
                assert_eq!(ws.files.len(), 2);
                let tab = DockTabKind::Document(id);
                ws.drop_dock_tab(
                    super::DraggedDockTab {
                        tab,
                        from: super::DockSlot::Top,
                    },
                    super::DockSlot::Below,
                    None,
                    cx,
                );
                assert_eq!(ws.below_mode, Some(RightDockMode::Document(id)));
                ws.close_tab(tab, cx);
                assert!(ws.files[&id].file_edit_dirty);
                ws.save_file_edit(id, cx);

                assert!(!ws.files[&id].file_edit_dirty);
                assert!(!ws.files[&id].file_edit_saving);
                assert_eq!(ws.files[&id].file_edit_status.as_deref(), Some("Saved"));
                assert_eq!(
                    std::fs::read_to_string(&file_path).expect("saved disk content"),
                    updated
                );

                match &ws.files[&id].file_preview {
                    Some(super::LocalFilePreview::Code { lines, text, .. }) => {
                        assert_eq!(text, updated);
                        assert_eq!(
                            lines,
                            &vec![
                                "fn greet() {".to_owned(),
                                "    println!(\"new\");".to_owned(),
                                "    println!(\"done\");".to_owned(),
                                "}".to_owned(),
                            ]
                        );
                    }
                    _ => panic!("expected LocalFilePreview::Code"),
                }

                // Exiting edit mode resets edit state cleanly while keeping updated preview lines.
                ws.end_file_edit(id, cx);
                assert!(!ws.files[&id].file_edit_active);
                assert!(ws.files[&id].file_edit_textarea.is_none());
                ws.close_tab(tab, cx);
                assert_eq!(ws.files.len(), 1);
                assert_eq!(ws.below_mode, None);
            });
        });
    }

    #[gpui_kit::test]
    fn escape_on_session_with_focused_composer_steps_back_and_cmd_bracket_goes_forward(
        cx: &mut TestAppContext,
    ) {
        with_preview_workspace(cx, |workspace, cx| {
            let (machine_id, session_id) = workspace.update_in(cx, |ws, window, cx| {
                assert_eq!(ws.active_screen(), MainScreen::Home);
                let first = ws
                    .controller
                    .sessions_arc()
                    .first()
                    .expect("offline preview seeds sessions")
                    .clone();
                ws.select_session(first.machine_id.clone(), first.id.clone(), cx);
                ws.focus_chat_composer(window, cx);
                assert_eq!(ws.active_screen(), MainScreen::Session);
                assert!(ws.composer.read(cx).is_input_focused(window, cx));
                (first.machine_id, first.id)
            });
            cx.run_until_parked();

            // `leavePane`: zoomed right dock unzooms and returns focus to composer on first Esc.
            cx.simulate_keystrokes("shift-escape");
            assert!(workspace.update(cx, |ws, _| ws.is_right_dock_zoomed()));
            cx.simulate_keystrokes("escape");
            workspace.update_in(cx, |ws, window, cx| {
                assert_eq!(ws.active_screen(), MainScreen::Session);
                assert!(!ws.is_right_dock_zoomed());
                assert!(ws.composer.read(cx).is_input_focused(window, cx));
            });

            // `leavePane`: focused right-dock terminal yields back to composer on Esc.
            workspace.update_in(cx, |ws, window, cx| {
                ws.terminal
                    .update(cx, |pane, _| pane.show_idle_for_focus_test());
                ws.open_terminal_dock(window, cx);
            });
            cx.run_until_parked();
            workspace.update_in(cx, |ws, window, cx| {
                assert!(ws.terminal.read(cx).focus_handle(cx).is_focused(window));
            });
            cx.simulate_keystrokes("escape");
            workspace.update_in(cx, |ws, window, cx| {
                assert_eq!(ws.active_screen(), MainScreen::Session);
                assert!(ws.composer.read(cx).is_input_focused(window, cx));
            });

            // Esc WITH composer focused steps back to Home while keeping Session in forward history.
            cx.simulate_keystrokes("escape");
            assert_eq!(
                workspace.update(cx, |ws, _| ws.active_screen()),
                MainScreen::Home
            );

            // Cmd+] steps forward back into that exact session and refocuses composer.
            cx.simulate_keystrokes("cmd-]");
            workspace.update_in(cx, |ws, window, cx| {
                assert_eq!(ws.active_screen(), MainScreen::Session);
                assert!(!ws.new_session_mode);
                assert_eq!(ws.machine_id.as_deref(), Some(machine_id.as_str()));
                assert_eq!(ws.session_id.as_deref(), Some(session_id.as_str()));
                assert!(ws.composer.read(cx).is_input_focused(window, cx));
            });

            // Even when Session is at history root (`idx == 0`), Esc steps up to Project/Home
            // and prepends the parent so Cmd+] immediately returns forward to the Session.
            workspace.update_in(cx, |ws, window, cx| {
                ws.nav_history = vec![NavEntry::Session {
                    machine_id: machine_id.clone(),
                    session_id: session_id.clone(),
                }];
                ws.nav_history_idx = 0;
                ws.focus_chat_composer(window, cx);
            });
            cx.simulate_keystrokes("escape");
            assert_ne!(
                workspace.update(cx, |ws, _| ws.active_screen()),
                MainScreen::Session
            );
            cx.simulate_keystrokes("cmd-]");
            workspace.update_in(cx, |ws, window, cx| {
                assert_eq!(ws.active_screen(), MainScreen::Session);
                assert_eq!(ws.machine_id.as_deref(), Some(machine_id.as_str()));
                assert_eq!(ws.session_id.as_deref(), Some(session_id.as_str()));
                assert!(ws.composer.read(cx).is_input_focused(window, cx));
            });
        });
    }

    #[gpui_kit::test]
    fn escape_on_new_draft_keeps_non_empty_draft_and_steps_back_when_empty(
        cx: &mut TestAppContext,
    ) {
        with_preview_workspace(cx, |workspace, cx| {
            workspace.update_in(cx, |ws, window, cx| {
                assert_eq!(ws.active_screen(), MainScreen::Home);
                let pid = ws.controller.projects_arc().first().map(|p| p.id.clone());
                ws.enter_new_session_mode(pid, cx);
                ws.focus_chat_composer(window, cx);
                assert_eq!(ws.active_screen(), MainScreen::Session);
                assert!(ws.new_session_mode);
                assert!(ws.composer.read(cx).is_input_focused(window, cx));
                assert!(ws.composer.read(cx).is_draft_empty(cx));
            });
            cx.run_until_parked();

            // Type a non-empty draft: Esc must NOT leave `NewDraft`.
            cx.simulate_input("draft");
            cx.run_until_parked();
            workspace.update(cx, |ws, cx| {
                assert!(!ws.composer.read(cx).is_draft_empty(cx));
            });

            cx.simulate_keystrokes("escape");
            workspace.update_in(cx, |ws, window, cx| {
                assert_eq!(ws.active_screen(), MainScreen::Session);
                assert!(ws.new_session_mode);
                assert!(
                    ws.composer.read(cx).is_input_focused(window, cx),
                    "composer should stay focused after Esc on non-empty draft"
                );
                assert!(!ws.composer.read(cx).is_draft_empty(cx));
            });

            // Clear the draft back to empty: Esc now steps back to Home, and Cmd+] returns to NewDraft.
            for _ in 0..5 {
                cx.simulate_keystrokes("backspace");
            }
            cx.run_until_parked();
            workspace.update(cx, |ws, cx| {
                assert!(ws.composer.read(cx).is_draft_empty(cx));
            });

            cx.simulate_keystrokes("escape");
            assert_eq!(
                workspace.update(cx, |ws, _| ws.active_screen()),
                MainScreen::Home
            );

            cx.simulate_keystrokes("cmd-]");
            workspace.update_in(cx, |ws, window, cx| {
                assert_eq!(ws.active_screen(), MainScreen::Session);
                assert!(ws.new_session_mode);
                assert!(ws.composer.read(cx).is_input_focused(window, cx));
            });
        });
    }

    #[gpui_kit::test]
    fn cmd_b_toggles_notifications_and_back_forward_respect_input_focus(cx: &mut TestAppContext) {
        with_preview_workspace(cx, |workspace, cx| {
            // Cmd+B toggles TopBarPopover::Notifications on Home.
            assert_eq!(workspace.update(cx, |ws, _| ws.top_bar_popover), None);
            cx.simulate_keystrokes("cmd-b");
            assert_eq!(
                workspace.update(cx, |ws, _| ws.top_bar_popover),
                Some(TopBarPopover::Notifications)
            );
            cx.simulate_keystrokes("cmd-b");
            assert_eq!(workspace.update(cx, |ws, _| ws.top_bar_popover), None);

            // Build history: Home -> Projects(project_id) -> Session(machine_id, session_id).
            let (project_id, machine_id, session_id) = workspace.update_in(cx, |ws, window, cx| {
                let pid = ws.controller.projects_arc()[0].id.clone();
                ws.open_project_view(pid.clone(), cx);
                let first = ws.controller.sessions_arc()[0].clone();
                ws.select_session(first.machine_id.clone(), first.id.clone(), cx);
                ws.focus_chat_composer(window, cx);
                (pid, first.machine_id, first.id)
            });
            cx.run_until_parked();

            // Cmd+B / Ctrl+B toggles Notifications even when composer input is focused.
            cx.simulate_keystrokes("cmd-b");
            assert_eq!(
                workspace.update(cx, |ws, _| ws.top_bar_popover),
                Some(TopBarPopover::Notifications)
            );
            cx.simulate_keystrokes("ctrl-b");
            assert_eq!(workspace.update(cx, |ws, _| ws.top_bar_popover), None);

            // While composer input is focused, Alt+Left / Alt+Right defer to text word movement.
            cx.simulate_keystrokes("alt-left");
            assert_eq!(
                workspace.update(cx, |ws, _| ws.active_screen()),
                MainScreen::Session
            );

            // Cmd+[ works even while composer input is focused, stepping back to the exact Project.
            cx.simulate_keystrokes("cmd-[");
            workspace.update(cx, |ws, _| {
                assert_eq!(ws.active_screen(), MainScreen::Projects);
                assert_eq!(
                    ws.projects_view_selection.as_deref(),
                    Some(project_id.as_str())
                );
            });

            // On Projects without an active text input, Alt+Left / Alt+Right navigate history.
            cx.simulate_keystrokes("alt-left");
            assert_eq!(
                workspace.update(cx, |ws, _| ws.active_screen()),
                MainScreen::Home
            );
            cx.simulate_keystrokes("alt-right");
            workspace.update(cx, |ws, _| {
                assert_eq!(ws.active_screen(), MainScreen::Projects);
                assert_eq!(
                    ws.projects_view_selection.as_deref(),
                    Some(project_id.as_str())
                );
            });

            // Cmd+] steps forward back to the exact Session and refocuses composer, where Alt+Right defers.
            cx.simulate_keystrokes("cmd-]");
            workspace.update_in(cx, |ws, window, cx| {
                assert_eq!(ws.active_screen(), MainScreen::Session);
                assert_eq!(ws.machine_id.as_deref(), Some(machine_id.as_str()));
                assert_eq!(ws.session_id.as_deref(), Some(session_id.as_str()));
                assert!(ws.composer.read(cx).is_input_focused(window, cx));
            });
            cx.simulate_keystrokes("alt-right");
            assert_eq!(
                workspace.update(cx, |ws, _| ws.active_screen()),
                MainScreen::Session
            );
        });
    }

    #[gpui_kit::test]
    fn project_rail_resize_splitter_updates_and_resets_sidebar_width_on_session(
        cx: &mut TestAppContext,
    ) {
        with_preview_workspace(cx, |workspace, cx| {
            workspace.update_in(cx, |ws, _window, cx| {
                let first = ws.controller.sessions_arc()[0].clone();
                ws.select_session(first.machine_id, first.id, cx);
                assert_eq!(ws.active_screen(), MainScreen::Session);
                assert!(!ws.show_global_sidebar_in_session);
                assert_eq!(ws.sidebar_width_px, SIDEBAR_WIDTH_PX);
            });
            cx.run_until_parked();

            workspace.update_in(cx, |ws, window, cx| {
                let down = MouseDownEvent {
                    button: MouseButton::Left,
                    position: point(px(SIDEBAR_WIDTH_PX), px(220.0)),
                    modifiers: Modifiers::default(),
                    click_count: 1,
                    first_mouse: false,
                };
                ws.begin_or_reset_pane_resize(ResizeAxis::Sidebar, &down, cx);
                assert!(ws.active_resize.is_some());

                let drag = gpui_kit::MouseMoveEvent {
                    position: point(px(SIDEBAR_WIDTH_PX + 96.0), px(224.0)),
                    pressed_button: Some(MouseButton::Left),
                    modifiers: Modifiers::default(),
                };
                ws.handle_root_mouse_move(&drag, window, cx);
                assert_eq!(ws.sidebar_width_px, SIDEBAR_WIDTH_PX + 96.0);

                let up = gpui_kit::MouseUpEvent {
                    button: MouseButton::Left,
                    position: point(px(SIDEBAR_WIDTH_PX + 96.0), px(224.0)),
                    modifiers: Modifiers::default(),
                    click_count: 1,
                };
                ws.handle_root_mouse_up(&up, window, cx);
                assert!(ws.active_resize.is_none());
                assert_eq!(ws.sidebar_width_px, SIDEBAR_WIDTH_PX + 96.0);

                let dbl_click = MouseDownEvent {
                    button: MouseButton::Left,
                    position: point(px(SIDEBAR_WIDTH_PX + 96.0), px(224.0)),
                    modifiers: Modifiers::default(),
                    click_count: 2,
                    first_mouse: false,
                };
                ws.begin_or_reset_pane_resize(ResizeAxis::Sidebar, &dbl_click, cx);
                assert_eq!(ws.active_screen(), MainScreen::Session);
                assert_eq!(ws.sidebar_width_px, SIDEBAR_WIDTH_PX);
            });
        });
    }

    #[gpui_kit::test]
    fn file_tree_context_menu_escape_and_confirm_delete_dialog_flow(cx: &mut TestAppContext) {
        with_preview_workspace(cx, |workspace, cx| {
            workspace.update(cx, |ws, cx| {
                let first = ws.controller.sessions_arc()[0].clone();
                ws.select_session(first.machine_id, first.id, cx);
                ws.open_files_dock(cx);
                assert_eq!(ws.active_screen(), MainScreen::Session);
                assert!(ws.file_context_menu.is_none());
                assert!(ws.workspace_dialog.is_none());

                ws.file_tree.update(cx, |_, cx| {
                    cx.emit(crate::file_tree::FileTreeEvent::ContextMenuRequested {
                        target_path: Some("src/main.rs".to_owned()),
                        target_is_dir: false,
                        selected_paths: vec!["src/main.rs".to_owned()],
                        position: point(px(120.0), px(140.0)),
                    });
                });
            });
            cx.run_until_parked();

            workspace.update(cx, |ws, cx| {
                assert!(ws.file_context_menu.is_some());
                assert!(ws.is_any_overlay_open(cx));
            });

            cx.simulate_keystrokes("escape");
            workspace.update(cx, |ws, cx| {
                assert!(ws.file_context_menu.is_none());
                assert!(!ws.is_any_overlay_open(cx));
                assert_eq!(
                    ws.active_screen(),
                    MainScreen::Session,
                    "Escape must close file_context_menu without leaving Session"
                );

                ws.file_tree.update(cx, |_, cx| {
                    cx.emit(crate::file_tree::FileTreeEvent::RequestDelete {
                        paths: vec![
                            "src/legacy".to_owned(),
                            "src/legacy/mod.rs".to_owned(),
                            "Cargo.lock".to_owned(),
                        ],
                    });
                });
            });
            cx.run_until_parked();

            workspace.update(cx, |ws, cx| {
                assert!(ws.is_any_overlay_open(cx));
                match &ws.workspace_dialog {
                    Some(super::WorkspaceDialog::ConfirmDelete { paths }) => {
                        assert_eq!(
                            paths,
                            &vec!["src/legacy".to_owned(), "Cargo.lock".to_owned()]
                        );
                    }
                    _ => panic!("expected WorkspaceDialog::ConfirmDelete"),
                }
            });

            cx.simulate_keystrokes("escape");
            workspace.update(cx, |ws, cx| {
                assert!(ws.workspace_dialog.is_none());
                assert!(!ws.is_any_overlay_open(cx));
                assert_eq!(ws.active_screen(), MainScreen::Session);
            });
        });
    }

    #[gpui_kit::test]
    fn pin_chat_scroll_to_bottom_clamps_after_growth_and_preserves_manual_scroll_up(
        cx: &mut TestAppContext,
    ) {
        with_preview_workspace(cx, |workspace, cx| {
            let (machine_id, session_id) = workspace.update_in(cx, |ws, window, cx| {
                let first = ws.controller.sessions_arc()[0].clone();
                ws.select_session(first.machine_id.clone(), first.id.clone(), cx);
                for idx in 0..20 {
                    ws.controller
                        .stop_session(first.machine_id.clone(), first.id.clone());
                    ws.controller
                        .send_prompt(beep_controller::state::SendPromptRequest {
                            machine_id: first.machine_id.clone(),
                            session_id: first.id.clone(),
                            text: format!("Initial prompt turn {idx}\nSecond line\nThird line"),
                            images: Vec::new(),
                        });
                }
                ws.pin_chat_scroll_to_bottom();
                cx.notify();
                window.refresh();
                (first.machine_id, first.id)
            });
            cx.run_until_parked();
            let _ = cx.debug_bounds("beep-workspace-root");

            let initial_max_y = workspace.update(cx, |ws, _| {
                let max_y = f32::from(ws.chat_scroll.max_offset().y);
                let off_y = f32::from(ws.chat_scroll.offset().y);
                assert!(
                    max_y > 120.0,
                    "expected scrollable transcript max_y > 120px, got {max_y}"
                );
                assert!(
                    (off_y + max_y).abs() <= 1.0,
                    "expected pinned at bottom (-{max_y}), got {off_y}"
                );
                assert!(ws.is_chat_near_bottom());
                max_y
            });

            // Before content grows, offset.y == -max_offset.y. Calling pin_chat_scroll_to_bottom()
            // before appending new turns must clamp to the new -max_offset.y on redraw.
            workspace.update_in(cx, |ws, window, cx| {
                ws.pin_chat_scroll_to_bottom();
                for idx in 0..10 {
                    ws.controller
                        .stop_session(machine_id.clone(), session_id.clone());
                    ws.controller
                        .send_prompt(beep_controller::state::SendPromptRequest {
                            machine_id: machine_id.clone(),
                            session_id: session_id.clone(),
                            text: format!("Appended prompt turn {idx}\nExtra line"),
                            images: Vec::new(),
                        });
                }
                cx.notify();
                window.refresh();
            });
            cx.run_until_parked();
            let _ = cx.debug_bounds("beep-workspace-root");

            let grown_max_y = workspace.update(cx, |ws, _| {
                let max_y = f32::from(ws.chat_scroll.max_offset().y);
                let off_y = f32::from(ws.chat_scroll.offset().y);
                assert!(
                    max_y > initial_max_y + 50.0,
                    "expected grown max_y > {initial_max_y}, got {max_y}"
                );
                assert!(
                    (off_y + max_y).abs() <= 1.0,
                    "pin_chat_scroll_to_bottom must clamp to new bottom -{max_y}, got {off_y}"
                );
                max_y
            });

            // Scroll up by 120px (> 48px threshold) with chat_pin_next_transcript == false:
            // incoming TranscriptUpdated must NOT yank the user back to bottom.
            let manual_offset_y = -(grown_max_y - 120.0);
            workspace.update_in(cx, |ws, window, cx| {
                ws.chat_pin_next_transcript = false;
                ws.chat_scroll
                    .set_offset(point(px(0.0), px(manual_offset_y)));
                assert!(!ws.is_chat_near_bottom());
                ws.handle_controller_events(
                    &[AppEvent::TranscriptUpdated {
                        machine_id: machine_id.clone(),
                        session_id: session_id.clone(),
                    }],
                    cx,
                );
                window.refresh();
            });
            cx.run_until_parked();
            let _ = cx.debug_bounds("beep-workspace-root");

            workspace.update(cx, |ws, _| {
                let off_y = f32::from(ws.chat_scroll.offset().y);
                assert!(
                    (off_y - manual_offset_y).abs() <= 1.0,
                    "TranscriptUpdated while scrolled up > 48px must preserve {manual_offset_y}, got {off_y}"
                );
            });
        });
    }
}
