//! PhotoBear desktop binary entrypoint.

mod app;
mod background;
mod canvas_cache;
mod icon;
mod icons;
mod panels;
mod preferences;
mod recent_files;
mod recovery;
mod shortcuts;
mod theme;
mod viewport;

use std::path::PathBuf;

use app::PhotoBearApp;
use preferences::Preferences;

/// Optional windowing-backend override: `x11` (XWayland, file drops work) or `wayland`.
const BACKEND_ENV: &str = "PHOTOBEAR_BACKEND";

/// Picks the windowing backend and reports whether the OS can deliver file drops.
///
/// winit only emits drop events from its X11 backend; its Wayland backend has no
/// drag-and-drop implementation at all. Forcing every Wayland user onto XWayland would cost
/// them native rendering and scaling, so PhotoBear keeps the platform default (native Wayland
/// on a Wayland session) and tells the UI that drops are unavailable. `PHOTOBEAR_BACKEND=x11`
/// opts into XWayland when drop support matters more than native Wayland.
#[cfg(target_os = "linux")]
fn configure_backend(options: &mut eframe::NativeOptions) -> (bool, bool) {
    use winit::platform::wayland::EventLoopBuilderExtWayland;
    use winit::platform::x11::EventLoopBuilderExtX11;

    let has_env = |name: &str| std::env::var_os(name).is_some_and(|value| !value.is_empty());
    let has_x11 = has_env("DISPLAY");
    let has_wayland = has_env("WAYLAND_DISPLAY") || has_env("WAYLAND_SOCKET");
    let requested = std::env::var(BACKEND_ENV)
        .unwrap_or_default()
        .to_ascii_lowercase();

    match requested.as_str() {
        "x11" if has_x11 => {
            options.event_loop_builder = Some(Box::new(|builder| {
                builder.with_x11();
            }));
            (true, has_x11)
        }
        "wayland" if has_wayland => {
            options.event_loop_builder = Some(Box::new(|builder| {
                builder.with_wayland();
            }));
            (false, has_x11)
        }
        // Platform default: winit prefers Wayland when the session offers it, and only X11
        // delivers `DroppedFile` events.
        _ => (!has_wayland, has_x11),
    }
}

#[cfg(not(target_os = "linux"))]
fn configure_backend(_: &mut eframe::NativeOptions) -> (bool, bool) {
    (true, false)
}

fn main() -> eframe::Result {
    let mut initial_files = Vec::new();
    for arg in std::env::args_os().skip(1) {
        let Some(arg) = arg.to_str() else { continue };
        match arg {
            "-h" | "--help" => {
                println!(
                    "PhotoBear {}\n\nUsage: photobear [FILE...]\n\nOpens each file in its own tab.\nSet PHOTOBEAR_BACKEND=x11 to use XWayland for drag-and-drop.",
                    env!("CARGO_PKG_VERSION")
                );
                return Ok(());
            }
            "-V" | "--version" => {
                println!("PhotoBear {}", env!("CARGO_PKG_VERSION"));
                return Ok(());
            }
            _ if arg.starts_with('-') => {}
            _ => {
                let path = PathBuf::from(arg);
                if path.is_file() {
                    initial_files.push(path);
                }
            }
        }
    }

    let preferences = Preferences::load();
    let initial_size = preferences
        .window_size()
        .map(|(width, height)| [width as f32, height as f32])
        .unwrap_or([1500.0, 950.0]);
    let mut viewport = egui::ViewportBuilder::default()
        .with_title("PhotoBear")
        .with_inner_size(initial_size)
        .with_min_inner_size([1000.0, 680.0]);
    if let Some(app_icon) = icon::load_window_icon() {
        viewport = viewport.with_icon(app_icon);
    }

    let mut native_options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };
    let (file_drops_available, x11_available) = configure_backend(&mut native_options);

    eframe::run_native(
        "PhotoBear",
        native_options,
        Box::new(move |cc| {
            Ok(Box::new(PhotoBearApp::new(
                cc,
                file_drops_available,
                x11_available,
                preferences,
                initial_files,
            )))
        }),
    )
}
