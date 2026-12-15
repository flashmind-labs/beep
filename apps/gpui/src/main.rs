//! Native GPUI desktop application entrypoint for Beep.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use anyhow::Result;
use beep_app::events::{FnSink, SharedSink};
use beep_app::{AppController, AppEvent, AppPaths};
use beep_gpui::bench;
use beep_gpui::platform::{
    APART_APP_ID, AUTOSTART_ARG, DEFAULT_APP_ID, HotkeyManager, SavedWindowBounds, TrayAction,
    TrayController, acquire_single_instance,
};
use beep_gpui::theme::apply_beep_theme;
use beep_gpui::workspace::BeepWorkspace;
use gpui_kit::{
    AnyWindowHandle, App, AppContext as _, Entity, TitlebarOptions, WindowBackgroundAppearance,
    WindowOptions, point, px,
};
use tokio::sync::mpsc;

type LiveWindowSlot = Rc<RefCell<Option<(AnyWindowHandle, Entity<BeepWorkspace>)>>>;

#[derive(Debug, Default)]
struct CliFlags {
    apart: bool,
    preview: bool,
    bench: bool,
    login: bool,
}

fn parse_cli_flags() -> CliFlags {
    let mut flags = CliFlags::default();
    for arg in std::env::args().skip(1) {
        match arg.as_str() {
            "--apart" => flags.apart = true,
            "--preview" => flags.preview = true,
            "--bench" => flags.bench = true,
            arg if arg == AUTOSTART_ARG => flags.login = true,
            _ => {}
        }
    }
    flags
}

fn init_tracing() {
    let filter = tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| {
        tracing_subscriber::EnvFilter::new("warn,beep_gpui=info,beep_app=info")
    });
    let _ = tracing_subscriber::fmt().with_env_filter(filter).try_init();
}

fn handle_tray_action(action: TrayAction, live_slot: &LiveWindowSlot, cx: &mut App) {
    match action {
        TrayAction::Open => {
            cx.activate(true);
            if let Some((window_handle, _)) = live_slot.borrow().as_ref().cloned() {
                let _ = window_handle.update(cx, |_, window, _| {
                    window.activate_window();
                });
            }
        }
        TrayAction::NewSession => {
            cx.activate(true);
            if let Some((window_handle, workspace)) = live_slot.borrow().as_ref().cloned() {
                let _ = window_handle.update(cx, |_, window, _| {
                    window.activate_window();
                });
                workspace.update(cx, |ws, cx| {
                    ws.enter_new_session_mode(None, cx);
                });
            }
        }
        TrayAction::Quit => {
            cx.quit();
        }
    }
}

fn main() -> Result<()> {
    init_tracing();
    let flags = parse_cli_flags();

    if flags.bench {
        bench::run()?;
        return Ok(());
    }

    let app_id = if flags.apart {
        APART_APP_ID
    } else {
        DEFAULT_APP_ID
    };
    let _single_instance = match acquire_single_instance(app_id) {
        Ok(Some(guard)) => Some(guard),
        Ok(None) => {
            tracing::info!("another Beep instance ({app_id}) is already running; exiting");
            return Ok(());
        }
        Err(err) => {
            tracing::warn!("single-instance lock unavailable for {app_id}: {err:#}");
            None
        }
    };

    if flags.login {
        tracing::info!("started Beep via OS login autostart");
    }

    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;

    let paths = if flags.preview {
        AppPaths::new(std::env::temp_dir().join("beep-gpui-preview"))?
    } else {
        AppPaths::desktop_default(flags.apart)?
    };
    let data_dir = paths.root().to_path_buf();

    let (tx, rx) = mpsc::unbounded_channel::<AppEvent>();
    let sink: SharedSink = Arc::new(FnSink(move |event| {
        let _ = tx.send(event);
    }));

    let controller = if flags.preview {
        AppController::start_offline_preview(paths, sink, runtime.handle().clone())?
    } else {
        AppController::start(paths, sink, runtime.handle().clone())?
    };

    let mut events_rx = Some(rx);

    gpui_kit::application()
        .with_assets(gpui_kit::assets::Assets)
        .run(move |cx| {
            gpui_kit::init(cx);
            apply_beep_theme(true, cx);

            let window_bounds = SavedWindowBounds::load_gpui_bounds(&data_dir, cx);
            let options = WindowOptions {
                window_bounds: Some(window_bounds),
                titlebar: Some(TitlebarOptions {
                    title: Some("Beep".into()),
                    appears_transparent: true,
                    traffic_light_position: Some(point(px(12.0), px(12.0))),
                }),
                window_background: WindowBackgroundAppearance::Opaque,
                ..WindowOptions::default()
            };

            let rx = events_rx
                .take()
                .expect("application run closure executes once");
            let controller = controller.clone();
            let live_window: LiveWindowSlot = Rc::new(RefCell::new(None));

            let open_task = gpui_kit::open_window(options, cx, move |window, cx| {
                cx.new(|cx| BeepWorkspace::new(controller, rx, window, cx))
            });

            {
                let live_slot = Rc::clone(&live_window);
                cx.spawn(async move |_cx| match open_task.await {
                    Ok(handles) => {
                        *live_slot.borrow_mut() = Some(handles);
                    }
                    Err(err) => {
                        tracing::error!("failed to open primary Beep window: {err:#}");
                    }
                })
                .detach();
            }

            match TrayController::new() {
                Ok((tray_controller, mut tray_rx)) => {
                    let live_slot = Rc::clone(&live_window);
                    cx.spawn(async move |cx| {
                        let _tray_guard = tray_controller;
                        while let Some(action) = tray_rx.recv().await {
                            cx.update(|cx| {
                                handle_tray_action(action, &live_slot, cx);
                            });
                        }
                    })
                    .detach();
                }
                Err(err) => {
                    tracing::warn!(
                        "system tray unavailable; continuing without tray icon: {err:#}"
                    );
                }
            }

            match HotkeyManager::new(None) {
                Ok((hotkey_manager, mut hotkey_rx)) => {
                    let live_slot = Rc::clone(&live_window);
                    cx.spawn(async move |cx| {
                        while let Some(event) = hotkey_rx.recv().await {
                            if !hotkey_manager.is_toggle_pressed(event) {
                                continue;
                            }
                            cx.update(|cx| {
                                handle_tray_action(TrayAction::Open, &live_slot, cx);
                            });
                        }
                    })
                    .detach();
                }
                Err(err) => {
                    tracing::warn!(
                        "global hotkey unavailable; continuing without global shortcut: {err:#}"
                    );
                }
            }
        });

    drop(runtime);
    Ok(())
}
