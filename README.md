# cosmic-clip

![Rust](https://img.shields.io/badge/Rust-1.88%2B-orange?logo=rust)
![GTK4](https://img.shields.io/badge/UI-GTK4%20%2B%20layer--shell-4A86CF?logo=gtk)
![Wayland](https://img.shields.io/badge/Wayland-COSMIC-blue)
![License](https://img.shields.io/badge/License-MIT-green)

Un gestionnaire d'historique de presse-papiers ultra-rapide pour **COSMIC (Wayland)**, inspiré de `Win + V`.  
Binaire unique en Rust, daemon résident léger et popup instantanée maintenue prête en mémoire.


[Aperçu de cosmic-clip](assets/screenshot.png)


## Fonctionnalités

- **Instantané** : le daemon tourne en arrière-plan (`systemd --user`) et garde la fenêtre prête en mémoire.
- **Recherche et filtrage rapide** : filtrage en temps réel par texte ou par type (`image`, `url`, `couleur`, `code`, `pin`).
- **Texte et images** : aperçu des couleurs, miniatures d'images automatiques et déduplication SHA-256.
- **Épinglage** : les éléments épinglés restent en haut et survivent à la purge et à « Tout effacer ».
- **Respect de la vie privée** : ignore les contenus sensibles marqués `x-kde-passwordManagerHint` (KeePassXC, Bitwarden, etc.).
- **Collage automatique (optionnel)** : insertion directe dans le champ actif via `ydotool` ou `wtype`.

## Commandes CLI

```bash
cosmic-clip daemon   # Lance le service en arrière-plan (écoute le presse-papiers)
cosmic-clip toggle   # Ouvre/ferme la popup via socket Unix (à lier à Super + V)
cosmic-clip show     # Affiche la popup
cosmic-clip hide     # Masque la popup
cosmic-clip quit     # Arrête proprement le daemon
```

## Installation

### 1. Dépendances système

**Pop!_OS / Ubuntu 24.04** (`gtk4-layer-shell` n'étant pas dans les dépôts, il est compilé dans `/tmp`) :
```bash
sudo apt update && sudo apt install -y build-essential pkg-config git meson ninja-build \
  libgtk-4-dev libwayland-dev wayland-protocols gobject-introspection \
  libgirepository1.0-dev wl-clipboard

git clone --depth 1 --branch v1.0.4 [https://github.com/wmww/gtk4-layer-shell.git](https://github.com/wmww/gtk4-layer-shell.git) /tmp/gtk4-layer-shell
cd /tmp/gtk4-layer-shell
meson setup build -Dexamples=false -Ddocs=false -Dtests=false -Dvapi=false --prefix=/usr/local
ninja -C build && sudo ninja -C build install && sudo ldconfig
cd - && rm -rf /tmp/gtk4-layer-shell
```

**Fedora :**
```bash
sudo dnf install gcc pkgconf-pkg-config gtk4-devel gtk4-layer-shell-devel wl-clipboard
```

**Arch Linux :**
```bash
sudo pacman -S base-devel gtk4 gtk4-layer-shell wl-clipboard
```

**Rust (version 1.88 ou supérieure)** via `rustup` :
```bash
curl --proto '=https' --tlsv1.2 -sSf [https://sh.rustup.rs](https://sh.rustup.rs) | sh
```

### 2. Compilation et installation du binaire

```bash
git clone [https://github.com/Kaenoo/cosmic-clip.git](https://github.com/Kaenoo/cosmic-clip.git)
cd cosmic-clip

cargo build --release --locked
# Sur Pop!_OS / Ubuntu, si pkg-config ne trouve pas gtk4-layer-shell :
# PKG_CONFIG_PATH=/usr/local/lib/x86_64-linux-gnu/pkgconfig cargo build --release --locked

install -Dm755 target/release/cosmic-clip ~/.local/bin/cosmic-clip
```

### 3. Activer le service systemd utilisateur

```bash
install -Dm644 contrib/cosmic-clip.service ~/.config/systemd/user/cosmic-clip.service
systemctl --user daemon-reload
systemctl --user enable --now cosmic-clip.service
```

Vérifier l'état et les logs :
```bash
systemctl --user status cosmic-clip.service
journalctl --user -u cosmic-clip -f
```

> Le service est rattaché à `graphical-session.target`, démarré par `cosmic-session`. Le daemon retrouve automatiquement le socket Wayland même si `WAYLAND_DISPLAY` n'est pas exporté vers systemd.

### 4. Configurer le raccourci `Super + V` dans COSMIC

1. Ouvre **Paramètres → Clavier → Raccourcis clavier → Raccourcis personnalisés → Ajouter un raccourci**.
2. **Nom** : `cosmic-clip`
3. **Commande** : `/home/TON_UTILISATEUR/.local/bin/cosmic-clip toggle` *(utilise le chemin absolu, `~/.local/bin` n'étant pas toujours dans le `PATH` de la session)*.
4. **Raccourci** : appuie sur **Super + V** (retire l'ancienne affectation en cas de conflit).

## Utilisation

| Touche | Action |
|---|---|
| Saisie texte | Filtre instantané (mots-clés : `image`, `url`, `couleur`, `code`, `pin`) |
| `↑` / `↓` | Naviguer dans l'historique |
| `Entrée` / Clic | Remettre dans le presse-papiers (et coller si `autopaste` est actif) |
| `Suppr` | Supprimer l'élément sélectionné (curseur en fin de champ de recherche) |
| `Ctrl + P` | Épingler / désépingler l'élément |
| `Échap` / Clic extérieur | Fermer la popup |

## Configuration

Le fichier `~/.config/cosmic-clip/config.toml` est généré au premier lancement (pense à exécuter `systemctl --user restart cosmic-clip.service` après toute modification).

Options principales : `max_entries`, dimensions et marges de la popup, `theme` (`auto` / `dark` / `light`), `autopaste`, `paste_command`.

### Collage automatique sur COSMIC

Le collage automatique est désactivé par défaut. Sur `cosmic-comp`, les modificateurs (`Ctrl`) envoyés via `wtype` peuvent être ignorés : il est recommandé d'utiliser **`ydotool`** (qui simule le clavier via `/dev/uinput`).

1. Installe `ydotool` / `ydotoold`, ajoute ton utilisateur au groupe `input` avec la règle udev pour `/dev/uinput`, puis démarre `ydotoold`.
2. Active le collage dans `~/.config/cosmic-clip/config.toml` :
   ```toml
   autopaste = true
   paste_command = ["ydotool", "key", "29:1", "47:1", "47:0", "29:0"]
   ```
3. Redémarre le service : `systemctl --user restart cosmic-clip.service`.

> **Limites :** le collage simule `Ctrl + V` (ne colle donc pas dans les terminaux qui attendent `Ctrl + Maj + V`) et attend ~180 ms que la fenêtre précédente reprenne le focus.

## Architecture et choix techniques

| Critère | `gtk4` + `gtk4-layer-shell` (Retenu) | `libcosmic` |
|---|---|---|
| Stabilité des API | Crates publiées sur crates.io (`gtk4 0.9`, `gtk4-layer-shell 0.4`) | Dépendance git mouvante |
| Layer-shell | Natif et mature | Via features instables |
| Thème COSMIC | Suit le mode sombre/clair | Intégration native complète |
| Reproductibilité | `Cargo.lock` figé | Dépend fortement du commit |

## Données et confidentialité

- **Stockage local** : `~/.local/share/cosmic-clip/history.db` (dossier en permissions `0700`).
- **Médias** : images dans `images/` et miniatures dans `thumbs/` (déduplication SHA-256, nettoyage automatique des fichiers orphelins).
- **Mots de passe** : les entrées portant le type MIME `x-kde-passwordManagerHint` sont automatiquement ignorées.
- **Limites** : texte jusqu'à 1 Mo, image jusqu'à 32 Mo.

## Licence

Distribué sous licence MIT. Voir le fichier `LICENSE` pour plus d'informations.