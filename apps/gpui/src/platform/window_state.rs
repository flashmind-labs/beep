//! Persistent GPUI window geometry (`<data_dir>/gpui-window.json`) with atomic
//! saves and display-aware bounds clamping.

use std::fs::{self, File};
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use anyhow::{Context, Result};
use gpui_kit::{App, Bounds, Pixels, WindowBounds, point, px, size};
use serde::{Deserialize, Serialize};

/// File name under `<data_dir>` storing saved GPUI window bounds.
pub const WINDOW_STATE_FILE: &str = "gpui-window.json";

/// Safe fallback window width in logical pixels.
pub const DEFAULT_WINDOW_WIDTH: f32 = 1360.0;

/// Safe fallback window height in logical pixels.
pub const DEFAULT_WINDOW_HEIGHT: f32 = 860.0;

/// Minimum restored window width in logical pixels.
pub const MIN_WINDOW_WIDTH: f32 = 480.0;

/// Minimum restored window height in logical pixels.
pub const MIN_WINDOW_HEIGHT: f32 = 360.0;

/// Upper bound on restored window dimensions to reject corrupt values.
pub const MAX_WINDOW_DIMENSION: f32 = 16_384.0;

/// Upper bound on absolute coordinate values when no display list is available.
pub const MAX_ABS_COORDINATE: f32 = 32_768.0;

/// Minimum visible overlap (in logical pixels) required on at least one display.
const MIN_VISIBLE_STRIP_X: f32 = 80.0;
const MIN_VISIBLE_STRIP_Y: f32 = 48.0;

static TMP_NONCE: AtomicU64 = AtomicU64::new(0);

/// Axis-aligned display rectangle in logical pixels used for off-screen clamping.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ViewportRect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

impl ViewportRect {
    pub const fn new(x: f32, y: f32, width: f32, height: f32) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }

    pub fn is_valid(self) -> bool {
        self.x.is_finite()
            && self.y.is_finite()
            && self.width.is_finite()
            && self.height.is_finite()
            && self.width > 0.0
            && self.height > 0.0
    }

    fn from_gpui(bounds: Bounds<Pixels>) -> Self {
        Self {
            x: f32::from(bounds.origin.x),
            y: f32::from(bounds.origin.y),
            width: f32::from(bounds.size.width),
            height: f32::from(bounds.size.height),
        }
    }

    fn centered_fallback(self, maximized: bool) -> SavedWindowBounds {
        let width = DEFAULT_WINDOW_WIDTH
            .min(self.width)
            .max(MIN_WINDOW_WIDTH.min(self.width));
        let height = DEFAULT_WINDOW_HEIGHT
            .min(self.height)
            .max(MIN_WINDOW_HEIGHT.min(self.height));
        let x = self.x + ((self.width - width) * 0.5).max(0.0);
        let y = self.y + ((self.height - height) * 0.5).max(0.0);

        SavedWindowBounds {
            x,
            y,
            width,
            height,
            maximized,
        }
    }
}

/// Serializable window geometry persisted to `<data_dir>/gpui-window.json`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct SavedWindowBounds {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    #[serde(default)]
    pub maximized: bool,
}

impl Default for SavedWindowBounds {
    fn default() -> Self {
        Self {
            x: 0.0,
            y: 0.0,
            width: DEFAULT_WINDOW_WIDTH,
            height: DEFAULT_WINDOW_HEIGHT,
            maximized: false,
        }
    }
}

impl SavedWindowBounds {
    /// Returns `<data_dir>/gpui-window.json`.
    pub fn path(data_dir: &Path) -> PathBuf {
        data_dir.join(WINDOW_STATE_FILE)
    }

    /// Returns true if coordinates and dimensions are finite and within sane bounds.
    pub fn is_valid(&self) -> bool {
        self.x.is_finite()
            && self.y.is_finite()
            && self.width.is_finite()
            && self.height.is_finite()
            && self.width >= MIN_WINDOW_WIDTH
            && self.width <= MAX_WINDOW_DIMENSION
            && self.height >= MIN_WINDOW_HEIGHT
            && self.height <= MAX_WINDOW_DIMENSION
            && self.x.abs() <= MAX_ABS_COORDINATE
            && self.y.abs() <= MAX_ABS_COORDINATE
    }

