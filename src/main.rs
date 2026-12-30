#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod config;
mod copier;
mod discord_api;
mod models;
mod permissions;
mod rate_limit;
mod stoat_api;

use std::path::PathBuf;

use eframe::egui;

use crate::app::CopierApp;

fn parse_screenshot_arg() -> Option<PathBuf> {
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        if arg == "--screenshot" {
            return args.next().map(PathBuf::from);
        } else if let Some(rest) = arg.strip_prefix("--screenshot=") {
            if !rest.is_empty() {
                return Some(PathBuf::from(rest));
            }
        }
    }
    None
}

fn main() -> eframe::Result<()> {
    let screenshot_path = parse_screenshot_arg();
    let is_screenshot = screenshot_path.is_some();

    let mut viewport = egui::ViewportBuilder::default()
        .with_inner_size([1060.0, 740.0])
        .with_min_inner_size([780.0, 560.0])
        .with_title("Discord to Stoat Server Copier");

    if let Ok(icon) = eframe::icon_data::from_png_bytes(include_bytes!("../assets/icon.png")) {
        viewport = viewport.with_icon(std::sync::Arc::new(icon));
    }

    if is_screenshot {
        viewport = viewport.with_active(false);
        #[cfg(target_os = "windows")]
        {
            viewport = viewport.with_window_level(egui::WindowLevel::AlwaysOnBottom);
        }
    }

    #[allow(unused_mut)]
    let mut native_options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };

    #[cfg(target_os = "macos")]
    if is_screenshot {
        native_options.event_loop_builder = Some(Box::new(|builder| {
            use eframe::winit::platform::macos::EventLoopBuilderExtMacOS;
            builder.with_activate_ignoring_other_apps(false);
        }));
    }

    eframe::run_native(
        "Discord to Stoat Server Copier",
        native_options,
        Box::new(move |cc| Ok(Box::new(CopierApp::new(cc, screenshot_path)))),
    )
}
