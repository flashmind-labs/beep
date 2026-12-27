//! Beep desktop. A tray app whose bar opens on a double tap of Option.

mod agents;
mod backend;
mod bar;
mod center;
mod chat;
mod host;
mod machines;
mod navigation;
mod platform;
mod plugins;
mod quit;
mod report;
#[cfg(test)]
#[path = "../../../../crates/app/src/tests/scratch_home.rs"]
mod scratch_home;
mod store;
mod tray;
mod web_only;

use agents::artifacts;
#[cfg(desktop)]
use beep_node::machine::service::logs::Logs;
#[cfg(desktop)]
use metrics_exporter_prometheus::PrometheusHandle;
use std::sync::Arc;
#[cfg(target_os = "macos")]
use tauri::ActivationPolicy;
use tauri::{App, Manager, RunEvent, WindowEvent, webview::PageLoadEvent};
#[cfg(desktop)]
use tauri_plugin_autostart::{MacosLauncher, ManagerExt};
#[cfg(desktop)]
use tauri_plugin_window_state::StateFlags;

#[cfg(desktop)]
const WINDOW_GEOMETRY: StateFlags = StateFlags::POSITION
    .union(StateFlags::SIZE)
    .union(StateFlags::MAXIMIZED);

/// Passed to Beep when it starts as a login item, so it stays in the tray.
#[cfg(desktop)]
const LOGIN_ARG: &str = "--login";

