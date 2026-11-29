//! Configuration (~/.config/cosmic-clip/config.toml), créée avec des valeurs par défaut au 1er lancement.

use serde::Deserialize;
use std::{fs, path::PathBuf};

const DEFAULT_TOML: &str = r#"# Configuration de cosmic-clip
# Nombre maximal d'entrées non épinglées conservées
max_entries = 100

# Dimensions de la popup (pixels logiques) et marges par rapport au coin bas-droit
width = 400
height = 560
margin_right = 16
margin_bottom = 16

# "auto" (suit le thème COSMIC si détecté), "dark" ou "light"
theme = "auto"

# Collage automatique après la sélection (simule Ctrl+V via un outil externe).
# Limites : nécessite `wtype` (protocole virtual-keyboard) ou `ydotool` (+ ydotoold),
# et ne fonctionne pas dans les terminaux (qui attendent Ctrl+Maj+V).
autopaste = false
# Exemple wtype (défaut) :
paste_command = ["wtype", "-M", "ctrl", "v", "-m", "ctrl"]
# Exemple ydotool :
# paste_command = ["ydotool", "key", "29:1", "47:1", "47:0", "29:0"]
"#;

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct Config {
    pub max_entries: usize,
    pub width: i32,
    pub height: i32,
    pub margin_right: i32,
    pub margin_bottom: i32,
    pub theme: String,
    pub autopaste: bool,
    pub paste_command: Vec<String>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            max_entries: 100,
            width: 400,
            height: 560,
            margin_right: 16,
            margin_bottom: 16,
            theme: "auto".into(),
            autopaste: false,
            paste_command: ["wtype", "-M", "ctrl", "v", "-m", "ctrl"]
                .iter()
                .map(|s| s.to_string())
                .collect(),
        }
    }
}

pub fn home() -> PathBuf {
    std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("/tmp"))
}

pub fn config_home() -> PathBuf {
    std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| home().join(".config"))
}

impl Config {
    pub fn load() -> Self {
        let dir = config_home().join("cosmic-clip");
        let path = dir.join("config.toml");
        if !path.exists() {
            let _ = fs::create_dir_all(&dir);
            let _ = fs::write(&path, DEFAULT_TOML);
        }
        match fs::read_to_string(&path) {
            Ok(s) => match toml::from_str::<Config>(&s) {
                Ok(mut c) => {
                    c.max_entries = c.max_entries.max(1);
                    c
                }
                Err(e) => {
                    eprintln!("cosmic-clip: config invalide ({e}), valeurs par défaut utilisées");
                    Config::default()
                }
            },
            Err(_) => Config::default(),
        }
    }
}
