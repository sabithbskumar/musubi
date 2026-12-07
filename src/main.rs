//! Musubi: a fast, native (no webview) markdown knowledge base.

mod app;
mod editing;
mod fuzzy;
mod graph;
mod highlight;
mod home;
mod markdown;
mod math;
mod media;
mod pdf;
mod props;
mod render;
mod scroll;
mod syntax;
mod templates;
mod theme;
mod trash;
mod vault;
mod vim;
#[cfg(all(unix, not(target_os = "macos")))]
mod wayland_dnd;
/// Wayland drops are Linux and BSD only.
#[cfg(not(all(unix, not(target_os = "macos"))))]
mod wayland_dnd {
    pub struct DndEvents;
}
mod welcome;
mod widgets;

use std::path::PathBuf;

/// Musubi's own config folder (themes, vimrc). Under test it is a scratch folder, so tests
/// never read or write the user's.
pub fn config_dir() -> Option<PathBuf> {
    #[cfg(test)]
    return Some(test_dir("config"));
    #[cfg(not(test))]
    dirs::config_dir()
}

/// A scratch folder for this test run, standing in for one of the user's folders.
#[cfg(test)]
pub fn test_dir(kind: &str) -> PathBuf {
    std::env::temp_dir().join(format!("musubi-test-{}-{kind}", std::process::id()))
}

/// The window icon. Wayland compositors ignore it and take the icon named by the desktop entry
/// whose name matches the app id (see `assets/install-desktop.sh`); X11 and Windows use it.
fn app_icon() -> egui::IconData {
    let png: &[u8] = include_bytes!("../assets/icons/musubi-256.png");
    match image::load_from_memory(png).map(|i| i.into_rgba8()) {
        Ok(img) => egui::IconData { width: img.width(), height: img.height(), rgba: img.into_raw() },
        Err(_) => egui::IconData::default(),
    }
}

fn main() -> eframe::Result {
    let cli_vault = std::env::args_os().nth(1).map(PathBuf::from);
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Musubi")
            .with_app_id("musubi")
            .with_icon(std::sync::Arc::new(app_icon()))
            .with_inner_size([1280.0, 820.0])
            .with_min_inner_size([640.0, 400.0]),
        ..Default::default()
    };
    // The event loop is made here rather than by eframe, so the Wayland drop listener can start
    // on it before the window (and egui's clipboard) exist: see `wayland_dnd`.
    let mut event_loop = winit::event_loop::EventLoop::<eframe::UserEvent>::with_user_event().build()?;
    #[cfg(all(unix, not(target_os = "macos")))]
    let (dnd, dnd_events) = wayland_dnd::start(&event_loop).unzip();
    #[cfg(not(all(unix, not(target_os = "macos"))))]
    let dnd_events: Option<wayland_dnd::DndEvents> = None;
    let mut app = eframe::create_native("Musubi", options, Box::new(move |cc| Ok(Box::new(app::App::new(cc, cli_vault, dnd_events)))), &event_loop);
    // Run on demand, unlike `run_app`, leaves the event loop to this function: the drop
    // listener uses its Wayland connection, so it must stop before the event loop is dropped.
    use winit::platform::run_on_demand::EventLoopExtRunOnDemand;
    let result = event_loop.run_app_on_demand(&mut app);
    drop(app);
    #[cfg(all(unix, not(target_os = "macos")))]
    drop(dnd);
    drop(event_loop);
    Ok(result?)
}
