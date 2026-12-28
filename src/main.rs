#![cfg_attr(windows, windows_subsystem = "windows")]

mod app;
mod collect;
mod data;
mod detect;
mod festive;
mod route;
mod update;

fn main() -> eframe::Result {
    set_app_id();
    let settings = app::Settings::load();
    let mut viewport = egui::ViewportBuilder::default()
        .with_title(data::difficulty_title(&settings.difficulty))
        .with_inner_size([1280.0, 800.0])
        .with_min_inner_size([110.0, 40.0])
        .with_transparent(true);
    if let Some(window) = &settings.window {
        if window.w > 400.0 && window.h > 300.0 {
            viewport = viewport.with_inner_size([window.w, window.h]).with_position([window.x, window.y]);
        }
    }
    if let Some(icon) = app::load_icon() {
        viewport = viewport.with_icon(icon);
    }
    let options = eframe::NativeOptions {
        viewport,
        renderer: eframe::Renderer::Glow,
        persist_window: false,
        ..Default::default()
    };
    eframe::run_native(
        "aniimo-chaos-egg-heist-maps",
        options,
        Box::new(|cc| Ok(Box::new(app::HeistApp::new(cc, settings)))),
    )
}

#[cfg(windows)]
fn set_app_id() {
    use windows_sys::Win32::UI::Shell::SetCurrentProcessExplicitAppUserModelID;
    let wide: Vec<u16> = "Aniimo.ChaosEggHeistMaps\0".encode_utf16().collect();
    unsafe {
        SetCurrentProcessExplicitAppUserModelID(wide.as_ptr());
    }
}

#[cfg(not(windows))]
fn set_app_id() {}

