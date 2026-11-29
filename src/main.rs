use eframe::egui;
use logic_workbench::{mcp, snapshot, workbench};
use std::path::PathBuf;

const MIN_WINDOW_SIZE: [f32; 2] = [940.0, 650.0];

fn main() -> eframe::Result {
    let mut screenshot = None;
    let mut file = None;
    let mut view = None;
    let mut mcp_stdio = false;
    let mut mcp_http = None;
    let mut args = std::env::args_os().skip(1);
    while let Some(arg) = args.next() {
        if arg == "--screenshot" {
            let Some(path) = args.next() else {
                eprintln!("--screenshot requires a PNG file path");
                std::process::exit(2);
            };
            screenshot = Some(PathBuf::from(path));
        } else if arg == "--screenshot-view" {
            view = args.next().and_then(|view| view.into_string().ok());
        } else if arg == "--mcp" {
            mcp_stdio = true;
        } else if arg == "--mcp-http" {
            mcp_http = Some(mcp::DEFAULT_HTTP_ADDRESS.to_owned());
        } else if let Some(address) = arg.to_str().and_then(|arg| arg.strip_prefix("--mcp-http=")) {
            mcp_http = Some(address.to_owned());
        } else if file.is_none() {
            file = Some(PathBuf::from(arg));
        }
    }

    if mcp_stdio {
        // Stdout carries the protocol, so no window or other output is opened.
        if let Err(error) = mcp::serve_stdio(file) {
            eprintln!("The MCP server stopped: {error}");
            std::process::exit(1);
        }
        return Ok(());
    }

    let background = screenshot.is_some();
    let viewport = egui::ViewportBuilder::default()
        .with_inner_size(snapshot::WINDOW_SIZE)
        .with_min_inner_size(MIN_WINDOW_SIZE)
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
            let mut editor = workbench::Workbench::new(&cc.egui_ctx, screenshot, file);
            if let Some(address) = &mcp_http {
                match mcp::serve_window(address, &cc.egui_ctx) {
                    Ok((inbox, endpoint)) => {
                        eprintln!("Logicraft MCP endpoint: {}", endpoint.url);
                        if endpoint.generated {
                            eprintln!("Authorization: Bearer {}", endpoint.token);
                        } else {
                            eprintln!("Authorization: Bearer token from {}", mcp::TOKEN_ENV);
                        }
                        editor.attach_mcp(inbox, format!("MCP endpoint at {}", endpoint.url));
                    }
                    Err(error) => {
                        eprintln!("Could not start the MCP endpoint: {error}");
                        std::process::exit(2);
                    }
                }
            }
            if let Some(view) = &view {
                editor.screenshot_view(view);
            }
            Ok(Box::new(editor))
        }),
    )
}
