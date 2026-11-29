//! Persistance SQLite + fichiers images (hors base) + nettoyage des orphelins.

use anyhow::Result;
use rusqlite::{params, Connection};
use sha2::{Digest, Sha256};
use std::{
    collections::HashSet,
    fs,
    os::unix::fs::PermissionsExt,
    path::PathBuf,
    time::{SystemTime, UNIX_EPOCH},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Text,
    Code,
    Url,
    Color,
    Image,
}

impl Kind {
    fn as_str(self) -> &'static str {
        match self {
            Kind::Text => "text",
            Kind::Code => "code",
            Kind::Url => "url",
            Kind::Color => "color",
            Kind::Image => "image",
        }
    }
    fn parse(s: &str) -> Kind {
        match s {
            "code" => Kind::Code,
            "url" => Kind::Url,
            "color" => Kind::Color,
            "image" => Kind::Image,
            _ => Kind::Text,
        }
    }
}

#[derive(Clone, Debug)]
pub struct Entry {
    pub id: i64,
    pub kind: Kind,
    pub content: String,
    pub hash: String,
    pub mime: String,
    pub pinned: bool,
    pub created_ms: i64,
    pub img_w: u32,
    pub img_h: u32,
    pub img_bytes: u64,
}

impl Entry {
    pub fn image_path(&self) -> PathBuf {
        image_file(&self.hash, &self.mime)
    }
    pub fn thumb_path(&self) -> PathBuf {
        thumb_file(&self.hash)
    }
}

pub fn data_dir() -> PathBuf {
    std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| crate::config::home().join(".local/share"))
        .join("cosmic-clip")
}
fn images_dir() -> PathBuf {
    data_dir().join("images")
}
fn thumbs_dir() -> PathBuf {
    data_dir().join("thumbs")
}
fn ext_for(mime: &str) -> &'static str {
    match mime {
        "image/jpeg" => "jpg",
        "image/webp" => "webp",
        _ => "png",
    }
}
fn image_file(hash: &str, mime: &str) -> PathBuf {
    images_dir().join(format!("{hash}.{}", ext_for(mime)))
}
fn thumb_file(hash: &str) -> PathBuf {
    thumbs_dir().join(format!("{hash}.png"))
}
fn remove_image_files(hash: &str, mime: &str) {
    let _ = fs::remove_file(image_file(hash, mime));
    let _ = fs::remove_file(thumb_file(hash));
}

pub fn now_ms() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}

fn sha256_hex(parts: &[&[u8]]) -> String {
    let mut h = Sha256::new();
    for p in parts {
        h.update(p);
    }
    format!("{:x}", h.finalize())
}

pub struct Storage {
    conn: Connection,
}

impl Storage {
    pub fn open() -> Result<Self> {
        let dir = data_dir();
        fs::create_dir_all(images_dir())?;
        fs::create_dir_all(thumbs_dir())?;
        let _ = fs::set_permissions(&dir, fs::Permissions::from_mode(0o700));
        let conn = Connection::open(dir.join("history.db"))?;
        conn.busy_timeout(std::time::Duration::from_secs(3))?;
        conn.execute_batch(
            "PRAGMA journal_mode=WAL;
             PRAGMA synchronous=NORMAL;
             CREATE TABLE IF NOT EXISTS entries (
               id         INTEGER PRIMARY KEY AUTOINCREMENT,
               kind       TEXT    NOT NULL,
               content    TEXT    NOT NULL DEFAULT '',
               hash       TEXT    NOT NULL UNIQUE,
               mime       TEXT    NOT NULL DEFAULT 'text/plain',
               pinned     INTEGER NOT NULL DEFAULT 0,
               created_ms INTEGER NOT NULL,
               img_w      INTEGER NOT NULL DEFAULT 0,
               img_h      INTEGER NOT NULL DEFAULT 0,
               img_bytes  INTEGER NOT NULL DEFAULT 0
             );
             CREATE INDEX IF NOT EXISTS idx_entries_order ON entries(pinned DESC, created_ms DESC);",
        )?;
        Ok(Self { conn })
    }

    /// Remonte l'entrée en tête si elle existe déjà (déduplication).
    fn bump(&self, hash: &str) -> Result<bool> {
        let n = self
            .conn
            .execute("UPDATE entries SET created_ms = ?1 WHERE hash = ?2", params![now_ms(), hash])?;
        Ok(n > 0)
    }

    pub fn insert_text(&self, text: &str, kind: Kind, max: usize) -> Result<()> {
        let hash = sha256_hex(&[b"text:", text.as_bytes()]);
        if self.bump(&hash)? {
            return Ok(());
        }
        self.conn.execute(
            "INSERT INTO entries (kind, content, hash, mime, created_ms) VALUES (?1, ?2, ?3, 'text/plain', ?4)",
            params![kind.as_str(), text, hash, now_ms()],
        )?;
        self.prune(max)
    }

