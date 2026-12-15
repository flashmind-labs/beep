//! Native GPUI desktop application entrypoint for Beep.

use std::sync::Arc;

use anyhow::Result;
use beep_app::events::{FnSink, SharedSink};
use beep_app::{AppController, AppEvent, AppPaths};
use beep_gpui::bench;
use beep_gpui::theme::apply_beep_theme;
use beep_gpui::workspace::BeepWorkspace;
use gpui_kit::{
    AppContext as _, Bounds, TaskExt as _, TitlebarOptions, WindowBackgroundAppearance,
    WindowBounds, WindowOptions, point, px, size,
};
use tokio::sync::mpsc;

const DEFAULT_WINDOW_WIDTH_PX: f32 = 1280.0;
const DEFAULT_WINDOW_HEIGHT_PX: f32 = 820.0;

#[derive(Debug, Default)]
struct CliFlags {
    apart: bool,
    preview: bool,
    bench: bool,
}

fn parse_cli_flags() -> CliFlags {
    let mut flags = CliFlags::default();
    for arg in std::env::args().skip(1) {
        match arg.as_str() {
            "--apart" => flags.apart = true,
            "--preview" => flags.preview = true,
            "--bench" => flags.bench = true,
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

fn main() -> Result<()> {
    init_tracing();
    let flags = parse_cli_flags();

    if flags.bench {
        bench::run()?;
        return Ok(());
    }

    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;

    let paths = if flags.preview {
        AppPaths::new(std::env::temp_dir().join("beep-gpui-preview"))?
    } else {
        AppPaths::desktop_default(flags.apart)?
    };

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

            let bounds = Bounds::centered(
                None,
                size(px(DEFAULT_WINDOW_WIDTH_PX), px(DEFAULT_WINDOW_HEIGHT_PX)),
                cx,
            );
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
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

            gpui_kit::open_window(options, cx, move |window, cx| {
                cx.new(|cx| BeepWorkspace::new(controller, rx, window, cx))
            })
            .detach_and_log_err(cx);
        });

    drop(runtime);
    Ok(())
}