    /// Sanitizes corrupt, non-finite, non-positive, or extreme coordinates,
    /// falling back to `1360x860` when corrupt and clamping undersized dimensions.
    pub fn sanitized(self) -> Self {
        if !self.x.is_finite()
            || !self.y.is_finite()
            || !self.width.is_finite()
            || !self.height.is_finite()
            || self.width <= 0.0
            || self.height <= 0.0
            || self.width > MAX_WINDOW_DIMENSION
            || self.height > MAX_WINDOW_DIMENSION
            || self.x.abs() > MAX_ABS_COORDINATE
            || self.y.abs() > MAX_ABS_COORDINATE
        {
            return Self {
                maximized: self.maximized,
                ..Self::default()
            };
        }

        Self {
            x: self.x,
            y: self.y,
            width: self.width.clamp(MIN_WINDOW_WIDTH, MAX_WINDOW_DIMENSION),
            height: self.height.clamp(MIN_WINDOW_HEIGHT, MAX_WINDOW_DIMENSION),
            maximized: self.maximized,
        }
    }

    /// Clamps saved bounds against a single display viewport, falling back to a
    /// centered `1360x860` window when completely off-screen or corrupt.
    pub fn clamped_to_viewport(self, viewport: ViewportRect) -> Self {
        if !viewport.is_valid() {
            return self.sanitized();
        }
        self.clamped_to_displays(&[viewport])
    }

    /// Clamps saved bounds against all active displays so unplugging an external
    /// monitor falls back safely to `1360x860` on the primary display.
    pub fn clamped_to_displays(self, displays: &[ViewportRect]) -> Self {
        let valid_displays: Vec<ViewportRect> =
            displays.iter().copied().filter(|d| d.is_valid()).collect();
        if valid_displays.is_empty() {
            return self.sanitized();
        }

        let primary = valid_displays[0];
        if !self.x.is_finite()
            || !self.y.is_finite()
            || !self.width.is_finite()
            || !self.height.is_finite()
            || self.width <= 0.0
            || self.height <= 0.0
            || self.width > MAX_WINDOW_DIMENSION
            || self.height > MAX_WINDOW_DIMENSION
        {
            return primary.centered_fallback(self.maximized);
        }

        let matched = valid_displays.iter().copied().find(|d| {
            let min_x = MIN_VISIBLE_STRIP_X.min(d.width);
            let min_y = MIN_VISIBLE_STRIP_Y.min(d.height);
            let overlap_x = (self.x + self.width).min(d.x + d.width) - self.x.max(d.x);
            let overlap_y = (self.y + self.height).min(d.y + d.height) - self.y.max(d.y);
            overlap_x >= min_x && overlap_y >= min_y
        });

        let Some(display) = matched else {
            return primary.centered_fallback(self.maximized);
        };

        let min_w = MIN_WINDOW_WIDTH.min(display.width);
        let min_h = MIN_WINDOW_HEIGHT.min(display.height);
        let width = self.width.clamp(min_w, display.width);
        let height = self.height.clamp(min_h, display.height);

        let min_visible_x = MIN_VISIBLE_STRIP_X.min(width).min(display.width);
        let x = self.x.clamp(
            display.x + min_visible_x - width,
            display.x + display.width - min_visible_x,
        );
        // Keep the window titlebar reachable on the matched display.
        let max_y =
            (display.y + display.height - MIN_VISIBLE_STRIP_Y.min(display.height)).max(display.y);
        let y = self.y.clamp(display.y, max_y);

        Self {
            x,
            y,
            width,
            height,
            maximized: self.maximized,
        }
    }

    /// Captures `SavedWindowBounds` from a live GPUI `WindowBounds`.
    pub fn from_gpui(window_bounds: WindowBounds) -> Self {
        let bounds = window_bounds.get_bounds();
        let maximized = matches!(window_bounds, WindowBounds::Maximized(_));
        Self {
            x: f32::from(bounds.origin.x),
            y: f32::from(bounds.origin.y),
            width: f32::from(bounds.size.width),
            height: f32::from(bounds.size.height),
            maximized,
        }
        .sanitized()
    }

