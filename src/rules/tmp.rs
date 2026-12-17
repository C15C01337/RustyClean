//! Classifying the top-level entries of temp directories (`/tmp`, `/var/tmp`).

use super::catalog::*;
use crate::fmtx::{DAY, HOUR};
use crate::model::Rule;
use std::fs::FileType;
use std::os::unix::fs::FileTypeExt;

#[derive(Debug)]
pub struct TmpMatch {
    pub rule: &'static Rule,
    pub label: String,
    pub group: Option<String>,
    pub recent_secs: i64,
}

#[derive(Debug)]
pub enum TmpClass {
    Match(TmpMatch),
    /// `/tmp/claude-<uid>`: list each child separately.
    ClaudeRoot,
    Protected(&'static str),
    Generic,
}

fn m(rule: &'static Rule, label: impl Into<String>, group: bool, recent_secs: i64) -> TmpClass {
    let label = label.into();
    TmpClass::Match(TmpMatch { rule, group: group.then(|| label.clone()), label, recent_secs })
}

const PROTECTED_EXACT: &[&str] = &[
    ".X11-unix",
    ".ICE-unix",
    ".XIM-unix",
    ".font-unix",
    ".Test-unix",
    "snap-private-tmp",
    "lost+found",
    ".wsl-pro",
    "wslg",
    ".wslg",
];

const PROTECTED_PREFIX: &[(&str, &str)] = &[
    ("systemd-private-", "systemd service private temp"),
    ("tmux-", "tmux server sockets"),
    ("ssh-", "ssh-agent socket"),
    ("dbus-", "D-Bus socket"),
    ("pulse-", "PulseAudio runtime"),
    ("krb5cc", "Kerberos ticket cache"),
    ("vscode-ipc-", "VS Code IPC socket"),
    ("hsperfdata_", "running JVM performance data"),
    ("gpg-", "GnuPG agent"),
    ("keyring-", "keyring daemon"),
    ("tracker-extract-", "GNOME tracker"),
    ("xauth", "X authority"),
    ("runtime-", "XDG runtime dir"),
    ("screen", "GNU screen sockets"),
];

/// Classify a top-level entry of a temp directory by name and type.
pub fn classify_tmp(name: &str, ft: &FileType) -> TmpClass {
    if ft.is_socket() || ft.is_fifo() || ft.is_block_device() || ft.is_char_device() {
        return TmpClass::Protected("socket or pipe of a running program");
    }
    if PROTECTED_EXACT.contains(&name) {
        return TmpClass::Protected("session socket directory");
    }
    for (p, why) in PROTECTED_PREFIX {
        if name.starts_with(p) {
            return TmpClass::Protected(why);
        }
    }
    if name.ends_with(".lock") || name.ends_with(".pid") || name.ends_with(".sock") {
        return TmpClass::Protected("lock / pid / socket file of a program");
    }
    if name.starts_with(".X") && name.ends_with("-lock") {
        return TmpClass::Protected("X server lock");
    }

    if ft.is_dir() && is_claude_root(name) {
        return TmpClass::ClaudeRoot;
    }
    // Bun-compiled CLIs unpack embedded native modules as hidden .so / .node files.
    if name.starts_with('.') && (name.ends_with(".so") || name.ends_with(".node")) && !ft.is_dir() {
        return m(&NATIVE_LIBS, "Extracted native libraries", true, HOUR);
    }
    if let Some((rule, label)) = browser_tmp(name) {
        return m(rule, label, true, 6 * HOUR);
    }
    if let Some(label) = dev_tmp(name) {
        return m(&DEV_TMP, label, true, HOUR);
    }
    if let Some(tool) = ai_tool(name) {
        return m(&AI_TMP, format!("{tool} temp files"), true, DAY);
    }
    TmpClass::Generic
}

fn is_claude_root(name: &str) -> bool {
    name.strip_prefix("claude-").is_some_and(|rest| !rest.is_empty() && rest.bytes().all(|b| b.is_ascii_digit()))
}

/// `-home-me-projects-app` (Claude Code's project slug) back to `/home/me/projects/app`.
pub fn claude_slug_to_path(slug: &str) -> Option<String> {
    slug.starts_with('-').then(|| slug.replace('-', "/"))
}

/// Friendly names for the non-project folders inside /tmp/claude-<uid>.
pub fn claude_special(name: &str) -> Option<&'static str> {
    match name {
        "s" => Some("session scratchpads"),
        "bash-edit-diff" => Some("bash edit diffs"),
        "bundled-skills" => Some("bundled skills"),
        _ => None,
    }
}

