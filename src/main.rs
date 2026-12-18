#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

use std::env;
use std::path::PathBuf;

use eframe::egui;
use pianobox::config;

mod app;
mod panels;
mod theme;
mod worker;

use app::{Options, PianoboxApp};

struct Args {
    helper: PathBuf,
    config: Option<PathBuf>,
}

fn main() -> eframe::Result {
    let args = match parse_args() {
        Ok(args) => args,
        Err(error) => {
            eprintln!("pianobox: {error}");
            std::process::exit(2);
        }
    };
    let config = args.config.unwrap_or_else(config::default_config_path);
    let options = Options {
        helper: args.helper,
        config,
    };

    let mut viewport = egui::ViewportBuilder::default()
        .with_inner_size([1280.0, 800.0])
        .with_min_inner_size([1240.0, 760.0])
        .with_title("Pianobox");
    if let Some(icon) = load_window_icon() {
        viewport = viewport.with_icon(std::sync::Arc::new(icon));
    }
    let native_options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };

    eframe::run_native(
        "Pianobox",
        native_options,
        Box::new(move |cc| Ok(Box::new(PianoboxApp::new(cc, options)))),
    )
}

fn default_helper() -> PathBuf {
    if let Some(path) = env::var_os("PIANOBAR_HELPER") {
        return PathBuf::from(path);
    }
    let helper_name = format!("pianobar{}", env::consts::EXE_SUFFIX);
    let local = PathBuf::from("helper/target/release").join(&helper_name);
    if local.is_file() {
        return local;
    }
    if let Ok(exe) = env::current_exe() {
        if let Some(dir) = exe.parent() {
            let sibling = dir.join(&helper_name);
            if sibling.is_file() {
                return sibling;
            }
        }
    }
    local
}

fn load_window_icon() -> Option<egui::IconData> {
    let bytes = include_bytes!("../assets/icon.png");
    let image = image::load_from_memory(bytes).ok()?.into_rgba8();
    let (width, height) = image.dimensions();
    Some(egui::IconData {
        rgba: image.into_raw(),
        width,
        height,
    })
}

fn parse_args() -> Result<Args, String> {
    let mut args = Args {
        helper: default_helper(),
        config: None,
    };

    let mut rest = env::args().skip(1);
    while let Some(arg) = rest.next() {
        match arg.as_str() {
            "--helper" => {
                args.helper = PathBuf::from(
                    rest.next()
                        .ok_or_else(|| "--helper needs a path".to_owned())?,
                );
            }
            "--config" => {
                args.config = Some(PathBuf::from(
                    rest.next()
                        .ok_or_else(|| "--config needs a path".to_owned())?,
                ));
            }
            "-h" | "--help" => {
                print_help();
                std::process::exit(0);
            }
            other => return Err(format!("unknown argument {other}; use --help")),
        }
    }
    Ok(args)
}

fn print_help() {
    println!(
        "\
Usage: pianobox [OPTIONS]

Open the Pianobox desktop window.

Options:
  --helper PATH   helper binary (default: helper/target/release/pianobar{})
  --config PATH   config file (default: ~/.config/pianobar/config on macOS/Linux, %APPDATA%\\pianobar\\config on Windows)
  -h, --help      show this help

Pianobox checks the config for a Pandora login. If there is none, it opens a
setup screen and writes the login to the config file.",
        env::consts::EXE_SUFFIX
    );
}
