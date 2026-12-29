mod app;
mod service;
mod view;

use std::os::unix::{fs::MetadataExt, process::CommandExt};
use std::process::{Command, ExitCode};

/// runit keeps service state readable by root only, so ask once up front.
fn elevate() -> std::io::Error {
    let exe = match std::env::current_exe() {
        Ok(exe) => exe,
        Err(e) => return e,
    };
    for tool in ["sudo", "doas"] {
        let error = Command::new(tool).arg(&exe).args(std::env::args_os().skip(1)).exec();
        if error.kind() != std::io::ErrorKind::NotFound {
            return error;
        }
    }
    std::io::Error::other("needs root, and neither sudo nor doas was found")
}

fn main() -> ExitCode {
    match std::env::args().nth(1).as_deref() {
        Some("-V" | "--version") => {
            println!("sxu {}", env!("CARGO_PKG_VERSION"));
            return ExitCode::SUCCESS;
        }
        Some("-h" | "--help") => {
            println!("sxu   manage runit services (press ? inside for keys)");
            return ExitCode::SUCCESS;
        }
        _ => {}
    }
    if std::fs::metadata("/proc/self").is_ok_and(|m| m.uid() != 0) {
        eprintln!("sxu: {}", elevate());
        return ExitCode::FAILURE;
    }
    let mut term = ratatui::init();
    let result = app::App::new(service::Dirs::from_env()).run(&mut term);
    ratatui::restore();
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("sxu: {e}");
            ExitCode::FAILURE
        }
    }
}
