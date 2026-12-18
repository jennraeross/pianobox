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

    let native_options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1280.0, 800.0])
            .with_min_inner_size([1240.0, 760.0])
            .with_title("Pianobox"),
        ..Default::default()
    };

    eframe::run_native(
        "Pianobox",
        native_options,
        Box::new(move |cc| Ok(Box::new(PianoboxApp::new(cc, options)))),
    )
}

fn parse_args() -> Result<Args, String> {
    let mut args = Args {
        helper: env::var_os("PIANOBAR_HELPER")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("target/pianobar/pianobar")),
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
  --helper PATH   helper binary (default: target/pianobar/pianobar)
  --config PATH   config file (default: ~/.config/pianobar/config)
  -h, --help      show this help

Pianobox checks the config for a Pandora login. If there is none, it opens a
setup screen and writes the login to the config file."
    );
}