    /// Converts these bounds into GPUI `WindowBounds`, clamping against connected displays.
    pub fn to_gpui(self, cx: &App) -> WindowBounds {
        let displays: Vec<ViewportRect> = cx
            .displays()
            .into_iter()
            .map(|d| ViewportRect::from_gpui(d.bounds()))
            .collect();

        let resolved = self.clamped_to_displays(&displays);
        let rect = Bounds {
            origin: point(px(resolved.x), px(resolved.y)),
            size: size(px(resolved.width), px(resolved.height)),
        };

        if resolved.maximized {
            WindowBounds::Maximized(rect)
        } else {
            WindowBounds::Windowed(rect)
        }
    }

    /// Loads `<data_dir>/gpui-window.json` if present and valid, returning `None`
    /// when missing or unreadable/corrupt.
    pub fn load(data_dir: &Path) -> Option<Self> {
        let path = Self::path(data_dir);
        let bytes = match fs::read(&path) {
            Ok(bytes) => bytes,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return None,
            Err(err) => {
                tracing::warn!("failed to read {}: {err}", path.display());
                return None;
            }
        };

        match serde_json::from_slice::<Self>(&bytes) {
            Ok(parsed) => Some(parsed.sanitized()),
            Err(err) => {
                tracing::warn!("ignoring corrupt window state {}: {err}", path.display());
                None
            }
        }
    }

    /// Loads `<data_dir>/gpui-window.json`, falling back to `1360x860` on missing or corrupt data.
    pub fn load_or_default(data_dir: &Path) -> Self {
        Self::load(data_dir).unwrap_or_default()
    }

    /// Loads GPUI `WindowBounds` from `<data_dir>/gpui-window.json`, centering a
    /// `1360x860` window when no valid state file exists yet.
    pub fn load_gpui_bounds(data_dir: &Path, cx: &App) -> WindowBounds {
        match Self::load(data_dir) {
            Some(saved) => saved.to_gpui(cx),
            None => WindowBounds::Windowed(Bounds::centered(
                None,
                size(px(DEFAULT_WINDOW_WIDTH), px(DEFAULT_WINDOW_HEIGHT)),
                cx,
            )),
        }
    }

    /// Atomically persists these bounds to `<data_dir>/gpui-window.json` via tmp+rename.
    pub fn save(&self, data_dir: &Path) -> Result<()> {
        fs::create_dir_all(data_dir)
            .with_context(|| format!("creating window state directory {}", data_dir.display()))?;

        let clean = self.sanitized();
        let mut payload =
            serde_json::to_vec_pretty(&clean).context("serializing SavedWindowBounds")?;
        payload.push(b'\n');

        atomic_save(data_dir, WINDOW_STATE_FILE, &payload)
    }
}

fn atomic_save(data_dir: &Path, name: &str, payload: &[u8]) -> Result<()> {
    let dest = data_dir.join(name);
    let pid = std::process::id();
    let seq = TMP_NONCE.fetch_add(1, Ordering::Relaxed);
    let tmp = data_dir.join(format!(".{name}.{pid}.{seq}.tmp"));

    let write_result = (|| -> Result<()> {
        let mut file = File::create(&tmp)
            .with_context(|| format!("creating temporary file {}", tmp.display()))?;
        file.write_all(payload)
            .with_context(|| format!("writing temporary file {}", tmp.display()))?;
        file.sync_all()
            .with_context(|| format!("syncing temporary file {}", tmp.display()))?;
        drop(file);

        fs::rename(&tmp, &dest)
            .with_context(|| format!("renaming {} to {}", tmp.display(), dest.display()))?;
        Ok(())
    })();

    if write_result.is_err() {
        let _ = fs::remove_file(&tmp);
    }

    write_result
}

