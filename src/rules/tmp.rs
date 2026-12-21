//! Classifying the top-level entries of temp directories (`/tmp`, `/var/tmp`,
//! `%TEMP%`).

use super::catalog::*;
use crate::fmtx::{DAY, HOUR};
use crate::model::Rule;

/// What a temp entry is on disk.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TmpKind {
    File,
    Dir,
    /// Socket, pipe or device.
    Special,
}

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
    /// `/tmp/claude-<uid>` or `%TEMP%\claude`: list each child separately.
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
pub fn classify_tmp(name: &str, kind: TmpKind) -> TmpClass {
    let is_dir = kind == TmpKind::Dir;
    if kind == TmpKind::Special {
        return TmpClass::Protected("socket or pipe of a running program");
    }
    if PROTECTED_EXACT.contains(&name) {
        return TmpClass::Protected("session socket directory");
    }
    for (p, why) in PROTECTED_PREFIX {
        // Those are Unix session files; on Windows "screenshots" is just a folder.
        if !cfg!(windows) && name.starts_with(p) {
            return TmpClass::Protected(why);
        }
    }
    if name.ends_with(".lock") || name.ends_with(".pid") || name.ends_with(".sock") {
        return TmpClass::Protected("lock / pid / socket file of a program");
    }
    if name.starts_with(".X") && name.ends_with("-lock") {
        return TmpClass::Protected("X server lock");
    }

    if is_dir && (is_claude_root(name) || cfg!(windows) && name == "claude") {
        return TmpClass::ClaudeRoot;
    }
    // Bun-compiled CLIs unpack embedded native modules as hidden .so / .node files.
    if name.starts_with('.') && (name.ends_with(".so") || name.ends_with(".node")) && !is_dir {
        return m(&NATIVE_LIBS, "Extracted native libraries", true, HOUR);
    }
    #[cfg(windows)]
    if let Some(found) = windows_tmp(name, is_dir) {
        return found;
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

/// `-home-me-projects-app` (Claude Code's project slug) back to `/home/me/projects/app`,
/// and `C--Users-me-app` to `C:\Users\me\app`.
pub fn claude_slug_to_path(slug: &str) -> Option<String> {
    if let Some((drive, rest)) = slug.split_once("--")
        && drive.len() == 1
        && drive.as_bytes()[0].is_ascii_alphabetic()
    {
        return Some(format!("{}:\\{}", drive.to_ascii_uppercase(), rest.replace('-', "\\")));
    }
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
    #[cfg(windows)]
    if let Some(stem) = windows_stem(name) {
        return Some(stem);
    }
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

/// Installers and updaters that leave things in `%TEMP%`, by name prefix.
#[cfg(any(windows, test))]
const WINDOWS_SETUP: &[(&str, &str)] = &[
    ("dd_", "Visual Studio / VC++ setup logs"),
    ("_MEI", "PyInstaller unpacked programs"),
    ("chrome_BITS_", "Browser update leftovers"),
    ("chrome_chrome_BITS_", "Browser update leftovers"),
    ("msedge_", "Browser update leftovers"),
    ("msedgeedge_BITS_", "Browser update leftovers"),
    ("edge_BITS_", "Browser update leftovers"),
    ("7zS", "7-Zip self-extracting installers"),
    ("WinGet", "winget downloads"),
    ("chocolatey", "Chocolatey downloads"),
    ("vcredist", "Visual Studio / VC++ setup logs"),
];

/// Developer tools that only leave temp files under these names on Windows.
#[cfg(any(windows, test))]
const WINDOWS_DEV: &[(&str, &str)] = &[
    ("NuGetScratch", "NuGet scratch"),
    ("VBCSCompiler", "C# compiler server temp"),
    ("MSBuildTemp", "MSBuild temp"),
    ("Roslyn", "Roslyn temp"),
    ("dotnet-", ".NET CLI temp"),
];

/// Names that only turn up in a Windows temp directory.
#[cfg(any(windows, test))]
fn windows_tmp(name: &str, is_dir: bool) -> Option<TmpClass> {
    let lower = name.to_ascii_lowercase();
    if name == "Low" && is_dir {
        return Some(TmpClass::Protected("temp folder of sandboxed programs"));
    }
    // napi-rs and Bun: `a1b2c3d4.node`, `.789127d3a1b2c3d4-00000000.node`.
    if !is_dir && (lower.ends_with(".node") || name.starts_with('.') && lower.ends_with(".dll")) {
        return Some(m(&NATIVE_LIBS, "Extracted native libraries", true, HOUR));
    }
    if name.starts_with("wvm-") && is_dir {
        return Some(m(&AI_TMP, "Claude Cowork VM leftovers", true, DAY));
    }
    if name.starts_with("tmpclaude-") {
        return Some(m(&AI_TMP, "Claude Code temp files", true, DAY));
    }
    let known = |table: &[(&str, &'static str)]| table.iter().find(|(p, _)| name.starts_with(p)).map(|(_, l)| *l);
    if let Some(label) = known(WINDOWS_SETUP) {
        return Some(m(&INSTALLER_TEMP, label, true, DAY));
    }
    if let Some(label) = known(WINDOWS_DEV) {
        return Some(m(&DEV_TMP, label, true, HOUR));
    }
    // `MSI1a2b3.LOG`; Inno Setup `is-AB12C.tmp`; NSIS `nsu4F3A.tmp`.
    let label = if lower.starts_with("msi") && lower.ends_with(".log") {
        "Windows Installer logs"
    } else if lower.starts_with("is-") && lower.ends_with(".tmp") {
        "Inno Setup leftovers"
    } else if lower.starts_with("ns") && lower.ends_with(".tmp") && (7..=12).contains(&lower.len()) {
        "NSIS installer leftovers"
    } else {
        return None;
    };
    Some(m(&INSTALLER_TEMP, label, true, DAY))
}

/// Windows' own patterns for generated temp names: a GUID, with or without an
/// extension (`{…}.tmp`), and `GetTempFileName` (`tmpA1B2.tmp`).
#[cfg(any(windows, test))]
fn windows_stem(name: &str) -> Option<String> {
    let bare = name.trim_start_matches('{');
    let (id, rest) = bare.split_at_checked(36)?;
    let guid = id.bytes().enumerate().all(|(i, b)| match i {
        8 | 13 | 18 | 23 => b == b'-',
        _ => b.is_ascii_hexdigit(),
    });
    let rest = rest.trim_start_matches('}');
    if guid && (rest.is_empty() || rest.starts_with(['.', '-', '_'])) {
        return Some(if rest.is_empty() {
            "GUID-named temp files".into()
        } else {
            format!("GUID-named *{rest} files")
        });
    }
    None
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

    #[test]
    fn classifies_temp_entries() {
        use TmpKind::{Dir, File, Special};
        let rule = |name: &str, kind| match classify_tmp(name, kind) {
            TmpClass::Match(m) => m.rule.id,
            other => panic!("{name}: {other:?}"),
        };
        assert!(matches!(classify_tmp("claude-1000", Dir), TmpClass::ClaudeRoot));
        assert!(matches!(classify_tmp("anything", Special), TmpClass::Protected(_)));
        assert!(matches!(classify_tmp("uv-3ea2.lock", File), TmpClass::Protected(_)));
        assert!(matches!(classify_tmp(".X11-unix", Dir), TmpClass::Protected(_)));
        assert_eq!(rule(".9adb5bfde3f7edc7-00000000.so", File), "NATIVE_LIBS");
        assert_eq!(rule("org.chromium.Chromium.Ab12Cd", Dir), "BROWSER_PROFILE");
        assert_eq!(rule("pytest-of-me", Dir), "DEV_TMP");
        match classify_tmp(".everysphere_sbx_bh_121750", Dir) {
            TmpClass::Match(m) => assert_eq!(m.label, "Cursor temp files"),
            other => panic!("{other:?}"),
        }
        assert!(matches!(classify_tmp("notes.patch", File), TmpClass::Generic));
        assert!(matches!(classify_tmp("pip-build-tracker-x", Dir), TmpClass::Match(_)));
        #[cfg(unix)]
        assert!(matches!(classify_tmp("systemd-private-abc", Dir), TmpClass::Protected(_)));
        #[cfg(windows)]
        {
            assert!(matches!(classify_tmp("claude", Dir), TmpClass::ClaudeRoot));
            assert!(matches!(classify_tmp("screenshots", Dir), TmpClass::Generic));
        }
    }

    #[test]
    fn windows_temp_names() {
        let label = |name: &str, dir| match windows_tmp(name, dir) {
            Some(TmpClass::Match(m)) => Some(m.label),
            _ => None,
        };
        // The names Claude Code issues #23095 and #24274 report.
        assert_eq!(label(".789127d3a1b2c3d4-00000000.node", false).as_deref(), Some("Extracted native libraries"));
        assert_eq!(label("a1b2c3d4.node", false).as_deref(), Some("Extracted native libraries"));
        assert_eq!(label("wvm-jtAa05", true).as_deref(), Some("Claude Cowork VM leftovers"));
        assert_eq!(label("MSI1a2b3.LOG", false).as_deref(), Some("Windows Installer logs"));
        assert_eq!(label("is-AB12C.tmp", true).as_deref(), Some("Inno Setup leftovers"));
        assert_eq!(label("nsu4F3A.tmp", true).as_deref(), Some("NSIS installer leftovers"));
        assert_eq!(label("_MEI123442", true).as_deref(), Some("PyInstaller unpacked programs"));
        assert!(matches!(windows_tmp("Low", true), Some(TmpClass::Protected(_))));
        for mine in ["report.docx", "node", "my.dll", "island.tmp.txt", "nsfw-long-folder-name.tmp"] {
            assert!(windows_tmp(mine, false).is_none(), "{mine}");
        }

        assert_eq!(windows_stem("0349a4e5-df38-49c6-834f-108940ec3630.tmp").as_deref(), Some("GUID-named *.tmp files"));
        assert_eq!(windows_stem("{E8466B01-7772-4F76-AF72-283D492E7BC7}").as_deref(), Some("GUID-named temp files"));
        assert!(windows_stem("0349a4e5-notes.txt").is_none());
        assert!(windows_stem("0349a4e5-df38-49c6-834f-108940ec3630x").is_none());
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
        assert_eq!(claude_slug_to_path("C--Users-me-app").as_deref(), Some(r"C:\Users\me\app"));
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
