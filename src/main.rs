mod clipboard;
mod config;
mod daemon;
mod ipc;
mod preview;
mod storage;
mod ui;

use std::process::ExitCode;

const USAGE: &str = "cosmic-clip — historique du presse-papiers pour COSMIC

USAGE:
  cosmic-clip daemon    lance le service (à démarrer via systemd --user)
  cosmic-clip toggle    ouvre/ferme la popup (à lier à Super+V)
  cosmic-clip show|hide ouvre / ferme explicitement la popup
  cosmic-clip quit      arrête le daemon";

fn main() -> ExitCode {
    let cmd = std::env::args().nth(1).unwrap_or_default();
    match cmd.as_str() {
        "daemon" => match daemon::run() {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => {
                eprintln!("cosmic-clip: {e}");
                ExitCode::FAILURE
            }
        },
        // Appelé par `wl-paste --watch` : vide stdin puis prévient le daemon.
        "notify" => {
            let _ = std::io::copy(&mut std::io::stdin().lock(), &mut std::io::sink());
            let _ = ipc::send("clip");
            ExitCode::SUCCESS
        }
        "toggle" | "show" | "hide" | "quit" => match ipc::send(&cmd) {
            Ok(_) => ExitCode::SUCCESS,
            Err(_) => {
                eprintln!("cosmic-clip: daemon injoignable. Lance-le avec : systemctl --user start cosmic-clip");
                ExitCode::FAILURE
            }
        },
        _ => {
            eprintln!("{USAGE}");
            if cmd.is_empty() || cmd == "--help" || cmd == "-h" { ExitCode::SUCCESS } else { ExitCode::from(2) }
        }
    }
}