/// Builds Tauri's Tokio runtime with bounded worker and blocking pools so
/// bursts of sync or git work do not leave dozens of threads and malloc arenas
/// resident.
fn build_runtime() -> tokio::runtime::Runtime {
    #[cfg(desktop)]
    let (max_workers, max_blocking) = (4usize, 16usize);
    #[cfg(mobile)]
    let (max_workers, max_blocking) = (2usize, 8usize);

    let workers = std::thread::available_parallelism()
        .map(usize::from)
        .unwrap_or(max_workers)
        .clamp(2, max_workers);
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(workers)
        .max_blocking_threads(max_blocking)
        .thread_keep_alive(std::time::Duration::from_secs(5))
        .enable_all()
        .build()
        .expect("desktop Tokio runtime")
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    // An agent running the app as its Beep MCP server: no window, no log.
    #[cfg(desktop)]
    if let Some(status) = beep_app::machines::mcp_command::run(std::env::args_os().skip(1)) {
        std::process::exit(status);
    }

    let context = tauri::generate_context!();
    // SAFETY: nothing else runs yet; Tauri starts its threads below.
    #[cfg(all(unix, desktop))]
    if let Some(refresh) = unsafe { platform::login_path::adopt(&context.config().identifier) } {
        std::thread::spawn(move || refresh.run());
    }

    // Bound Tokio's worker and blocking pools before Tauri initializes its
    // default runtime (which defaults to `num_cpus` workers and 512 blocking
    // threads, inflating stacks and per-thread malloc arenas).
    let owned_runtime = build_runtime();
    tauri::async_runtime::set(owned_runtime.handle().clone());

    // The main thread builds the app and runs setup, callbacks and sync commands:
    // it stays inside the runtime so anything they build can spawn.
    let runtime = tauri::async_runtime::handle();
    let _entered = runtime.inner().enter();

    let _log = platform::logfile::start();
    log::info!("Beep {} starting", env!("CARGO_PKG_VERSION"));
    platform::startup::stage("main");
    // Made beside the app's start, off the main thread: see `diagnostics::install`.
    #[cfg(desktop)]
    let recorder = std::thread::spawn(beep_node::link::diagnostics::install);
    let builder = tauri::Builder::default();
    #[cfg(desktop)]
    let builder = builder
        .manage(chat::dictation::Dictations::default())
        .manage(chat::voice::Voices::default())
        .manage(Arc::new(chat::local_dictation::LocalDictation::default()))
        .manage(chat::mic_media::system());
    #[cfg(target_os = "windows")]
    let builder = builder.plugin(tauri_plugin_single_instance::init(|app, _, _| {
        if let Err(e) = center::open(app) {
            log::warn!("opening the existing window: {e}");
        }
    }));
    #[cfg(all(target_os = "macos", feature = "sparkle"))]
    let builder = if cfg!(debug_assertions) {
        builder
    } else {
        builder.plugin(tauri_plugin_sparkle_updater::init())
    };
    #[cfg(all(desktop, not(target_os = "macos")))]
    let builder = builder.plugin(tauri_plugin_updater::Builder::new().build());
    #[cfg(desktop)]
    let builder = builder.plugin(tauri_plugin_autostart::init(
        MacosLauncher::LaunchAgent,
        Some(vec![LOGIN_ARG]),
    ));
    // Command center windows open where they were last, on a screen still
    // attached; the bar places itself.
    #[cfg(desktop)]
    let builder = builder.plugin(
        tauri_plugin_window_state::Builder::new()
            .with_state_flags(WINDOW_GEOMETRY)
            .with_filter(center::is_center)
            .build(),
    );
    // The camera that scans the pairing QR code.
    #[cfg(target_os = "ios")]
    let builder = builder.plugin(tauri_plugin_barcode_scanner::init());
    #[cfg(target_os = "android")]
    let builder = builder.plugin(tauri_plugin_qr_scan::init());
    // The tick of a board lane settling on a card.
    #[cfg(mobile)]
    let builder = builder.plugin(tauri_plugin_haptics::init());
    #[cfg(not(target_os = "macos"))]
    let builder = builder.plugin(tauri_plugin_notification::init());
    builder
        .plugin(tauri_plugin_opener::init())
        .manage(Arc::new(quit::Quitting::default()))
        .manage(Arc::new(chat::clipboard::ImageClipboard::default()))
        .register_asynchronous_uri_scheme_protocol(navigation::SCHEME, |ctx, request, responder| {
            artifacts::serve_uri(ctx.app_handle(), request, responder);
        })
        .setup(move |app| {
            #[cfg(desktop)]
            let started = setup(app, recorder);
            #[cfg(mobile)]
            let started = setup(app);
            Ok(started?)
        })
        .on_page_load(|webview, payload| {
            if matches!(payload.event(), PageLoadEvent::Started)
                && let Some(app) = webview.try_state::<beep_app::App>()
            {
                beep_app::reloaded(&app, webview.label());
            }
            bar::zoom::on_load(webview);
            if matches!(payload.event(), PageLoadEvent::Finished) {
                center::window::on_load(webview);
                #[cfg(desktop)]
                bar::window::on_load(webview);
            }
        })
        .on_window_event(|window, event| match event {
            // Only the bar is a popover; the other windows stay put.
            WindowEvent::Focused(false)
                if window.label() == bar::LABEL && window.is_visible().unwrap_or(false) =>
            {
                bar::hide(window.app_handle());
            }
            // The command center hears these too: it pauses the page and brings the links back.
            #[cfg(mobile)]
            WindowEvent::Suspended | WindowEvent::Resumed => {
                platform::notify::set_foreground(matches!(event, WindowEvent::Resumed));
                center::window::on_window_event(window, event);
            }
            WindowEvent::CloseRequested { api, .. } => {
                #[cfg(desktop)]
                if !platform::update::relaunching(window.app_handle()) {
                    store::window_session::closing(window);
                }
                if center::hide_on_close(window) {
                    api.prevent_close();
                }
            }
            WindowEvent::Destroyed => {
                let app = window.app_handle();
                let label = window.label();
                beep_app::closed(&app.state::<beep_app::App>(), label);
                #[cfg(desktop)]
                app.state::<chat::dictation::Dictations>().clear(label);
                #[cfg(desktop)]
                app.state::<chat::voice::Voices>().clear(label);
                #[cfg(desktop)]
                chat::mic_media::clear_window(&app.state::<chat::mic_media::SystemMic>(), label);
                app.state::<center::Pending>().clear(label);
                center::window::forget(app, label);
                center::closed(app, label);
                #[cfg(desktop)]
                chat::voice_window::closed(app, label);
            }
            // The voice window's spot is noted as it moves; the command center hears moves too.
            #[cfg(desktop)]
            WindowEvent::Moved(_) => {
                chat::voice_window::moved(window);
                center::window::on_window_event(window, event);
            }
            // Minimizing, covering and backgrounding pause the page.
            _ => center::window::on_window_event(window, event),
        })
        .invoke_handler(counted(tauri::generate_handler![
            web_only::web_projects,
            web_only::web_projects_set,
            web_only::web_sync_here,
            agents::local_file::local_file,
            agents::local_file::open_local_file,
            bar::app::allow_mac_permission,
            bar::app::quit,
            tray::menu::set_option_taps,
            bar::app::set_developer_mode,
            bar::app::set_autostart,
            bar::pasted_image::read_pasted_image,
            chat::clipboard::read_clipboard_image,
            #[cfg(desktop)]
            chat::dictation::dictation_start,
            #[cfg(desktop)]
            chat::dictation::dictation_audio,
            #[cfg(desktop)]
            chat::dictation::dictation_stop,
            #[cfg(desktop)]
            chat::dictation::dictation_cancel,
            #[cfg(desktop)]
            chat::mic_media::dictation_mic_status,
            #[cfg(desktop)]
            chat::mic_media::dictation_mic_enter,
            #[cfg(desktop)]
            chat::mic_media::dictation_mic_leave,
            #[cfg(desktop)]
            chat::local_dictation::dictation_local_models,
            #[cfg(desktop)]
            chat::local_dictation::dictation_model_download,
            #[cfg(desktop)]
            chat::local_dictation::dictation_model_cancel_download,
            bar::window::hide_bar,
            bar::window::resize_bar,
            bar::zoom::set_zoom_level,
            bar::zoom::zoom_level,
            center::home_frame::keep_home_frame,
            center::targets::center_open,
            center::targets::center_open_other,
            center::targets::center_pending,
            center::window::center_close_window,
            center::targets::center_open_window,
            center::window::center_open_windows,
            center::window::center_window_alone,
            center::window::center_window_material,
            chat::files::copy_diagram_image,
            chat::files::reveal_file,
            chat::files::save_picture,
            bar::app::open_log,
            platform::editors::editors,
            platform::editors::open_in_editor,
            platform::logfile::log_webview,
            platform::startup::startup_stages,
            platform::metrics::desktop_timings,
            platform::metrics::desktop_trace_enabled,
            platform::metrics::desktop_ui_metrics,
            plugins::command::plugins_placements,
            plugins::command::plugins_publish,
            plugins::command::plugins_instances,
            plugins::command::plugins_event,
            plugins::command::plugins_wanted,
            plugins::command::plugins_asset,
            plugins::command::plugins_visible,
            plugins::command::plugins_status,
            #[cfg(desktop)]
            plugins::manage::plugins_enable,
            #[cfg(desktop)]
            plugins::manage::plugins_review,
            #[cfg(desktop)]
            plugins::manage::plugins_allow,
            #[cfg(desktop)]
            plugins::manage::plugins_remove,
            #[cfg(desktop)]
            plugins::manage::plugins_stage_git,
            #[cfg(desktop)]
            plugins::manage::plugins_stage_folder,
            #[cfg(desktop)]
            plugins::manage::plugins_check_update,
            #[cfg(desktop)]
            plugins::manage::plugins_stage_update,
            #[cfg(desktop)]
            plugins::manage::plugins_confirm,
            #[cfg(desktop)]
            plugins::manage::plugins_cancel,
            #[cfg(desktop)]
            plugins::manage::plugins_open_folder,
            report::report_collect,
            report::report_issue,
            report::report_issue_text,
            report::report_send,
            #[cfg(desktop)]
            chat::voice::voice_settings_get,
            #[cfg(desktop)]
            chat::voice::voice_settings_save,
            #[cfg(desktop)]
            chat::voice::voice_gemini_models,
            #[cfg(desktop)]
            chat::voice::voice_elevenlabs_voices,
            #[cfg(desktop)]
            chat::voice::voice_create_agent,
            #[cfg(desktop)]
            chat::voice::voice_start,
            #[cfg(desktop)]
            chat::voice::voice_audio,
            #[cfg(desktop)]
            chat::voice::voice_tool_result,
            #[cfg(desktop)]
            agents::voice_tools::voice_tool_run,
            #[cfg(desktop)]
            chat::voice::voice_interrupted,
            #[cfg(desktop)]
            chat::voice::voice_stop,
            #[cfg(desktop)]
            chat::voice_window::voice_orb_open,
            #[cfg(desktop)]
            chat::voice_window::voice_orb_close,
            #[cfg(desktop)]
            chat::voice_window::voice_orb_shown,
            #[cfg(desktop)]
            center::targets::voice_orb_keys,
            #[cfg(desktop)]
            chat::voice_window::voice_orb_fit,
        ]))
        .build(context)
        .expect("the app failed to start")
        .run(|app, event| {
            match event {
                // Closing the last window leaves Beep in the menu bar; only
                // Quit (an exit with a code) or an updater relaunch ends it.
                RunEvent::ExitRequested {
                    code: None, api, ..
                } => {
                    if !platform::update::relaunching(app) {
                        api.prevent_exit();
                    } else {
                        #[cfg(desktop)]
                        if quit::begin_exit(app, None) {
                            api.prevent_exit();
                        }
                    }
                }
                // Quitting: the windows go at once, whatever stopping takes.
                RunEvent::ExitRequested {
                    code: Some(code),
                    api,
                    ..
                } => {
                    #[cfg(desktop)]
                    if quit::begin_exit(app, Some(code)) {
                        api.prevent_exit();
                    }
                    #[cfg(mobile)]
                    {
                        let _ = (code, api);
                        quit::hide_windows(app);
                    }
                }
                RunEvent::Exit => quit::quit(app),
                // Opening Beep again while it runs shows the window.
                #[cfg(target_os = "macos")]
                RunEvent::Reopen { .. } => {
                    if let Err(e) = center::open(app) {
                        log::warn!("opening the window: {e}");
                    }
                }
                _ => {}
            }
        });
    owned_runtime.shutdown_timeout(std::time::Duration::from_secs(5));
}

