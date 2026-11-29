//! Détection du type de contenu + helpers d'affichage (couleurs, URLs, code, durées, tailles).

use crate::storage::Kind;

pub fn classify(text: &str) -> Kind {
    let t = text.trim();
    if parse_color(t).is_some() {
        Kind::Color
    } else if url_domain(t).is_some() {
        Kind::Url
    } else if looks_like_code(t) {
        Kind::Code
    } else {
        Kind::Text
    }
}

// ---------------------------------------------------------------- couleurs

/// Renvoie (r, g, b, a) dans [0, 1].
pub fn parse_color(s: &str) -> Option<(f64, f64, f64, f64)> {
    let s = s.trim();
    if s.is_empty() || s.len() > 64 || s.contains('\n') {
        return None;
    }
    if let Some(hex) = s.strip_prefix('#') {
        return parse_hex(hex);
    }
    let lower = s.to_ascii_lowercase();
    let (func, rest) = lower.split_once('(')?;
    let inner = rest.strip_suffix(')')?;
    let toks: Vec<&str> = inner
        .split(|c: char| c == ',' || c == '/' || c.is_whitespace())
        .filter(|t| !t.is_empty())
        .collect();
    if toks.len() < 3 || toks.len() > 4 {
        return None;
    }
    let alpha = match toks.get(3) {
        Some(t) => num(t, 1.0)?.clamp(0.0, 1.0),
        None => 1.0,
    };
    match func.trim() {
        "rgb" | "rgba" => {
            let r = num(toks[0], 255.0)?.clamp(0.0, 255.0) / 255.0;
            let g = num(toks[1], 255.0)?.clamp(0.0, 255.0) / 255.0;
            let b = num(toks[2], 255.0)?.clamp(0.0, 255.0) / 255.0;
            Some((r, g, b, alpha))
        }
        "hsl" | "hsla" => {
            let h = toks[0].trim_end_matches("deg").parse::<f64>().ok()?;
            let sat = num(toks[1], 1.0)?.clamp(0.0, 1.0);
            let lig = num(toks[2], 1.0)?.clamp(0.0, 1.0);
            let (r, g, b) = hsl_to_rgb(h.rem_euclid(360.0), sat, lig);
            Some((r, g, b, alpha))
        }
        _ => None,
    }
}

/// "50%" -> 0.5 * scale ; "128" -> 128
fn num(tok: &str, scale: f64) -> Option<f64> {
    match tok.strip_suffix('%') {
        Some(p) => Some(p.parse::<f64>().ok()? / 100.0 * scale),
        None => tok.parse::<f64>().ok(),
    }
}

fn parse_hex(h: &str) -> Option<(f64, f64, f64, f64)> {
    if !h.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    let v = |i: usize, n: usize| u8::from_str_radix(&h[i..i + n], 16).ok();
    let (r, g, b, a) = match h.len() {
        3 | 4 => {
            let d = |i: usize| v(i, 1).map(|x| x * 17);
            (d(0)?, d(1)?, d(2)?, if h.len() == 4 { d(3)? } else { 255 })
        }
        6 | 8 => (v(0, 2)?, v(2, 2)?, v(4, 2)?, if h.len() == 8 { v(6, 2)? } else { 255 }),
        _ => return None,
    };
    Some((r as f64 / 255.0, g as f64 / 255.0, b as f64 / 255.0, a as f64 / 255.0))
}