/// The `mkdtemp()` stem of a name: `acme-test-fixtures-5dnYoK` → `acme-test-fixtures-*`,
/// `tmp5egxblwu` → `tmp*`. None when the name does not end in a random-looking token.
pub fn temp_stem(name: &str) -> Option<String> {
    let rest = name.strip_prefix("tmp").filter(|r| r.len() == 8);
    if let Some(r) = rest
        && r.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
    {
        return Some("tmp*".into());
    }
    let idx = name.rfind(['-', '_', '.'])?;
    let (prefix, suffix) = (&name[..idx], &name[idx + 1..]);
    if prefix.len() < 2 || !(5..=16).contains(&suffix.len()) {
        return None;
    }
    if !suffix.bytes().all(|b| b.is_ascii_alphanumeric()) {
        return None;
    }
    let digit = suffix.bytes().any(|b| b.is_ascii_digit());
    let upper = suffix.bytes().any(|b| b.is_ascii_uppercase());
    let lower = suffix.bytes().any(|b| b.is_ascii_lowercase());
    // "fixtures" or "release" are words, not random tokens.
    if !(digit || (upper && lower)) {
        return None;
    }
    Some(format!("{}{}*", prefix, &name[idx..idx + 1]))
}

fn browser_tmp(name: &str) -> Option<(&'static Rule, &'static str)> {
    const PROFILES: &[&str] = &[
        "org.chromium.Chromium.",
        ".org.chromium.Chromium.",
        "com.google.Chrome.",
        ".com.google.Chrome.",
        "playwright_chromiumdev_profile-",
        "playwright_firefoxdev_profile-",
        "puppeteer_dev_chrome_profile-",
        "puppeteer_dev_firefox_profile-",
        "scoped_dir",
        "rust_mozprofile",
        "chrome-profile",
        "chrome_profile",
        "chrome-user-data",
        "chromium-profile",
        "lighthouse.",
        "tmpaddon",
    ];
    const ARTIFACTS: &[&str] = &["playwright-artifacts-", "playwright-mcp-output", "playwright-"];
    if PROFILES.iter().any(|p| name.starts_with(p)) {
        return Some((&BROWSER_PROFILE, "Headless browser profiles"));
    }
    if ARTIFACTS.iter().any(|p| name.starts_with(p)) {
        return Some((&BROWSER_ARTIFACTS, "Playwright artifacts"));
    }
    None
}

fn dev_tmp(name: &str) -> Option<&'static str> {
    const TABLE: &[(&str, &str)] = &[
        ("node-compile-cache", "Node.js compile cache"),
        ("v8-compile-cache", "v8-compile-cache"),
        ("jiti", "jiti transpile cache"),
        ("tsx-", "tsx cache"),
        ("yarn--", "Yarn temp"),
        ("npm-", "npm temp"),
        ("pytest-of-", "pytest temp dirs"),
        ("pip-", "pip build temp"),
        ("go-build", "Go build temp"),
        ("gopls-", "gopls temp"),
        ("cargo-install", "Cargo install temp"),
        (".cargo-install", "Cargo install temp"),
        ("rustdoctest", "rustdoc temp"),
        ("vscode-typescript", "TypeScript server temp"),
        ("esbuild-", "esbuild temp"),
        (".esbuild", "esbuild temp"),
        ("deno-", "Deno temp"),
        ("bun-", "Bun temp"),
        (".bun-", "Bun temp"),
        ("uv-", "uv temp"),
        ("mypy-", "mypy temp"),
        ("babel-", "Babel temp"),
        ("ccache-tmp", "ccache temp"),
    ];
    TABLE.iter().find(|(p, _)| name.starts_with(p)).map(|(_, l)| *l)
}

/// Map a temp entry to the AI coding tool that likely created it.
pub fn ai_tool(name: &str) -> Option<&'static str> {
    const TOOLS: &[(&str, &str)] = &[
        ("claude", "Claude Code"),
        ("codex", "Codex"),
        ("everysphere", "Cursor"),
        ("anysphere", "Cursor"),
        ("cursor", "Cursor"),
        ("gemini", "Gemini CLI"),
        ("antigravity", "Antigravity"),
        ("opencode", "OpenCode"),
        ("aider", "Aider"),
        ("kimi", "Kimi"),
        ("qoder", "Qoder"),
        ("kiro", "Kiro"),
        ("cline", "Cline"),
        ("zcode", "ZCode"),
        ("windsurf", "Windsurf"),
        ("codeium", "Windsurf"),
        ("copilot", "Copilot"),
        ("goose", "Goose"),
        ("openhands", "OpenHands"),
        ("crush", "Crush"),
        ("grok", "Grok"),
        ("qwen", "Qwen Code"),
        ("augment", "Augment"),
        ("devin", "Devin"),
        ("trae", "Trae"),
        ("mcp", "MCP server"),
    ];
    let lower = name.trim_start_matches('.').to_ascii_lowercase();
    if lower.starts_with("pi-bash-") || lower.starts_with("pi-agent") {
        return Some("Pi");
    }
    for (prefix, tool) in TOOLS {
        if let Some(rest) = lower.strip_prefix(prefix) {
            let boundary = rest.is_empty() || rest.starts_with(['-', '_', '.']) || rest.as_bytes()[0].is_ascii_digit();
            if boundary {
                return Some(tool);
            }
        }
    }
    None
}

/// What a generic temp directory looks like from its top-level names.
#[derive(Debug, PartialEq, Eq)]
pub enum Signature {
    BrowserProfile,
    Venv,
    ScratchProject,
    GitRepo,
    Unknown,
}

