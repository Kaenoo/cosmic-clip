//! Wrapper propre autour de wl-clipboard (wl-paste / wl-copy), avec timeouts.

use crate::storage::{Entry, Kind};
use std::{
    io::{Read, Write},
    process::{Command, Stdio},
    sync::mpsc,
    thread,
    time::Duration,
};

pub const MAX_TEXT: u64 = 1024 * 1024; // 1 Mo
pub const MAX_IMAGE: u64 = 32 * 1024 * 1024; // 32 Mo

const TEXT_TYPES: [&str; 5] = ["text/plain;charset=utf-8", "text/plain", "UTF8_STRING", "STRING", "TEXT"];
const IMAGE_TYPES: [&str; 3] = ["image/png", "image/jpeg", "image/webp"];
/// Type MIME posé par les gestionnaires de mots de passe (KeePassXC, Bitwarden, KDE…).
const SENSITIVE_HINT: &str = "x-kde-passwordManagerHint";

pub enum Captured {
    Text(String),
    Image(Vec<u8>, &'static str),
}

/// Exécute une commande et capture sa sortie (limitée), avec timeout.
fn run_capture(args: &[&str], limit: u64, timeout: Duration) -> Option<Vec<u8>> {
    let mut child = Command::new(args[0])
        .args(&args[1..])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let mut out = child.stdout.take()?;
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = (&mut out).take(limit + 1).read_to_end(&mut buf);
        let _ = tx.send(buf);
    });
    let res = rx.recv_timeout(timeout).ok();
    let _ = child.kill();
    let _ = child.wait();
    res.filter(|b| b.len() as u64 <= limit)
}

pub fn tools_available() -> bool {
    Command::new("wl-paste")
        .arg("--version")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

/// Lit le presse-papiers courant. `None` = rien à enregistrer (vide, sensible, trop gros…).
pub fn capture() -> Option<Captured> {
    let raw = run_capture(&["wl-paste", "--list-types"], 16 * 1024, Duration::from_secs(2))?;
    let types: Vec<String> = String::from_utf8_lossy(&raw).lines().map(|l| l.trim().to_string()).collect();
    if types.is_empty() || types.iter().any(|t| t == SENSITIVE_HINT) {
        return None; // vide ou marqué sensible : on ignore
    }
    let has = |t: &str| types.iter().any(|x| x == t);

    if let Some(t) = TEXT_TYPES.iter().find(|t| has(t)) {
        // --no-newline : sans lui wl-paste ajoute un "\n" final, ce qui fausserait la déduplication
        let bytes = run_capture(&["wl-paste", "--no-newline", "--type", t], MAX_TEXT, Duration::from_secs(3))?;
        let text = String::from_utf8_lossy(&bytes).to_string();
        if text.trim().is_empty() {
            return None;
        }
        return Some(Captured::Text(text));
    }
    if let Some(t) = IMAGE_TYPES.iter().find(|t| has(t)) {
        let bytes = run_capture(&["wl-paste", "--type", t], MAX_IMAGE, Duration::from_secs(5))?;
        if bytes.is_empty() {
            return None;
        }
        return Some(Captured::Image(bytes, t));
    }
    None
}

/// Remet l'entrée dans le presse-papiers (wl-copy), puis simule éventuellement Ctrl+V.
pub fn copy_and_paste(entry: Entry, paste_cmd: Option<Vec<String>>) {
    thread::spawn(move || {
        let (mime, data) = match entry.kind {
            Kind::Image => match std::fs::read(entry.image_path()) {
                Ok(d) => (entry.mime.clone(), d),
                Err(_) => return,
            },
            _ => ("text/plain".to_string(), entry.content.clone().into_bytes()),
        };
        let child = Command::new("wl-copy")
            .args(["--type", &mime])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();
        let Ok(mut child) = child else { return };
        if let Some(mut stdin) = child.stdin.take() {
            let _ = stdin.write_all(&data);
        }
        let _ = child.wait(); // wl-copy se détache en arrière-plan après lecture

        if let Some(cmd) = paste_cmd.filter(|c| !c.is_empty()) {
            // laisse le temps au compositeur de rendre le focus à la fenêtre précédente
            thread::sleep(Duration::from_millis(180));
            let _ = Command::new(&cmd[0])
                .args(&cmd[1..])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
        }
    });
}
