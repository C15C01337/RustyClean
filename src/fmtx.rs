//! Small formatting helpers: sizes, ages, counts, paths.

use std::borrow::Cow;
use std::path::{MAIN_SEPARATOR, Path};
use std::time::{SystemTime, UNIX_EPOCH};
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

pub const MINUTE: i64 = 60;
pub const HOUR: i64 = 3600;
pub const DAY: i64 = 86_400;

pub fn now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

/// A file time as unix seconds (0 = unknown).
pub fn unix(t: std::io::Result<SystemTime>) -> i64 {
    t.ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map(|d| d.as_secs() as i64).unwrap_or(0)
}

/// `14.0 GB`, `512 MB`, `1.23 GB`, `880 B`.
pub fn bytes(b: u64) -> String {
    const UNITS: [&str; 6] = ["B", "KB", "MB", "GB", "TB", "PB"];
    if b < 1024 {
        return format!("{b} B");
    }
    let mut v = b as f64;
    let mut i = 0;
    while v >= 1024.0 && i < UNITS.len() - 1 {
        v /= 1024.0;
        i += 1;
    }
    if v >= 100.0 {
        format!("{v:.0} {}", UNITS[i])
    } else if v >= 10.0 {
        format!("{v:.1} {}", UNITS[i])
    } else {
        format!("{v:.2} {}", UNITS[i])
    }
}

/// Compact age for table cells: `now`, `5m`, `3h`, `2d`, `3w`, `4mo`, `2y`.
pub fn short_age(secs: i64) -> String {
    if secs < 0 {
        return "now".into();
    }
    match secs {
        s if s < MINUTE => "now".into(),
        s if s < HOUR => format!("{}m", s / MINUTE),
        s if s < DAY => format!("{}h", s / HOUR),
        s if s < 14 * DAY => format!("{}d", s / DAY),
        s if s < 60 * DAY => format!("{}w", s / (7 * DAY)),
        s if s < 730 * DAY => format!("{}mo", s / (30 * DAY)),
        s => format!("{}y", s / (365 * DAY)),
    }
}

/// Human age for sentences: `3 hours`, `2 days`, `5 months`.
pub fn ago(secs: i64) -> String {
    let secs = secs.max(0);
    let (n, unit) = match secs {
        s if s < MINUTE => return "moments".into(),
        s if s < HOUR => (s / MINUTE, "minute"),
        s if s < DAY => (s / HOUR, "hour"),
        s if s < 60 * DAY => (s / DAY, "day"),
        s if s < 730 * DAY => (s / (30 * DAY), "month"),
        s => (s / (365 * DAY), "year"),
    };
    format!("{n} {unit}{}", if n == 1 { "" } else { "s" })
}

/// `1,234,567`
pub fn count(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::with_capacity(s.len() + s.len() / 3);
    for (i, ch) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

/// Make text from the filesystem safe to print to a terminal.
///
/// File names in shared temp dirs are chosen by any local user; printed raw,
/// an escape sequence in one could rewrite the screen, retitle the terminal or
/// set the clipboard. Control characters are shown as visible escapes instead.
/// (The TUI does not need this: ratatui drops control characters itself.)
pub fn printable(s: &str) -> Cow<'_, str> {
    if !s.chars().any(char::is_control) {
        return Cow::Borrowed(s);
    }
    Cow::Owned(s.chars().map(|c| if c.is_control() { c.escape_default().to_string() } else { c.to_string() }).collect())
}

/// Replace the home prefix with `~`.
pub fn tilde(p: &Path, home: &Path) -> String {
    if let Ok(rest) = p.strip_prefix(home) {
        if rest.as_os_str().is_empty() {
            return "~".into();
        }
        return format!("~{MAIN_SEPARATOR}{}", rest.display());
    }
    p.display().to_string()
}

pub fn width(s: &str) -> usize {
    UnicodeWidthStr::width(s)
}

/// Keep the end of `s`, prefixing `…` when it does not fit in `w` columns.
pub fn trunc_left(s: &str, w: usize) -> String {
    if width(s) <= w {
        return s.to_string();
    }
    if w == 0 {
        return String::new();
    }
    let mut out: Vec<char> = Vec::new();
    let mut used = 1; // the ellipsis
    for ch in s.chars().rev() {
        let cw = ch.width().unwrap_or(0);
        if used + cw > w {
            break;
        }
        used += cw;
        out.push(ch);
    }
    out.push('…');
    out.iter().rev().collect()
}

/// Keep the start of `s`, suffixing `…` when it does not fit in `w` columns.
pub fn trunc_right(s: &str, w: usize) -> String {
    if width(s) <= w {
        return s.to_string();
    }
    if w == 0 {
        return String::new();
    }
    let mut out = String::new();
    let mut used = 1;
    for ch in s.chars() {
        let cw = ch.width().unwrap_or(0);
        if used + cw > w {
            break;
        }
        used += cw;
        out.push(ch);
    }
    out.push('…');
    out
}

/// Pad (or cut) to exactly `w` columns, aligned left.
pub fn pad_right(s: &str, w: usize) -> String {
    let t = trunc_right(s, w);
    let tw = width(&t);
    format!("{t}{}", " ".repeat(w.saturating_sub(tw)))
}

/// Pad (or cut) to exactly `w` columns, aligned right.
pub fn pad_left(s: &str, w: usize) -> String {
    let t = trunc_right(s, w);
    let tw = width(&t);
    format!("{}{t}", " ".repeat(w.saturating_sub(tw)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_bytes() {
        assert_eq!(bytes(0), "0 B");
        assert_eq!(bytes(1023), "1023 B");
        assert_eq!(bytes(1024), "1.00 KB");
        assert_eq!(bytes(15 * 1024 * 1024 * 1024), "15.0 GB");
        assert_eq!(bytes(512 * 1024 * 1024), "512 MB");
    }

    #[test]
    fn formats_counts_and_ages() {
        assert_eq!(count(0), "0");
        assert_eq!(count(1234), "1,234");
        assert_eq!(count(1234567), "1,234,567");
        assert_eq!(short_age(30), "now");
        assert_eq!(short_age(3 * HOUR), "3h");
        assert_eq!(short_age(3 * DAY), "3d");
        assert_eq!(ago(DAY), "1 day");
        assert_eq!(ago(5 * HOUR), "5 hours");
    }

    #[test]
    fn truncates_by_width() {
        assert_eq!(trunc_left("/home/user/projects/app", 10), "…jects/app");
        assert_eq!(trunc_right("node_modules", 6), "node_…");
        assert_eq!(pad_left("7", 3), "  7");
        assert_eq!(width(&pad_right("héllo", 8)), 8);
    }

    #[test]
    fn printable_escapes_control_characters() {
        assert!(matches!(printable("node_modules · app"), Cow::Borrowed(_)));
        assert_eq!(printable("evil\u{1b}]52;c;aGk=\u{7}name"), "evil\\u{1b}]52;c;aGk=\\u{7}name");
        assert_eq!(printable("tab\there"), "tab\\there");
    }

    #[test]
    fn tilde_paths() {
        let home = Path::new("/home/u");
        assert_eq!(tilde(&home.join("code"), home), if cfg!(windows) { "~\\code" } else { "~/code" });
        assert_eq!(tilde(Path::new("/tmp/x"), home), "/tmp/x");
    }
}