pub fn signature<'a>(names: impl IntoIterator<Item = &'a str>) -> Signature {
    let (mut browser, mut venv, mut node, mut git) = (false, false, false, false);
    for n in names {
        match n {
            // Chromium
            "Local State" | "component_crx_cache" | "ShaderCache" | "first_party_sets.db"
            | "Crashpad"
            // Firefox
            | "prefs.js" | "times.json" | "compatibility.ini" | "addonStartup.json.lz4"
            | "cookies.sqlite" => browser = true,
            "pyvenv.cfg" => venv = true,
            "node_modules" | ".venv" | "venv" => node = true,
            ".git" => git = true,
            _ => {}
        }
    }
    // A git checkout may contain uncommitted work, so it wins over "scratch".
    if git {
        Signature::GitRepo
    } else if browser {
        Signature::BrowserProfile
    } else if venv {
        Signature::Venv
    } else if node {
        Signature::ScratchProject
    } else {
        Signature::Unknown
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::path::Path;

    fn ft_of(path: &Path) -> FileType {
        fs::symlink_metadata(path).unwrap().file_type()
    }

    #[test]
    fn classifies_temp_entries() {
        let dir = std::env::temp_dir().join(format!("rc-rules-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let d = ft_of(&dir);
        let f_path = dir.join("f");
        fs::write(&f_path, b"x").unwrap();
        let f = ft_of(&f_path);

        assert!(matches!(classify_tmp("claude-1000", &d), TmpClass::ClaudeRoot));
        assert!(matches!(classify_tmp("systemd-private-abc", &d), TmpClass::Protected(_)));
        assert!(matches!(classify_tmp("uv-3ea2.lock", &f), TmpClass::Protected(_)));
        assert!(matches!(classify_tmp(".X11-unix", &d), TmpClass::Protected(_)));
        match classify_tmp(".9adb5bfde3f7edc7-00000000.so", &f) {
            TmpClass::Match(m) => assert_eq!(m.rule.id, "NATIVE_LIBS"),
            other => panic!("{other:?}"),
        }
        match classify_tmp("org.chromium.Chromium.Ab12Cd", &d) {
            TmpClass::Match(m) => assert_eq!(m.rule.id, "BROWSER_PROFILE"),
            other => panic!("{other:?}"),
        }
        match classify_tmp("pytest-of-me", &d) {
            TmpClass::Match(m) => assert_eq!(m.rule.id, "DEV_TMP"),
            other => panic!("{other:?}"),
        }
        match classify_tmp(".everysphere_sbx_bh_121750", &d) {
            TmpClass::Match(m) => assert_eq!(m.label, "Cursor temp files"),
            other => panic!("{other:?}"),
        }
        assert!(matches!(classify_tmp("notes.patch", &f), TmpClass::Generic));
        assert!(matches!(classify_tmp("pip-build-tracker-x", &d), TmpClass::Match(_)));
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn ai_tool_needs_a_word_boundary() {
        assert_eq!(ai_tool("codex-daemon-1000"), Some("Codex"));
        assert_eq!(ai_tool("zcode-bash-0VtiLS"), Some("ZCode"));
        assert_eq!(ai_tool("pi-bash-1a2b.log"), Some("Pi"));
        assert_eq!(ai_tool("cursor-distro-env.0m7K"), Some("Cursor"));
        assert_eq!(ai_tool("claudette.txt"), None);
        assert_eq!(ai_tool("mcpherson"), None);
        assert_eq!(ai_tool("pip-build"), None);
        assert_eq!(ai_tool("spi-flash-lab"), None);
    }

    #[test]
    fn signatures() {
        assert_eq!(signature(["Local State", "Default"]), Signature::BrowserProfile);
        assert_eq!(signature(["prefs.js", "times.json"]), Signature::BrowserProfile);
        assert_eq!(signature(["pyvenv.cfg", "bin"]), Signature::Venv);
        assert_eq!(signature(["package.json", "node_modules"]), Signature::ScratchProject);
        assert_eq!(signature([".git", "node_modules"]), Signature::GitRepo);
        assert_eq!(signature(["a.txt"]), Signature::Unknown);
    }

    #[test]
    fn claude_slugs() {
        assert_eq!(claude_slug_to_path("-home-u-app").as_deref(), Some("/home/u/app"));
        assert_eq!(claude_slug_to_path("s"), None);
        assert_eq!(claude_special("s"), Some("session scratchpads"));
    }

    #[test]
    fn temp_stems() {
        assert_eq!(temp_stem("acme-test-fixtures-5dnYoK").as_deref(), Some("acme-test-fixtures-*"));
        assert_eq!(temp_stem("acme-fake-media-r5i31B").as_deref(), Some("acme-fake-media-*"));
        assert_eq!(temp_stem("fw-dump-reverse.ukDLn3").as_deref(), Some("fw-dump-reverse.*"));
        assert_eq!(temp_stem("tmp5egxblwu").as_deref(), Some("tmp*"));
        assert_eq!(temp_stem("test-fixtures"), None, "a word is not random");
        assert_eq!(temp_stem("notes.md"), None);
        assert_eq!(temp_stem("x-AbC12"), None, "prefix too short");
    }
}