const WINDOWS: &str = "gpui-windows.json";

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum WindowTarget {
    #[default]
    Home,
    Project(String),
    Session {
        machine: String,
        session: String,
    },
}
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct SavedWorkspace {
    pub main: bool,
    pub target: WindowTarget,
    pub bounds: Option<SavedWindowBounds>,
    /// GPUI's opaque native archive includes the macOS Space.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub native_state: Option<Vec<u8>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub space: Option<uuid::Uuid>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project: Option<String>,
}

impl SavedWorkspace {
    pub fn save_all(dir: &Path, windows: &[Self]) -> Result<()> {
        atomic_save(dir, WINDOWS, &serde_json::to_vec(windows)?)
    }

    pub fn restore(dir: &Path, enabled: bool) -> Vec<Self> {
        let mut main = Self {
            main: true,
            bounds: enabled.then(|| SavedWindowBounds::load(dir)).flatten(),
            ..Self::default()
        };
        if !enabled {
            return vec![main];
        }
        let legacy_path = dir.join("windows.json");
        let native_path = dir.join(WINDOWS);
        let modified = |path: &Path| fs::metadata(path).and_then(|m| m.modified()).ok();
        let geometry_path = dir.join(".window-state.json");
        let newer = modified(&legacy_path) > modified(&native_path)
            && modified(&geometry_path) > modified(&native_path);
        let native = fs::read(&native_path)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Vec<Self>>(&bytes).ok());
        if !newer && let Some(windows) = native {
            return if windows.is_empty() {
                vec![main]
            } else {
                windows
            };
        }
        // The former desktop stored UTF-8 project names as hex in window labels.
        #[derive(Deserialize)]
        struct Legacy {
            open: bool,
            #[serde(default)]
            desktop: serde_json::Value,
        }
        let legacy = fs::read(dir.join("windows.json"))
            .ok()
            .and_then(|bytes| {
                serde_json::from_slice::<std::collections::BTreeMap<String, Legacy>>(&bytes).ok()
            })
            .unwrap_or_default();
        let geometry = fs::read(geometry_path)
            .ok()
            .and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok())
            .unwrap_or_default();
        if (legacy.is_empty() || !geometry.is_object())
            && let Some(windows) = native
        {
            return if windows.is_empty() {
                vec![main]
            } else {
                windows
            };
        }
        let bounds = |label: &str| {
            let value = geometry.get(label)?;
            let mut rect: SavedWindowBounds = serde_json::from_value(value.clone()).ok()?;
            if rect.maximized
                && let (Some(x), Some(y)) = (value["prev_x"].as_i64(), value["prev_y"].as_i64())
            {
                rect.x = x as f32;
                rect.y = y as f32;
            }
            #[cfg(target_os = "macos")]
            {
                unsafe extern "C" {
                    fn beep_screen_scale(x: f64, y: f64) -> f64;
                }
                // SAFETY: startup runs on the AppKit thread and passes only scalar coordinates.
                let scale = unsafe {
                    beep_screen_scale(
                        f64::from(rect.x + rect.width / 2.),
                        f64::from(rect.y + rect.height / 2.),
                    )
                } as f32;
                rect.x /= scale;
                rect.y /= scale;
                rect.width /= scale;
                rect.height /= scale;
            }
            (rect.width > 0. && rect.height > 0.).then(|| rect.sanitized())
        };
        let space = |state: &Legacy| state.desktop.as_str()?.parse().ok();
        main.bounds = bounds("center").or(main.bounds);
        main.space = legacy.get("center").and_then(space);
        let mut windows = Vec::new();
        for (label, state) in &legacy {
            if !state.open {
                continue;
            }
            let Some(hex) = label.strip_prefix("project-") else {
                continue;
            };
            if hex.is_empty() || !hex.len().is_multiple_of(2) || !hex.is_ascii() {
                continue;
            }
            let bytes = (0..hex.len())
                .step_by(2)
                .map(|i| u8::from_str_radix(&hex[i..i + 2], 16))
                .collect::<Result<Vec<_>, _>>();
            if let Ok(bytes) = bytes
                && let Ok(name) = String::from_utf8(bytes)
            {
                windows.push(Self {
                    target: WindowTarget::Project(name),
                    bounds: bounds(label),
                    space: space(state),
                    ..Self::default()
                });
            }
        }
        if windows.is_empty() || legacy.get("center").is_none_or(|entry| entry.open) {
            windows.insert(0, main)
        }
        if let Some(native) = native {
            for saved in native {
                if !matches!(saved.target, WindowTarget::Session { .. }) {
                    continue;
                }
                if let Some(window)=windows.iter_mut().find(|w| {
                    (saved.main && w.main) || (!saved.main && !w.main && matches!(&w.target,WindowTarget::Project(name) if Some(name)==saved.project.as_ref()))
                }) {
                    window.target=saved.target;
                    window.project=saved.project;
                }
            }
        }
        windows
    }
}