/// Counts each command a window runs, by name, for the desktop's metrics.
fn counted(
    handler: impl Fn(tauri::ipc::Invoke) -> bool + Send + Sync + 'static,
) -> impl Fn(tauri::ipc::Invoke) -> bool + Send + Sync + 'static {
    move |invoke| {
        let name = invoke.message.command().to_owned();
        // The backend's commands first: the rest are Tauri's own.
        let backend = invoke
            .message
            .webview_ref()
            .try_state::<beep_app::App>()
            .map(|backend| backend.inner().clone());
        let handled = match backend {
            Some(backend) => match host::dispatch(&backend, invoke) {
                Some(invoke) => handler(invoke),
                None => true,
            },
            None => handler(invoke),
        };

        if handled {
            metrics::counter!("beep_command_total", "name" => name).increment(1);
        }

        handled
    }
}

fn setup(
    app: &mut App,
    #[cfg(desktop)] recorder: std::thread::JoinHandle<anyhow::Result<PrometheusHandle>>,
) -> anyhow::Result<()> {
    platform::startup::stage("setup");
    let backend = backend::start(app.handle())?;
    app.manage(backend.clone());
    // Kept as state so it lives as long as the app.
    #[cfg(target_os = "android")]
    if let Some(guard) =
        platform::logfile::start_android(&beep_app::beep::identity::data_dir(&backend)?)
    {
        app.manage(std::sync::Mutex::new(guard));
    }
    let (actions, asked) = platform::notify::Actions::new();
    tauri::async_runtime::spawn(beep_app::notices::follow_actions(backend.clone(), asked));
    app.manage(actions);
    #[cfg(target_os = "macos")]
    platform::notify::init(app.handle());
    #[cfg(target_os = "macos")]
    app.set_activation_policy(ActivationPolicy::Accessory);
    #[cfg(target_os = "windows")]
    {
        use tauri_plugin_global_shortcut::{GlobalShortcutExt, ShortcutState};
        app.handle().plugin(
            tauri_plugin_global_shortcut::Builder::new()
                .with_handler(|app, _, event| {
                    if event.state == ShortcutState::Pressed {
                        bar::toggle(app);
                    }
                })
                .build(),
        )?;

        if let Err(e) = app.global_shortcut().register("Ctrl+Alt+Space") {
            log::warn!("could not register Ctrl+Alt+Space: {e}");
        }
    }
    let handle = app.handle().clone();
    #[cfg(desktop)]
    let as_login_item = std::env::args().any(|arg| arg == LOGIN_ARG);
    #[cfg(mobile)]
    let as_login_item = false;

    let parts = beep_app::Parts {
        version: env!("CARGO_PKG_VERSION"),
        capabilities: bar::app::capabilities(),
        preview_origin: navigation::preview_origin!().to_owned(),
        #[cfg(desktop)]
        extra: vec![
            #[cfg(target_os = "macos")]
            Arc::new(machines::desktop::Desktop),
        ],
        #[cfg(desktop)]
        always_lent: false,
        // The embedded node logs to the app's own file.
        #[cfg(desktop)]
        logs: platform::logfile::dir().map(Logs::in_directory),
    };
    // The page may ask for these as soon as its window is made.
    beep_app::prepare(&backend, &parts)?;
    let dir = beep_app::beep::identity::data_dir(&backend)?;
    #[cfg(desktop)]
    app.manage(store::window_session::WindowSession::load(
        dir.join("windows.json"),
    ));
    // Opened by the user, not as a login item: show the window. It is made first, so its
    // page's process starts while the rest is set up; the page asks for nothing before then.
    #[cfg(desktop)]
    if !as_login_item && let Err(e) = center::open_at_launch(&handle) {
        log::warn!("opening the window at launch: {e}");
    }
    #[cfg(mobile)]
    if !as_login_item && let Err(e) = center::open(&handle) {
        log::warn!("opening the window at launch: {e}");
    }
    platform::startup::stage("window built");
    #[cfg(target_os = "macos")]
    platform::notify::refresh_icon_cache_if_changed(
        dir.clone(),
        dir.join("identity.key").is_file(),
    );
    #[cfg(mobile)]
    match platform::metrics::PhoneMetrics::start(&dir.join("metrics")) {
        Ok(metrics) => {
            app.manage(metrics);
        }
        Err(e) => log::warn!("metrics unavailable: {e:#}"),
    }
    #[cfg(desktop)]
    app.manage(chat::mic_media::watch_status(
        &app.state::<chat::mic_media::SystemMic>(),
        handle.clone(),
    ));
    #[cfg(desktop)]
    app.manage(plugins::Installer::new());
    #[cfg(desktop)]
    match plugins::start(&handle, &dir) {
        Ok(host) => {
            app.manage(host);
        }
        Err(e) => log::warn!("plugins unavailable: {e}"),
    }
    #[cfg(not(mobile))]
    app.manage(platform::update::Updates::default());
    app.manage(center::Pending::default());
    app.manage(tray::waiting::WaitingList::default());

    // The shared part: what the app keeps, this computer's node, the mesh and their tasks.
    let running = tauri::async_runtime::block_on(beep_app::start(&backend, parts))?;
    #[cfg(desktop)]
    tauri::async_runtime::spawn_blocking({
        let (app, endpoint, file) = (
            handle.clone(),
            running.endpoint().clone(),
            dir.join("node/metrics.log"),
        );

        move || {
            let started = recorder
                .join()
                .unwrap_or_else(|_| Err(anyhow::anyhow!("installing the recorder panicked")))
                .and_then(|recorder| {
                    beep_node::link::diagnostics::start(recorder, &endpoint, &file)
                });

            match started {
                Ok(task) => {
                    app.manage(task);
                }
                Err(e) => log::warn!("metrics unavailable: {e:#}"),
            }
        }
    });
    app.manage(running);

    tauri::async_runtime::spawn(platform::update::follow(handle.clone()));
    // Plugins follow the mesh topics they want, and the host hears the updates from here.
    #[cfg(desktop)]
    if app.try_state::<beep_plugins::Host>().is_some() {
        tauri::async_runtime::spawn(plugins::follow_topics(handle.clone()));
    }
    #[cfg(desktop)]
    tauri::async_runtime::spawn(tray::follow_update(handle.clone()));
    #[cfg(desktop)]
    bar::hotkey::start(handle.clone());

    #[cfg(desktop)]
    center::app_menu::install(app)?;
    tray::install(app)?;

    #[cfg(desktop)]
    center::window::restore_detached(app.handle());
    #[cfg(desktop)]
    if let Ok(true) = app.handle().autolaunch().is_enabled()
        && let Err(e) = app.handle().autolaunch().enable()
    {
        log::warn!("refreshing the login item: {e}");
    }
    #[cfg(target_os = "macos")]
    {
        let handle = app.handle().clone();
        quit::install_macos_hook(move || quit::should_terminate_now(&handle));
    }
    platform::startup::stage("setup done");
    Ok(())
}
