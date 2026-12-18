//! Native GPUI desktop application entrypoint for Beep.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use anyhow::Result;
use beep_app::events::{FnSink, SharedSink};
use beep_app::state::StartSessionRequest;
use beep_app::{AppController, AppEvent, AppPaths, ControllerHandle};
use beep_gpui::bar_window::{QuickBar, QuickBarEvent, quick_bar_window_options};
use beep_gpui::bench;
use beep_gpui::platform::{
    APART_APP_ID, AUTOSTART_ARG, DEFAULT_APP_ID, HotkeyManager, SavedWindowBounds, TrayAction,
    TrayController, acquire_single_instance,
};
use beep_gpui::theme::apply_beep_theme;
use beep_gpui::workspace::BeepWorkspace;
use gpui_kit::{
    AnyWindowHandle, App, AppContext as _, Entity, KeyBinding, Menu, MenuItem, TitlebarOptions,
    WindowBackgroundAppearance, WindowOptions, actions, point, px,
};
use tokio::sync::mpsc;

actions!(beep, [Quit, CloseWindow]);

type LiveWindowSlot = Rc<RefCell<Option<(AnyWindowHandle, Entity<BeepWorkspace>)>>>;

#[derive(Default)]
struct QuickBarState {
    handle: Option<AnyWindowHandle>,
    opening: bool,
}

type QuickBarSlot = Rc<RefCell<QuickBarState>>;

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

fn activate_main_window(live_slot: &LiveWindowSlot, cx: &mut App) {
    cx.activate(true);
    if let Some((window_handle, _)) = live_slot.borrow().as_ref().cloned() {
        let _ = window_handle.update(cx, |_, window, _| {
            window.activate_window();
        });
    }
}

