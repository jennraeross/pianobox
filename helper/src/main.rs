//! pianobar helper (Rust). Work in progress: the control loop is not built yet.

const USAGE: &str = "\
usage: pianobar --config <path> --control stdio

Rust replacement for the patched C pianobar helper.
Work in progress: this helper is not ready to run yet.
See docs/rust-helper-plan.md.
";

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "-h" || a == "--help") {
        print!("{USAGE}");
        return;
    }
    eprintln!("pianobar helper: not implemented yet\n\n{USAGE}");
    std::process::exit(2);
}
