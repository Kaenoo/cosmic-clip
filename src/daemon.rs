//! Daemon : écoute le presse-papiers (wl-paste --watch), enregistre, pilote la popup.

use crate::{
    clipboard::{self, Captured},
    config::Config,
    ipc::{self, Msg},
    preview,
    storage::Storage,
    ui::Ui,
};
use anyhow::{bail, Result};
use gtk4::glib;
use std::{
    process::{Command, Stdio},
    sync::mpsc,
    thread,
    time::Duration,
};

/// Sous `systemd --user`, WAYLAND_DISPLAY n'est pas forcément exporté : on le retrouve nous-mêmes
/// (premier socket `wayland-N` dans XDG_RUNTIME_DIR) et on force le backend GDK Wayland (requis par layer-shell).
fn ensure_wayland_env() {
    if std::env::var_os("GDK_BACKEND").is_none() {
        std::env::set_var("GDK_BACKEND", "wayland");
    }
    if std::env::var("WAYLAND_DISPLAY").map_or(false, |v| !v.is_empty()) {
        return;
    }
    let Some(dir) = std::env::var_os("XDG_RUNTIME_DIR") else { return };
    let mut sockets: Vec<String> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|n| n.strip_prefix("wayland-").map_or(false, |r| !r.is_empty() && r.chars().all(|c| c.is_ascii_digit())))
        .collect();
    sockets.sort();
    if let Some(name) = sockets.first() {
        std::env::set_var("WAYLAND_DISPLAY", name);
    }
}

pub fn run() -> Result<()> {
    ensure_wayland_env();
    if !clipboard::tools_available() {
        bail!("`wl-paste` introuvable : installe le paquet `wl-clipboard`");
    }
    let cfg = Config::load();

    let (tx, rx) = async_channel::unbounded::<Msg>();
    let (clip_tx, clip_rx) = mpsc::channel::<()>();
    if let Err(e) = ipc::serve(tx.clone(), clip_tx) {
        if e.to_string() == "already-running" {
            eprintln!("cosmic-clip: un daemon tourne déjà");
            return Ok(());
        }
        return Err(e);
    }

    let storage = Storage::open()?;
    storage.cleanup_orphans()?;

    if let Err(e) = gtk4::init() {
        let _ = std::fs::remove_file(ipc::socket_path());
        bail!("GTK n'a pas pu s'initialiser ({e}) : session Wayland active ?");
    }
    if !gtk4_layer_shell::is_supported() {
        eprintln!("cosmic-clip: ATTENTION, le compositeur n'expose pas wlr-layer-shell : la popup ne s'affichera pas correctement");
    }
    let ui = Ui::new(cfg.clone(), storage);

    spawn_watcher();
    spawn_ingest_worker(clip_rx, tx.clone(), cfg.max_entries);

    let main_loop = glib::MainLoop::new(None, false);
    {
        let main_loop = main_loop.clone();
        glib::spawn_future_local(async move {
            while let Ok(msg) = rx.recv().await {
                match msg {
                    Msg::Toggle => ui.toggle(),
                    Msg::Show => ui.show(),
                    Msg::Hide => ui.hide(),
                    Msg::Changed => ui.on_changed(),
                    Msg::Quit => {
                        let _ = std::fs::remove_file(ipc::socket_path());
                        main_loop.quit();
                        break;
                    }
                }
            }
        });
    }
    main_loop.run();
    Ok(())
}

/// `wl-paste --watch cosmic-clip notify` : relancé automatiquement s'il s'arrête.
fn spawn_watcher() {
    thread::spawn(|| {
        let exe = std::env::current_exe().unwrap_or_else(|_| "cosmic-clip".into());
        loop {
            let status = Command::new("wl-paste")
                .arg("--watch")
                .arg(&exe)
                .arg("notify")
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
            if let Err(e) = status {
                eprintln!("cosmic-clip: impossible de lancer wl-paste: {e}");
            }
            thread::sleep(Duration::from_secs(2));
        }
    });
}

/// Thread dédié : lecture du presse-papiers + écriture SQLite, sans jamais bloquer l'UI.
fn spawn_ingest_worker(clip_rx: mpsc::Receiver<()>, tx: async_channel::Sender<Msg>, max: usize) {
    thread::spawn(move || {
        let storage = match Storage::open() {
            Ok(s) => s,
            Err(e) => {
                eprintln!("cosmic-clip: base inaccessible: {e}");
                return;
            }
        };
        while clip_rx.recv().is_ok() {
            thread::sleep(Duration::from_millis(40)); // regroupe les rafales d'événements
            while clip_rx.try_recv().is_ok() {}
            let res = match clipboard::capture() {
                Some(Captured::Text(t)) => storage.insert_text(&t, preview::classify(&t), max),
                Some(Captured::Image(b, mime)) => storage.insert_image(&b, mime, max),
                None => continue,
            };
            match res {
                Ok(()) => {
                    let _ = tx.send_blocking(Msg::Changed);
                }
                Err(e) => eprintln!("cosmic-clip: enregistrement ignoré: {e}"),
            }
        }
    });
}