    pub fn insert_image(&self, bytes: &[u8], mime: &str, max: usize) -> Result<()> {
        let hash = sha256_hex(&[b"image:", bytes]);
        if self.bump(&hash)? {
            return Ok(());
        }
        let img = image::load_from_memory(bytes)?;
        let (w, h) = (img.width(), img.height());
        fs::write(image_file(&hash, mime), bytes)?;
        let thumb = if w <= 256 && h <= 128 { img } else { img.thumbnail(256, 128) };
        thumb.save_with_format(thumb_file(&hash), image::ImageFormat::Png)?;
        self.conn.execute(
            "INSERT INTO entries (kind, hash, mime, created_ms, img_w, img_h, img_bytes)
             VALUES ('image', ?1, ?2, ?3, ?4, ?5, ?6)",
            params![hash, mime, now_ms(), w, h, bytes.len() as i64],
        )?;
        self.prune(max)
    }

    pub fn list(&self) -> Result<Vec<Entry>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, kind, content, hash, mime, pinned, created_ms, img_w, img_h, img_bytes
             FROM entries ORDER BY pinned DESC, created_ms DESC, id DESC",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(Entry {
                id: r.get(0)?,
                kind: Kind::parse(&r.get::<_, String>(1)?),
                content: r.get(2)?,
                hash: r.get(3)?,
                mime: r.get(4)?,
                pinned: r.get::<_, i64>(5)? != 0,
                created_ms: r.get(6)?,
                img_w: r.get::<_, i64>(7)? as u32,
                img_h: r.get::<_, i64>(8)? as u32,
                img_bytes: r.get::<_, i64>(9)? as u64,
            })
        })?;
        Ok(rows.collect::<std::result::Result<Vec<_>, _>>()?)
    }

    pub fn delete(&self, id: i64) -> Result<()> {
        let found: Option<(String, String, String)> = self
            .conn
            .query_row("SELECT kind, hash, mime FROM entries WHERE id = ?1", [id], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?))
            })
            .ok();
        self.conn.execute("DELETE FROM entries WHERE id = ?1", [id])?;
        if let Some((kind, hash, mime)) = found {
            if kind == "image" {
                remove_image_files(&hash, &mime);
            }
        }
        Ok(())
    }

    pub fn toggle_pin(&self, id: i64) -> Result<()> {
        self.conn.execute("UPDATE entries SET pinned = 1 - pinned WHERE id = ?1", [id])?;
        Ok(())
    }

    /// Supprime tout sauf les épinglés (et leurs fichiers images).
    pub fn clear_unpinned(&self) -> Result<()> {
        let doomed = self.image_rows("SELECT hash, mime FROM entries WHERE pinned = 0 AND kind = 'image'", [])?;
        self.conn.execute("DELETE FROM entries WHERE pinned = 0", [])?;
        for (hash, mime) in doomed {
            remove_image_files(&hash, &mime);
        }
        Ok(())
    }

    /// Purge par limite : garde les `max` plus récents non épinglés.
    fn prune(&self, max: usize) -> Result<()> {
        let old: Vec<(i64, String, String, String)> = {
            let mut stmt = self.conn.prepare(
                "SELECT id, kind, hash, mime FROM entries WHERE pinned = 0
                 ORDER BY created_ms DESC, id DESC LIMIT -1 OFFSET ?1",
            )?;
            let rows = stmt.query_map([max as i64], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?;
            rows.collect::<std::result::Result<Vec<_>, _>>()?
        };
        for (id, kind, hash, mime) in old {
            self.conn.execute("DELETE FROM entries WHERE id = ?1", [id])?;
            if kind == "image" {
                remove_image_files(&hash, &mime);
            }
        }
        Ok(())
    }

    fn image_rows<P: rusqlite::Params>(&self, sql: &str, p: P) -> Result<Vec<(String, String)>> {
        let mut stmt = self.conn.prepare(sql)?;
        let rows = stmt.query_map(p, |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok(rows.collect::<std::result::Result<Vec<_>, _>>()?)
    }

    /// Supprime les fichiers (images + miniatures) qui ne correspondent à aucune entrée.
    pub fn cleanup_orphans(&self) -> Result<()> {
        let known: HashSet<String> =
            self.image_rows("SELECT hash, mime FROM entries WHERE kind = 'image'", [])?
                .into_iter()
                .map(|(h, _)| h)
                .collect();
        for dir in [images_dir(), thumbs_dir()] {
            let Ok(rd) = fs::read_dir(dir) else { continue };
            for f in rd.flatten() {
                let stem = f.path().file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
                if !known.contains(&stem) {
                    let _ = fs::remove_file(f.path());
                }
            }
        }
        Ok(())
    }
}
