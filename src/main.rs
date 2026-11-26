mod analog;
mod audio;
mod bus;
mod chips;
mod circuit;
mod digital_examples;
mod displays;
mod examples;
mod format;
#[allow(dead_code)] // Reusable transport for future I²C components.
mod i2c;
mod import;
mod keycapture;
mod keypad;
mod matrix;
mod package;
mod paint;
mod peripherals;
mod rom;
mod runtime;
mod scene;
mod sdcard;
mod sim;
mod snapshot;
mod spi;
mod subcircuit;
mod terminal;
mod timing;
mod uart;
mod ui;
mod workbench;

use eframe::egui;
use std::path::PathBuf;

fn main() -> eframe::Result {
    let mut screenshot = None;
    let mut file = None;
    let mut args = std::env::args_os().skip(1);
    while let Some(arg) = args.next() {
        if arg == "--screenshot" {
            let Some(path) = args.next() else {
                eprintln!("--screenshot requires a PNG file path");
                std::process::exit(2);
            };
            screenshot = Some(PathBuf::from(path));
        } else if file.is_none() {
            file = Some(PathBuf::from(arg));
        }
    }

    let background = screenshot.is_some();
    let viewport = egui::ViewportBuilder::default()
        .with_inner_size(snapshot::WINDOW_SIZE)
        .with_min_inner_size([940.0, 650.0])
        .with_active(!background);
    #[cfg(target_os = "macos")]
    let viewport = viewport
        .with_fullsize_content_view(true)
        .with_title_shown(false)
        .with_titlebar_shown(false);
    #[cfg(target_os = "windows")]
    let viewport = if background {
        viewport.with_window_level(egui::WindowLevel::AlwaysOnBottom)
    } else {
        viewport
    };

    let options = eframe::NativeOptions {
        renderer: eframe::Renderer::Wgpu,
        viewport,
        #[cfg(target_os = "macos")]
        event_loop_builder: if background {
            use winit::platform::macos::EventLoopBuilderExtMacOS;
            Some(Box::new(|builder| {
                builder.with_activate_ignoring_other_apps(false);
            }))
        } else {
            None
        },
        ..Default::default()
    };
    eframe::run_native(
        "Logic Workbench",
        options,
        Box::new(move |cc| {
            Ok(Box::new(workbench::Workbench::new(
                &cc.egui_ctx,
                screenshot,
                file,
            )))
        }),
    )
}