fn hsl_to_rgb(h: f64, s: f64, l: f64) -> (f64, f64, f64) {
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let x = c * (1.0 - ((h / 60.0) % 2.0 - 1.0).abs());
    let m = l - c / 2.0;
    let (r, g, b) = match h as u32 {
        0..=59 => (c, x, 0.0),
        60..=119 => (x, c, 0.0),
        120..=179 => (0.0, c, x),
        180..=239 => (0.0, x, c),
        240..=299 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    (r + m, g + m, b + m)
}

// -------------------------------------------------------------------- URLs

/// Si `s` est une URL seule (une ligne, sans espace), renvoie son domaine.
pub fn url_domain(s: &str) -> Option<String> {
    let t = s.trim();
    if t.is_empty() || t.len() > 2048 || t.chars().any(char::is_whitespace) {
        return None;
    }
    let rest = ["https://", "http://", "ftp://", "ftps://", "sftp://", "ssh://"]
        .iter()
        .find_map(|p| t.strip_prefix(p))
        .or_else(|| t.strip_prefix("www.").map(|_| t))?;
    let host = rest.split(['/', '?', '#']).next()?;
    let host = host.rsplit('@').next()?; // retire user:pass@
    let host = host.split(':').next()?; // retire le port
    if host.is_empty() || !host.contains('.') && host != "localhost" {
        return None;
    }
    Some(host.trim_start_matches("www.").to_string())
}

// ------------------------------------------------------------------- code

pub fn looks_like_code(s: &str) -> bool {
    let t = s.trim();
    if t.len() < 3 {
        return false;
    }
    let first = t.chars().next().unwrap();
    let last = t.chars().last().unwrap();
    if ((first == '{' && last == '}') || (first == '[' && last == ']')) && (t.contains('"') || t.contains(':')) {
        return true; // JSON probable
    }
    const KEYWORDS: [&str; 22] = [
        "fn ", "let ", "const ", "var ", "def ", "class ", "import ", "from ", "#include", "function ", "return ",
        "public ", "private ", "if (", "for (", "while (", "=>", "::", "->", "</", "SELECT ", "<?php",
    ];
    let kw = KEYWORDS.iter().filter(|k| t.contains(*k)).count();
    let total = t.chars().count().max(1);
    let sym = t.chars().filter(|c| matches!(c, '{' | '}' | ';' | '(' | ')' | '<' | '>' | '=')).count();
    let ratio = sym as f64 / total as f64;
    let lines = t.lines().count();
    let semis = t.lines().filter(|l| l.trim_end().ends_with(';')).count();
    if lines >= 2 {
        (kw >= 1 && ratio > 0.03) || ratio > 0.08 || semis >= 2
    } else {
        kw >= 1 && ratio > 0.06
    }
}

// ------------------------------------------------------------ présentation

/// Extrait `max_lines` lignes non vides, chacune coupée à `max_cols` caractères.
pub fn snippet(s: &str, max_lines: usize, max_cols: usize) -> String {
    let mut out: Vec<String> = Vec::new();
    let mut truncated = false;
    for line in s.lines().filter(|l| !l.trim().is_empty()) {
        if out.len() == max_lines {
            truncated = true;
            break;
        }
        let line = line.trim_end().replace('\t', "    ");
        if line.chars().count() > max_cols {
            let cut: String = line.chars().take(max_cols).collect();
            out.push(format!("{cut}…"));
        } else {
            out.push(line);
        }
    }
    let mut r = out.join("\n");
    if truncated {
        r.push_str("\n…");
    }
    r
}

/// (nombre de lignes, nombre de caractères)
pub fn text_stats(s: &str) -> (usize, usize) {
    (s.lines().count().max(1), s.chars().count())
}

pub fn thousands(n: usize) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            out.push('\u{a0}');
        }
        out.push(c);
    }
    out
}

pub fn relative_time(now_ms: i64, ts_ms: i64) -> String {
    let s = ((now_ms - ts_ms) / 1000).max(0);
    match s {
        0..=9 => "à l'instant".into(),
        10..=59 => format!("il y a {s} s"),
        60..=3599 => format!("il y a {} min", s / 60),
        3600..=86399 => format!("il y a {} h", s / 3600),
        86400..=5_183_999 => format!("il y a {} j", s / 86400),
        _ => format!("il y a {} mois", s / 2_592_000),
    }
}

pub fn human_size(bytes: u64) -> String {
    if bytes < 1024 {
        format!("{bytes} o")
    } else if bytes < 1024 * 1024 {
        format!("{} Ko", (bytes as f64 / 1024.0).round() as u64)
    } else {
        format!("{:.1} Mo", bytes as f64 / 1048576.0).replace('.', ",")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colors() {
        assert!(parse_color("#fff").is_some());
        assert!(parse_color("#1E90FF").is_some());
        assert!(parse_color("#1E90FF80").is_some());
        assert!(parse_color("rgb(10, 20, 30)").is_some());
        assert!(parse_color("rgba(10 20 30 / 50%)").is_some());
        assert!(parse_color("hsl(210, 50%, 40%)").is_some());
        assert!(parse_color("#12345").is_none());
        assert!(parse_color("hello").is_none());
        let (r, g, b, _) = parse_color("hsl(0, 100%, 50%)").unwrap();
        assert!((r - 1.0).abs() < 1e-9 && g.abs() < 1e-9 && b.abs() < 1e-9);
    }

    #[test]
    fn urls() {
        assert_eq!(url_domain("https://www.example.com/a?b=1").as_deref(), Some("example.com"));
        assert_eq!(url_domain("http://user@host.io:8080/x").as_deref(), Some("host.io"));
        assert!(url_domain("hello world https://x.com").is_none());
        assert!(url_domain("https://nodot").is_none());
    }

    #[test]
    fn kinds() {
        assert_eq!(classify("#ff8800"), Kind::Color);
        assert_eq!(classify("https://rust-lang.org"), Kind::Url);
        assert_eq!(classify("{\"a\": 1}"), Kind::Code);
        assert_eq!(classify("fn main() {\n    println!(\"x\");\n}"), Kind::Code);
        assert_eq!(classify("Bonjour tout le monde, ceci est une phrase."), Kind::Text);
    }

    #[test]
    fn display() {
        assert_eq!(human_size(250_880), "245 Ko");
        assert_eq!(relative_time(180_000, 0), "il y a 3 min");
        assert_eq!(thousands(1830), "1\u{a0}830");
    }
}
