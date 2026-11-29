//! IPC par socket Unix : `cosmic-clip toggle` -> daemon.

use anyhow::{bail, Result};
use std::{
    env, fs,
    io::{BufRead, BufReader, Write},
    os::unix::{fs::PermissionsExt, net::{UnixListener, UnixStream}},
    path::PathBuf,
    sync::mpsc,
    thread,
    time::Duration,
};

#[derive(Debug, Clone, Copy)]
pub enum Msg {
    Toggle,
    Show,
    Hide,
    /// L'historique a changé (nouvelle capture)
    Changed,
    Quit,
}

pub fn socket_path() -> PathBuf {
    match env::var_os("XDG_RUNTIME_DIR") {
        Some(d) => PathBuf::from(d).join("cosmic-clip.sock"),
        None => PathBuf::from(format!("/tmp/cosmic-clip-{}.sock", env::var("USER").unwrap_or_default())),
    }
}

/// Envoie une commande au daemon et renvoie sa réponse.
pub fn send(cmd: &str) -> std::io::Result<String> {
    let stream = UnixStream::connect(socket_path())?;
    stream.set_read_timeout(Some(Duration::from_secs(2)))?;
    stream.set_write_timeout(Some(Duration::from_secs(2)))?;
    (&stream).write_all(format!("{cmd}\n").as_bytes())?;
    let mut reply = String::new();
    BufReader::new(&stream).read_line(&mut reply)?;
    Ok(reply.trim().to_string())
}

/// Démarre le serveur IPC. Erreur si un daemon tourne déjà.
pub fn serve(tx: async_channel::Sender<Msg>, clip_tx: mpsc::Sender<()>) -> Result<()> {
    let path = socket_path();
    if path.exists() {
        if UnixStream::connect(&path).is_ok() {
            bail!("already-running");
        }
        let _ = fs::remove_file(&path); // socket orphelin
    }
    let listener = UnixListener::bind(&path)?;
    let _ = fs::set_permissions(&path, fs::Permissions::from_mode(0o600));

    thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(stream) = stream else { continue };
            let _ = stream.set_read_timeout(Some(Duration::from_secs(1)));
            let mut line = String::new();
            if BufReader::new(&stream).read_line(&mut line).is_err() {
                continue;
            }
            let reply = match line.trim() {
                "toggle" => tx.send_blocking(Msg::Toggle).map(|_| "ok"),
                "show" => tx.send_blocking(Msg::Show).map(|_| "ok"),
                "hide" => tx.send_blocking(Msg::Hide).map(|_| "ok"),
                "quit" => tx.send_blocking(Msg::Quit).map(|_| "ok"),
                "clip" => {
                    let _ = clip_tx.send(());
                    Ok("ok")
                }
                "ping" => Ok("pong"),
                _ => Ok("unknown"),
            }
            .unwrap_or("error");
            let _ = (&stream).write_all(format!("{reply}\n").as_bytes());
        }
    });
    Ok(())
}
