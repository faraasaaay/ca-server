// Hide the console window in release builds: the app is a GUI, and closing a
// stray console must never close the server window with it.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod ui;

use calcite_server::app_prefs::AppPrefs;
use calcite_server::app_update;
use gpui_kit::component::theme::{Theme, ThemeMode};
use gpui_kit::*;

fn main() {
    app_update::cleanup_old_executable();
    let prefs = AppPrefs::load();

    gpui_kit::application()
        .with_assets(gpui_kit::assets::Assets)
        .run(move |cx| {
            gpui_kit::init(cx);
            Theme::change(
                if prefs.dark_mode {
                    ThemeMode::Dark
                } else {
                    ThemeMode::Light
                },
                None,
                cx,
            );

            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                    None,
                    size(px(1240.0), px(820.0)),
                    cx,
                ))),
                window_min_size: Some(size(px(980.0), px(640.0))),
                ..WindowOptions::default()
            };

            gpui_kit::open_window(options, cx, |window, cx| {
                cx.new(|cx| ui::CalciteApp::new(window, cx))
            })
            .detach_and_log_err(cx);
        });
}
