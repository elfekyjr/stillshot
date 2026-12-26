#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod editor;
mod imaging;
mod library;
mod platform;
mod setup;
mod ui;

use eframe::egui;

fn main() -> eframe::Result {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    #[cfg(windows)]
    if args.first().is_some_and(|arg| arg == "--finish-uninstall") {
        setup::cleanup();
        return Ok(());
    }
    #[cfg(windows)]
    let _session = match platform::single_instance() {
        Ok(session) => session,
        Err(error) => {
            if !args
                .iter()
                .any(|arg| arg == "--remove-local-data" || arg == "--check-not-running")
            {
                rfd::MessageDialog::new()
                    .set_title("Stillshot")
                    .set_description(error)
                    .show();
            }
            std::process::exit(2);
        }
    };
    if args.first().is_some_and(|arg| arg == "--check-not-running") {
        return Ok(());
    }
    if args.first().is_some_and(|arg| arg == "--remove-local-data") {
        std::process::exit(if library::remove_local_data().is_ok() {
            0
        } else {
            1
        });
    }
    if let Some(mode) = setup::mode() {
        return setup::run(mode);
    }
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::UI::HiDpi::{
            SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
        };
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
    let mut viewport = egui::ViewportBuilder::default()
        .with_inner_size([1216.0, 760.0])
        .with_min_inner_size([900.0, 615.0]);
    if let Ok(icon) =
        eframe::icon_data::from_png_bytes(include_bytes!("../../Assets/Stillshot.png"))
    {
        viewport = viewport.with_icon(icon);
    }
    let options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };
    let preview = if args.first().is_some_and(|arg| arg == "--preview-dir") {
        args.get(1).map(std::path::PathBuf::from)
    } else {
        None
    };
    eframe::run_native(
        "Stillshot",
        options,
        Box::new(move |cc| Ok(Box::new(ui::Stillshot::new(cc, preview)))),
    )
}