fn handle_tray_action(action: TrayAction, live_slot: &LiveWindowSlot, cx: &mut App) {
    match action {
        TrayAction::Open => {
            activate_main_window(live_slot, cx);
        }
        TrayAction::NewSession => {
            activate_main_window(live_slot, cx);
            if let Some((_, workspace)) = live_slot.borrow().as_ref().cloned() {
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

fn handle_quick_bar_event(
    event: QuickBarEvent,
    bar_handle: AnyWindowHandle,
    controller: &ControllerHandle,
    live_slot: &LiveWindowSlot,
    bar_slot: &QuickBarSlot,
    cx: &mut App,
) {
    {
        let mut state = bar_slot.borrow_mut();
        if state.handle == Some(bar_handle) {
            state.handle = None;
        }
        state.opening = false;
    }

    match event {
        QuickBarEvent::Machine(id) => {
            activate_main_window(live_slot, cx);
            if let Some((_, workspace)) = live_slot.borrow().as_ref().cloned() {
                workspace.update(cx, |ws, cx| ws.open_machine_view(id, cx));
            }
        }
        QuickBarEvent::Setting(section) => {
            activate_main_window(live_slot, cx);
            if let Some((_, workspace)) = live_slot.borrow().as_ref().cloned() {
                workspace.update(cx, |ws, cx| ws.open_settings_section(section, cx));
            }
        }
        QuickBarEvent::OpenSession {
            machine_id,
            session_id,
        } => {
            activate_main_window(live_slot, cx);
            if let Some((_, workspace)) = live_slot.borrow().as_ref().cloned() {
                workspace.update(cx, |ws, cx| {
                    ws.select_session(machine_id, session_id, cx);
                });
            } else {
                controller.select_session(machine_id, session_id);
            }
        }
        QuickBarEvent::StartPrompt(prompt) => {
            activate_main_window(live_slot, cx);
            if let Some((_, workspace)) = live_slot.borrow().as_ref().cloned() {
                workspace.update(cx, |ws, cx| {
                    ws.start_prompt_from_quick_bar(prompt, cx);
                });
            } else {
                let project_id = controller.projects().into_iter().next().map(|p| p.id);
                controller.start_session(StartSessionRequest {
                    machine_id: String::new(),
                    project_id,
                    cwd: None,
                    agent: "claude".to_owned(),
                    model: None,
                    prompt,
                    images: Vec::new(),
                });
            }
        }
        QuickBarEvent::OpenMainWindow => {
            activate_main_window(live_slot, cx);
        }
        QuickBarEvent::Dismiss => {}
    }

    cx.spawn(async move |cx| {
        cx.update(|cx| {
            let _ = bar_handle.update(cx, |_, window, _| {
                window.remove_window();
            });
        });
    })
    .detach();
}

fn toggle_quick_bar(
    controller: &ControllerHandle,
    live_slot: &LiveWindowSlot,
    bar_slot: &QuickBarSlot,
    cx: &mut App,
) {
    let existing = bar_slot.borrow().handle;
    if let Some(bar_handle) = existing {
        if bar_handle
            .update(cx, |_, window, _| {
                window.remove_window();
            })
            .is_ok()
        {
            let mut state = bar_slot.borrow_mut();
            state.handle = None;
            state.opening = false;
            return;
        }
        bar_slot.borrow_mut().handle = None;
    }

    if bar_slot.borrow().opening {
        return;
    }
    bar_slot.borrow_mut().opening = true;

    let sessions = controller.sessions();
    let options = quick_bar_window_options(cx);
    let controller_for_bar = controller.clone();
    let live_for_bar = Rc::clone(live_slot);
    let bar_slot_for_build = Rc::clone(bar_slot);

    cx.activate(true);
    let open_task = gpui_kit::open_window(options, cx, move |window, cx| {
        let bar_handle = window.window_handle();
        {
            let mut state = bar_slot_for_build.borrow_mut();
            state.handle = Some(bar_handle);
            state.opening = false;
        }

        let bar = cx.new(|cx| QuickBar::new(sessions, window, cx));
        bar.update(cx, |bar, cx| {
            bar.set_machines(controller_for_bar.machines(), cx)
        });
        let bar_slot_for_events = Rc::clone(&bar_slot_for_build);
        cx.subscribe(&bar, move |_bar, event: &QuickBarEvent, cx| {
            handle_quick_bar_event(
                event.clone(),
                bar_handle,
                &controller_for_bar,
                &live_for_bar,
                &bar_slot_for_events,
                cx,
            );
        })
        .detach();

        bar
    });

    let bar_slot_for_done = Rc::clone(bar_slot);
    cx.spawn(async move |_cx| {
        if let Err(err) = open_task.await {
            bar_slot_for_done.borrow_mut().opening = false;
            tracing::warn!("failed to open Quick Bar window: {err:#}");
        }
    })
    .detach();
}

fn main() -> Result<()> {
    if let Some(status) = beep_app::mcp_command::run(std::env::args_os().skip(1)) {
        std::process::exit(status);
    }

    init_tracing();
    let flags = parse_cli_flags();

    if flags.bench {
        bench::run()?;
        return Ok(());
    }

    let _single_instance = if flags.preview {
        None
    } else {
        let app_id = if flags.apart {
            APART_APP_ID
        } else {
            DEFAULT_APP_ID
        };
        match acquire_single_instance(app_id) {
            Ok(Some(guard)) => Some(guard),
            Ok(None) => {
                tracing::info!("another Beep instance ({app_id}) is already running; exiting");
                return Ok(());
            }
            Err(err) => {
                tracing::warn!("single-instance lock unavailable for {app_id}: {err:#}");
                None
            }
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
            let preferences = beep_gpui::workspace::DesktopPreferences::load(&data_dir);
            apply_beep_theme(preferences.dark, cx);

            cx.on_action(|_: &Quit, cx| cx.quit());
            cx.on_action(|_: &CloseWindow, cx| {
                if let Some(window) = cx.active_window() {
                    let _ = window.update(cx, |_, window, _| window.remove_window());
                }
            });
            cx.on_window_closed(|cx, _window_id| {
                if cx.windows().is_empty() {
                    cx.quit();
                }
            })
            .detach();
            cx.bind_keys([
                KeyBinding::new("cmd-q", Quit, None),
                KeyBinding::new("ctrl-q", Quit, None),
                KeyBinding::new("cmd-w", CloseWindow, None),
            ]);
            cx.set_menus(vec![
                Menu::new("Beep").items([MenuItem::action("Quit Beep", Quit)]),
                Menu::new("Window").items([MenuItem::action("Close Window", CloseWindow)]),
            ]);

            let window_bounds = if preferences.window_restoration {
                SavedWindowBounds::load_gpui_bounds(&data_dir, cx)
            } else {
                SavedWindowBounds::default().to_gpui(cx)
            };
            let options = WindowOptions {
                window_bounds: Some(window_bounds),
                titlebar: Some(TitlebarOptions {
                    title: Some("Beep".into()),
                    appears_transparent: true,
                    traffic_light_position: Some(point(px(14.0), px(12.0))),
                }),
                window_background: WindowBackgroundAppearance::Opaque,
                ..WindowOptions::default()
            };

            let rx = events_rx
                .take()
                .expect("application run closure executes once");
            let controller_for_workspace = controller.clone();
            let live_window: LiveWindowSlot = Rc::new(RefCell::new(None));
            let quick_bar_window: QuickBarSlot = Rc::new(RefCell::new(QuickBarState::default()));

            let open_task = gpui_kit::open_window(options, cx, move |window, cx| {
                cx.new(|cx| BeepWorkspace::new(controller_for_workspace, rx, window, cx))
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

            match TrayController::start() {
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
                    let bar_slot = Rc::clone(&quick_bar_window);
                    let hotkey_controller = controller.clone();
                    cx.spawn(async move |cx| {
                        while let Some(event) = hotkey_rx.recv().await {
                            if !hotkey_manager.is_toggle_pressed(event) {
                                continue;
                            }
                            cx.update(|cx| {
                                toggle_quick_bar(&hotkey_controller, &live_slot, &bar_slot, cx);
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