#[cfg(test)]
mod tests {
    use super::{
        DEFAULT_WINDOW_HEIGHT, DEFAULT_WINDOW_WIDTH, MIN_WINDOW_HEIGHT, MIN_WINDOW_WIDTH,
        SavedWindowBounds, ViewportRect, WINDOW_STATE_FILE,
    };

    #[test]
    #[cfg(not(target_os = "macos"))]
    fn imports_geometry_and_spaces_by_window_label() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path();
        std::fs::write(dir.join("windows.json"),r#"{"center":{"open":true},"project-61":{"open":true,"desktop":"00000000-0000-0000-0000-000000000001"}}"#).unwrap();
        std::fs::write(dir.join(".window-state.json"),r#"{"center":{"x":90,"y":50,"width":800,"height":600},"project-61":{"x":-1100,"y":80,"width":1000,"height":700}}"#).unwrap();
        let saved = super::SavedWorkspace::restore(dir, true);
        assert_eq!(saved[0].bounds.unwrap().x, 90.);
        assert_eq!(saved[1].bounds.unwrap().x, -1100.);
        assert_eq!(saved[1].space, Some(uuid::Uuid::from_u128(1)));
    }

    #[test]
    fn imports_open_projects_once_and_respects_closed_windows() {
        use super::{SavedWorkspace, WindowTarget};
        let root = tempfile::tempdir().unwrap();
        let dir = root.path();
        std::fs::write(dir.join("windows.json"),r#"{"center":{"open":false},"project-612f62":{"open":true},"project-63":{"open":false},"project-xx":{"open":true}}"#).unwrap();
        let mut saved = SavedWorkspace::restore(dir, true);
        assert_eq!(saved.len(), 1);
        assert_eq!(saved[0].target, WindowTarget::Project("a/b".into()));
        assert!(SavedWorkspace::restore(dir, false)[0].main);
        saved.push(SavedWorkspace {
            main: true,
            bounds: Some(SavedWindowBounds::default()),
            native_state: Some(vec![1, 2, 3]),
            space: None,
            project: None,
            target: WindowTarget::Session {
                machine: "machine".into(),
                session: "chat".into(),
            },
        });
        SavedWorkspace::save_all(dir, &saved).unwrap();
        assert_eq!(SavedWorkspace::restore(dir, true), saved);
        SavedWorkspace::save_all(dir, &[]).unwrap();
        assert_eq!(
            SavedWorkspace::restore(dir, true),
            vec![SavedWorkspace {
                main: true,
                ..Default::default()
            }]
        );
    }

    #[test]
    fn native_state_stays_with_its_window_and_old_records_still_load() {
        use super::{SavedWorkspace, WINDOWS, WindowTarget};
        let root = tempfile::tempdir().unwrap();
        let dir = root.path();
        std::fs::write(
            dir.join(WINDOWS),
            r#"[{"main":true,"target":"Home","bounds":null}]"#,
        )
        .unwrap();
        let mut windows = SavedWorkspace::restore(dir, true);
        assert!(windows[0].native_state.is_none());
        windows[0].native_state = Some(vec![1, 2]);
        windows.push(SavedWorkspace {
            target: WindowTarget::Project("example".into()),
            native_state: Some(vec![3, 4]),
            ..Default::default()
        });
        SavedWorkspace::save_all(dir, &windows).unwrap();
        assert_eq!(SavedWorkspace::restore(dir, true), windows);
        assert!(
            SavedWorkspace::restore(dir, false)[0]
                .native_state
                .is_none()
        );
    }

    #[test]
    fn roundtrips_window_bounds_atomically_with_no_leftover_tmp() {
        let dir = tempfile::tempdir().expect("tempdir");
        let original = SavedWindowBounds {
            x: 140.0,
            y: 90.0,
            width: 1440.0,
            height: 900.0,
            maximized: true,
        };

        original.save(dir.path()).expect("save succeeds");
        assert!(dir.path().join(WINDOW_STATE_FILE).is_file());

        let entries: Vec<_> = std::fs::read_dir(dir.path())
            .expect("read_dir")
            .filter_map(Result::ok)
            .collect();
        assert_eq!(entries.len(), 1);

        let loaded = SavedWindowBounds::load(dir.path()).expect("loaded");
        assert_eq!(loaded, original);
    }

    #[test]
    fn corrupt_json_and_missing_files_fall_back_to_1280x820() {
        let dir = tempfile::tempdir().expect("tempdir");
        assert_eq!(SavedWindowBounds::load(dir.path()), None);
        assert_eq!(
            SavedWindowBounds::load_or_default(dir.path()),
            SavedWindowBounds::default()
        );

        std::fs::write(dir.path().join(WINDOW_STATE_FILE), b"{not valid json")
            .expect("write corrupt file");
        assert_eq!(SavedWindowBounds::load(dir.path()), None);
        let fallback = SavedWindowBounds::load_or_default(dir.path());
        assert_eq!(fallback.width, DEFAULT_WINDOW_WIDTH);
        assert_eq!(fallback.height, DEFAULT_WINDOW_HEIGHT);
    }

    #[test]
    fn invalid_or_offscreen_coordinates_fall_back_to_1280x820() {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::write(
            dir.path().join(WINDOW_STATE_FILE),
            r#"{"x": -999999.0, "y": 20.0, "width": -100.0, "height": 0.0, "maximized": false}"#,
        )
        .expect("write out-of-range bounds");

        let loaded = SavedWindowBounds::load_or_default(dir.path());
        assert_eq!(loaded.width, DEFAULT_WINDOW_WIDTH);
        assert_eq!(loaded.height, DEFAULT_WINDOW_HEIGHT);

        let primary = ViewportRect::new(0.0, 0.0, 1920.0, 1080.0);
        let offscreen = SavedWindowBounds {
            x: 3800.0,
            y: 100.0,
            width: 1200.0,
            height: 800.0,
            maximized: false,
        };
        let clamped = offscreen.clamped_to_viewport(primary);
        assert_eq!(clamped.width, DEFAULT_WINDOW_WIDTH);
        assert_eq!(clamped.height, DEFAULT_WINDOW_HEIGHT);
        assert_eq!(clamped.x, (1920.0 - DEFAULT_WINDOW_WIDTH) * 0.5);
        assert_eq!(clamped.y, (1080.0 - DEFAULT_WINDOW_HEIGHT) * 0.5);
    }

    #[test]
    fn clamps_undersized_and_oversized_bounds_within_matched_display() {
        let displays = [
            ViewportRect::new(0.0, 0.0, 1920.0, 1080.0),
            ViewportRect::new(1920.0, 0.0, 1600.0, 900.0),
        ];

        let secondary_window = SavedWindowBounds {
            x: 2000.0,
            y: -40.0,
            width: 240.0,
            height: 1800.0,
            maximized: false,
        };
        let clamped = secondary_window.clamped_to_displays(&displays);
        assert_eq!(clamped.width, MIN_WINDOW_WIDTH);
        assert_eq!(clamped.height, 900.0);
        assert_eq!(clamped.x, 2000.0);
        assert_eq!(clamped.y, 0.0);

        let tiny = SavedWindowBounds {
            x: 10.0,
            y: 10.0,
            width: 100.0,
            height: 100.0,
            maximized: false,
        }
        .sanitized();
        assert_eq!(tiny.width, MIN_WINDOW_WIDTH);
        assert_eq!(tiny.height, MIN_WINDOW_HEIGHT);
    }
}
