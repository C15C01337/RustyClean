//! Where Windows programs, and Windows itself, keep disposable data.
//!
//! * [`WINDOWS_TARGETS`] fixed locations in the user's profile
//! * [`CHROMIUM_SHARED`] / [`CHROMIUM_PROFILE`] caches inside the data folder of
//!   any Chromium-based program (browsers, Electron and WebView2 apps)
//! * [`system_places`] leftovers of Windows itself (administrator only)
//! * [`DRIVE_SKIP`] / [`installed_program`] what the project walk stays out of
//!
//! `docs/WINDOWS.md` has the research behind each of these, with sources.

use super::catalog::*;
use crate::fmtx::DAY;
use crate::model::Rule;
use crate::windirs::SystemDirs;
use std::path::{Path, PathBuf};

/// The folder a target is relative to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Base {
    /// `%LOCALAPPDATA%`
    Local,
    /// `AppData\LocalLow`
    LocalLow,
    /// `%APPDATA%`
    Roaming,
    /// `%USERPROFILE%`
    Home,
}

/// A known cache location. One path component may be a `*` pattern; the part it
/// matched replaces `{}` in the label.
pub struct WinTarget {
    pub base: Base,
    pub rel: &'static str,
    pub rule: &'static Rule,
    pub label: &'static str,
    /// Delete what is inside but keep the folder, because the system or a
    /// driver expects it to exist (with the permissions it has).
    pub contents: bool,
    /// Modified more recently than this: REVIEW, with `hint`.
    pub recent: i64,
    pub hint: &'static str,
}

const fn w(base: Base, rel: &'static str, rule: &'static Rule, label: &'static str) -> WinTarget {
    WinTarget { base, rel, rule, label, contents: false, recent: 0, hint: "" }
}

impl WinTarget {
    const fn contents(mut self) -> Self {
        self.contents = true;
        self
    }
    const fn recent(mut self, secs: i64, hint: &'static str) -> Self {
        self.recent = secs;
        self.hint = hint;
        self
    }
}

use Base::{Home, Local, LocalLow, Roaming};
const UPDATE_HINT: &str = "the app may be about to install it";

pub static WINDOWS_TARGETS: &[WinTarget] = &[
    // JavaScript
    w(Local, "npm-cache/_cacache", &NPM_CACHE, "npm download cache"),
    w(Local, "npm-cache/_npx", &NPX_CACHE, "npx cache (MCP servers)"),
    w(Local, "npm-cache/_logs", &NPM_CACHE, "npm debug logs"),
    w(Roaming, "npm-cache/_cacache", &NPM_CACHE, "npm download cache (old location)"),
    w(Local, "pnpm/store", &PNPM_STORE, "pnpm store"),
    w(Local, "pnpm-cache", &JS_PKG_CACHE, "pnpm metadata cache"),
    w(Local, "Yarn/Cache", &JS_PKG_CACHE, "Yarn cache"),
    w(Local, "Yarn/Berry/cache", &JS_PKG_CACHE, "Yarn Berry cache"),
    w(Local, "node-gyp/Cache", &JS_PKG_CACHE, "node-gyp headers"),
    w(Local, "node/corepack", &JS_PKG_CACHE, "corepack cache"),
    w(Local, "Microsoft/TypeScript", &JS_PKG_CACHE, "TypeScript typings cache"),
    w(Local, "electron/Cache", &JS_PKG_CACHE, "Electron downloads"),
    w(Local, "electron-builder/Cache", &JS_PKG_CACHE, "electron-builder downloads"),
    w(Local, "deno/npm", &OTHER_PKG_CACHE, "Deno npm packages"),
    w(Local, "deno/remote", &OTHER_PKG_CACHE, "Deno remote modules"),
    w(Local, "deno/gen", &OTHER_PKG_CACHE, "Deno compiled modules"),
    // Python
    w(Local, "pip/cache", &PIP_CACHE, "pip cache"),
    w(Local, "uv/cache", &UV_CACHE, "uv cache"),
    w(Local, "pypoetry/Cache/cache", &PY_PKG_CACHE, "Poetry download cache"),
    w(Local, "pypoetry/Cache/artifacts", &PY_PKG_CACHE, "Poetry artifacts"),
    w(Local, "pdm/pdm/Cache", &PY_PKG_CACHE, "PDM cache"),
    w(Local, "pipenv/pipenv/Cache", &PY_PKG_CACHE, "pipenv cache"),
    // .NET, Go, C++, PHP, Android, Arduino, Scoop
    w(Local, "NuGet/v3-cache", &OTHER_PKG_CACHE, "NuGet HTTP cache"),
    w(Local, "NuGet/plugins-cache", &OTHER_PKG_CACHE, "NuGet plugin cache"),
    w(Local, "go-build", &GO_BUILD_CACHE, "Go build cache"),
    w(Local, "gopls", &TOOL_CACHE, "gopls cache"),
    w(Local, "golangci-lint", &TOOL_CACHE, "golangci-lint cache"),
    w(Local, "Mozilla/sccache/cache", &COMPILER_CACHE, "sccache"),
    w(Local, "ccache", &COMPILER_CACHE, "ccache"),
    w(Local, "vcpkg/archives", &COMPILER_CACHE, "vcpkg binary cache"),
    w(Local, "Microsoft/vscode-cpptools/ipch", &TOOL_CACHE, "C/C++ IntelliSense cache"),
    w(Local, "Composer/files", &OTHER_PKG_CACHE, "Composer package cache"),
    w(Local, "Composer/repo", &OTHER_PKG_CACHE, "Composer metadata cache"),
    w(Local, "Composer/vcs", &OTHER_PKG_CACHE, "Composer git cache"),
    w(Local, "Arduino15/staging", &OTHER_PKG_CACHE, "Arduino package downloads"),
    w(Local, "arduino/sketches", &COMPILER_CACHE, "Arduino sketch builds"),
    w(Home, ".android/cache", &TOOL_CACHE, "Android SDK manager cache"),
    w(Home, "scoop/cache", &OTHER_PKG_CACHE, "Scoop downloads"),
    // AI agents and browser automation
    w(Local, "claude-cli-nodejs/Cache", &AGENT_LOGS, "Claude Code MCP & CLI logs"),
    w(Local, "ms-playwright-mcp", &BROWSER_MCP, "Playwright MCP browsers"),
    w(Local, "ms-playwright", &BROWSER_BINARIES, "Playwright browsers"),
    w(Local, "ms-playwright-go", &BROWSER_BINARIES, "playwright-go browsers"),
    w(Local, "Cypress/Cache", &BROWSER_BINARIES, "Cypress app binaries"),
    // Browsers that are not Chromium, or keep their cache apart from their data
    w(Local, "Mozilla/Firefox/Profiles/*/cache2", &BROWSER_CACHE, "Firefox HTTP cache"),
    w(Local, "Mozilla/Firefox/Profiles/*/startupCache", &BROWSER_CACHE, "Firefox startup cache"),
    w(Local, "Thunderbird/Profiles/*/cache2", &BROWSER_CACHE, "Thunderbird cache"),
    w(Local, "librewolf/Profiles/*/cache2", &BROWSER_CACHE, "LibreWolf HTTP cache"),
    w(Local, "zen/Profiles/*/cache2", &BROWSER_CACHE, "Zen HTTP cache"),
    w(Local, "Opera Software/*/Cache", &BROWSER_CACHE, "{} HTTP cache"),
    w(Local, "Opera Software/*/Default/Cache", &BROWSER_CACHE, "{} HTTP cache"),
    w(Local, "Microsoft/Windows/INetCache/IE", &BROWSER_CACHE, "Windows web cache").contents(),
    // IDEs
    w(Local, "JetBrains/*/caches", &IDE_CACHE, "{} caches"),
    w(Local, "JetBrains/*/index", &IDE_CACHE, "{} index"),
    w(Local, "JetBrains/*/log", &IDE_CACHE, "{} logs"),
    w(Local, "JetBrains/*/tmp", &IDE_CACHE, "{} temp"),
    w(Local, "Google/AndroidStudio*/caches", &IDE_CACHE, "{} caches"),
    w(Local, "Google/AndroidStudio*/index", &IDE_CACHE, "{} index"),
    w(Local, "Google/AndroidStudio*/log", &IDE_CACHE, "{} logs"),
    w(Local, "Google/AndroidStudio*/tmp", &IDE_CACHE, "{} temp"),
    // Graphics: DirectX, NVIDIA, AMD, Intel
    w(Local, "D3DSCache", &GFX_CACHE, "DirectX shader cache").contents(),
    w(Local, "NVIDIA/DXCache", &GFX_CACHE, "NVIDIA DirectX shader cache").contents(),
    w(Local, "NVIDIA/GLCache", &GFX_CACHE, "NVIDIA OpenGL shader cache").contents(),
    w(LocalLow, "NVIDIA/DXCache", &GFX_CACHE, "NVIDIA shader cache").contents(),
    w(LocalLow, "NVIDIA/PerDriverVersion/DXCache", &GFX_CACHE, "NVIDIA shader cache per driver").contents(),
    w(Local, "AMD/DxCache", &GFX_CACHE, "AMD DirectX shader cache").contents(),
    w(Local, "AMD/DxcCache", &GFX_CACHE, "AMD shader compiler cache").contents(),
    w(Local, "AMD/GLCache", &GFX_CACHE, "AMD OpenGL shader cache").contents(),
    w(Local, "AMD/OglpCache", &GFX_CACHE, "AMD OpenGL pipeline cache").contents(),
    w(Local, "AMD/VkCache", &GFX_CACHE, "AMD Vulkan shader cache").contents(),
    w(LocalLow, "AMD/DxCache", &GFX_CACHE, "AMD shader cache").contents(),
    w(LocalLow, "Intel/ShaderCache", &GFX_CACHE, "Intel shader cache").contents(),
    // Games and creative apps
    w(Local, "Steam/htmlcache", &LAUNCHER_CACHE, "Steam web cache"),
    w(Local, "EpicGamesLauncher/Saved/webcache*", &LAUNCHER_CACHE, "Epic Games launcher {}"),
    w(Local, "EpicGamesLauncher/Saved/Logs", &LAUNCHER_CACHE, "Epic Games launcher logs"),
    w(Local, "Battle.net/BrowserCaches", &LAUNCHER_CACHE, "Battle.net web cache"),
    w(Local, "Battle.net/Cache", &LAUNCHER_CACHE, "Battle.net cache"),
    w(Local, "UnrealEngine/Common/DerivedDataCache", &ENGINE_CACHE, "Unreal Engine derived data"),
    w(Local, "Unity/cache", &OTHER_PKG_CACHE, "Unity package cache"),
    w(Roaming, "Adobe/Common/Media Cache Files", &MEDIA_CACHE, "Adobe media cache files"),
    w(Roaming, "Adobe/Common/Media Cache", &MEDIA_CACHE, "Adobe media cache database"),
    w(Roaming, "Adobe/Common/Peak Files", &MEDIA_CACHE, "Adobe audio peak files"),
    w(Local, "Spotify/Data", &MEDIA_CACHE, "Spotify streaming cache"),
    // Updates that were downloaded and installed long ago
    w(Local, "*-updater", &APP_UPDATER, "{}").recent(14 * DAY, UPDATE_HINT),
    w(Local, "SquirrelTemp", &APP_UPDATER, "Squirrel installer temp").recent(14 * DAY, UPDATE_HINT),
    w(Local, "Ollama/updates", &APP_UPDATER, "Ollama updates").recent(14 * DAY, UPDATE_HINT),
    // Crashes
    w(Local, "CrashDumps", &CRASH_REPORTS, "Program crash dumps").contents(),
    w(Local, "Microsoft/Windows/WER/ReportArchive", &CRASH_REPORTS, "Windows error reports").contents(),
    w(Local, "Microsoft/Windows/WER/ReportQueue", &CRASH_REPORTS, "Queued Windows error reports").contents(),
    // Microsoft Store apps
    w(Local, "Packages/*/TempState", &STORE_APP_TEMP, "Store apps: temp files").contents(),
    w(Local, "Packages/*/AC/INetCache", &STORE_APP_TEMP, "Store apps: web cache").contents(),
    w(Local, "Packages/*/AC/Temp", &STORE_APP_TEMP, "Store apps: temp files").contents(),
];

/// Tools whose cache was moved with an environment variable, usually to
/// another disk: (variable, subfolder that proves it is that tool's, rule, label).
pub static ENV_TARGETS: &[(&str, &str, &Rule, &str)] = &[
    ("npm_config_cache", "_cacache", &NPM_CACHE, "npm download cache"),
    ("npm_config_cache", "_npx", &NPX_CACHE, "npx cache (MCP servers)"),
    ("PIP_CACHE_DIR", "http-v2", &PIP_CACHE, "pip download cache"),
    ("PIP_CACHE_DIR", "http", &PIP_CACHE, "pip download cache"),
    ("PIP_CACHE_DIR", "wheels", &PIP_CACHE, "pip wheel cache"),
    ("UV_CACHE_DIR", "archive-v0", &UV_CACHE, "uv archives"),
    ("UV_CACHE_DIR", "wheels-v5", &UV_CACHE, "uv wheels"),
    ("CARGO_HOME", "registry/cache", &CARGO_CACHE, "Cargo crate archives"),
    ("CARGO_HOME", "registry/src", &CARGO_CACHE, "Cargo extracted crate sources"),
    ("CARGO_HOME", "git/checkouts", &CARGO_CACHE, "Cargo git checkouts"),
    ("RUSTUP_HOME", "downloads", &TOOLCHAIN_DL, "rustup downloads"),
    ("GRADLE_USER_HOME", "caches", &JVM_CACHE, "Gradle caches"),
    ("GOPATH", "pkg/mod", &GO_MOD_CACHE, "Go module cache"),
    ("HF_HOME", "hub", &ML_MODELS, "Hugging Face models"),
    ("OLLAMA_MODELS", "blobs", &ML_MODELS, "Ollama models"),
];

/// Caches directly in a Chromium data folder (`User Data`, or `%APPDATA%\app`).
pub static CHROMIUM_SHARED: &[&str] = &[
    "ShaderCache",
    "GrShaderCache",
    "GraphiteDawnCache",
    "DawnCache",
    "component_crx_cache",
    "extensions_crx_cache",
    "CachedData",
    "CachedExtensionVSIXs",
    "CachedProfilesData",
];

/// Caches in each profile of a Chromium data folder. Electron apps have one
/// profile that *is* the data folder. Everything else in there (logins,
/// messages, `Local Storage`, `IndexedDB`) is data, never listed here.
pub static CHROMIUM_PROFILE: &[&str] = &[
    "Cache",
    "Code Cache",
    "GPUCache",
    "DawnCache",
    "DawnGraphiteCache",
    "DawnWebGPUCache",
    "Service Worker/ScriptCache",
];

/// In a profile: files web apps saved for offline use.
pub const CHROMIUM_OFFLINE: &str = "Service Worker/CacheStorage";
/// In Chrome's data folder: the on-device AI model (about 4 GB).
pub const CHROMIUM_MODEL: &str = "OptGuideOnDeviceModel";

/// Is a Chromium data folder a browser's? Then its name (`Google\Chrome`).
pub fn browser_name(data_dir: &Path) -> Option<&'static str> {
    const BROWSERS: &[(&str, &str)] = &[
        (r"\google\chrome\", "Chrome"),
        (r"\google\chrome beta\", "Chrome Beta"),
        (r"\google\chrome dev\", "Chrome Dev"),
        (r"\google\chrome sxs\", "Chrome Canary"),
        (r"\microsoft\edge\", "Edge"),
        (r"\microsoft\edge beta\", "Edge Beta"),
        (r"\microsoft\edge dev\", "Edge Dev"),
        (r"\bravesoftware\", "Brave"),
        (r"\opera software\", "Opera"),
        (r"\vivaldi\", "Vivaldi"),
        (r"\chromium\", "Chromium"),
        (r"\perplexity\comet\", "Comet"),
        (r"\thorium\", "Thorium"),
    ];
    let p = crate::os::fold(data_dir) + "\\";
    BROWSERS.iter().find(|(part, _)| p.contains(part)).map(|(_, name)| *name)
}

/// Folders under `AppData` with many entries and no Chromium data in them.
pub fn app_data_skip(name: &str) -> bool {
    const SKIP: &[&str] = &[
        "temp",
        "npm-cache",
        "npm",
        "pip",
        "uv",
        "pnpm",
        "pnpm-cache",
        "yarn",
        "go-build",
        "nuget",
        "programs",
        "docker",
        "wsl",
        "android",
        "ms-playwright",
        "ms-playwright-go",
        "ms-playwright-mcp",
        "crashdumps",
        "d3dscache",
        "jetbrains",
        "unrealengine",
        "node_modules",
        "cache",
        "code cache",
        "gpucache",
        "windowsapps",
        "winget",
        "extensions",
        "indexeddb",
        "local storage",
        "logs",
    ];
    let name = name.to_lowercase();
    SKIP.contains(&name.as_str())
}

// ── Windows itself ─────────────────────────────────────────────────────────

/// Something of Windows' own that an administrator may clean.
#[derive(Clone, Debug)]
pub struct Place {
    pub rule: &'static Rule,
    pub label: &'static str,
    pub path: PathBuf,
    /// Delete what is inside `path`, never `path` itself. Otherwise `path` is
    /// one file to delete.
    pub contents: bool,
    /// With `contents`: only names that start with this.
    pub prefix: &'static str,
    pub recent: i64,
    pub hint: &'static str,
}

pub fn system_places(sys: &SystemDirs) -> Vec<Place> {
    let place = |rule, label, base: &Path, rel: &str| Place {
        rule,
        label,
        path: super::under(base, rel),
        contents: true,
        prefix: "",
        recent: 0,
        hint: "",
    };
    let (win, data) = (&sys.windows, &sys.program_data);
    vec![
        Place {
            recent: 7 * DAY,
            hint: "an update may be waiting to be installed",
            ..place(&WIN_UPDATE, "Windows Update downloads", win, "SoftwareDistribution/Download")
        },
        place(&WIN_DUMPS, "Blue-screen minidumps", win, "Minidump"),
        place(&WIN_DUMPS, "Live kernel reports", win, "LiveKernelReports"),
        Place { contents: false, ..place(&WIN_DUMPS, "Full memory dump", win, "MEMORY.DMP") },
        Place { prefix: "CbsPersist_", ..place(&WIN_LOGS, "Archived servicing logs", win, "Logs/CBS") },
        place(&CRASH_REPORTS, "System error reports", data, "Microsoft/Windows/WER/ReportArchive"),
        place(&CRASH_REPORTS, "Queued system error reports", data, "Microsoft/Windows/WER/ReportQueue"),
        place(&CRASH_REPORTS, "Error report temp files", data, "Microsoft/Windows/WER/Temp"),
    ]
}

/// Folders at the top of the system disk that graphics driver installers leave.
pub static DRIVER_SETUP_DIRS: &[(&str, &str)] =
    &[("NVIDIA/DisplayDriver", "NVIDIA driver installers"), ("AMD", "AMD driver installers")];

/// Things only Windows' own tools may remove: shown, LOCKED, with the way to do it.
pub static ADVICE: &[(&str, &Rule, &str, &str)] = &[
    (
        "hiberfil.sys",
        &HIBERNATION,
        "Hibernation file",
        "to remove it, run `powercfg /hibernate off` as administrator (turns off hibernation and Fast Startup)",
    ),
    (
        "Windows.old",
        &OLD_WINDOWS,
        "Previous Windows installation",
        "remove it in Settings > System > Storage > Temporary files",
    ),
    (
        "$Windows.~BT",
        &OLD_WINDOWS,
        "Windows upgrade files",
        "remove them in Settings > System > Storage > Temporary files",
    ),
];

/// Virtual disks of WSL distributions and Docker Desktop, under `%LOCALAPPDATA%`.
pub static VIRTUAL_DISKS: &[(&str, &str)] = &[
    ("wsl/*/ext4.vhdx", "WSL virtual disk"),
    ("Packages/*/LocalState/ext4.vhdx", "WSL virtual disk · {}"),
    ("Docker/wsl/*/docker_data.vhdx", "Docker Desktop virtual disk"),
    ("Docker/wsl/*/ext4.vhdx", "Docker Desktop virtual disk ({})"),
];
pub const VIRTUAL_DISK_HINT: &str = "never delete it; free space inside it, run `wsl --shutdown`, then compact it with diskpart (steps: docs/WINDOWS.md on GitHub)";

// ── walking a whole disk ───────────────────────────────────────────────────

/// Folders at the top of a disk that hold Windows, programs or games.
pub fn drive_skip(name: &str) -> bool {
    const SKIP: &[&str] = &[
        "windows",
        "windows.old",
        "$windows.~bt",
        "$windows.~ws",
        "$winreagent",
        "$sysreset",
        "$getcurrent",
        "$recycle.bin",
        "system volume information",
        "recovery",
        "boot",
        "efi",
        "perflogs",
        "config.msi",
        "msocache",
        "documents and settings",
        "programdata",
        "program files",
        "program files (x86)",
        "windowsapps",
        "wpsystem",
        "wudownloadcache",
        "deliveryoptimization",
        "steamlibrary",
        "xboxgames",
        "epic games",
        "riot games",
        "gog games",
        "games",
        "nvidia",
        "amd",
        "intel",
        "drivers",
        "msys64",
        "msys32",
        "cygwin64",
        "cygwin",
        "mingw64",
        "xampp",
        "wamp64",
        "laragon",
        "tools",
    ];
    let name = name.to_lowercase();
    SKIP.contains(&name.as_str()) || name.starts_with("found.")
}

/// Does this file name mark the folder it is in as an installed program? Such
/// a folder may contain `node_modules` or a Python environment that the program
/// needs to run, so the project walk does not enter it.
pub fn installed_program(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    // The last one: a Python installation (a venv or conda env is caught before).
    matches!(n.as_str(), "resources.pak" | "chrome_100_percent.pak" | "uninstall.exe" | "app.asar" | "python3.dll")
        || n.starts_with("unins") && (n.ends_with(".exe") || n.ends_with(".dat"))
}

/// Folders that sync to the cloud: deleting there deletes everywhere.
pub fn cloud_folder(name: &str) -> bool {
    ["OneDrive", "Dropbox", "iCloudDrive", "Google Drive", "My Drive"].iter().any(|p| name.starts_with(p))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn targets_are_relative_unique_and_never_data() {
        let mut seen = std::collections::HashSet::new();
        for t in WINDOWS_TARGETS {
            assert!(!t.rel.contains('\\') && !t.rel.starts_with('/') && !t.rel.contains(".."), "{}", t.rel);
            assert!(seen.insert((t.base as u8, t.rel)), "{} is listed twice", t.rel);
            assert!(t.rel.matches('*').count() <= 1, "{}", t.rel);
            assert!(t.label.contains("{}") || !t.rel.starts_with('*'), "{} needs {{}} in its label", t.rel);
        }
        // Research says these must never be offered.
        let all: Vec<&str> = WINDOWS_TARGETS.iter().map(|t| t.rel).chain(CHROMIUM_PROFILE.iter().copied()).collect();
        for never in ["OfficeFileCache", "Installer2", "LocalHistory", "Local Storage", "IndexedDB", "Content.Outlook"]
        {
            assert!(all.iter().all(|r| !r.contains(never)), "{never}");
        }
    }

    #[test]
    fn recognises_browsers_programs_and_system_folders() {
        assert_eq!(browser_name(Path::new(r"C:\x\Local\Google\Chrome\User Data")), Some("Chrome"));
        assert_eq!(browser_name(Path::new(r"C:\x\Local\Microsoft\Edge\User Data")), Some("Edge"));
        assert_eq!(browser_name(Path::new(r"C:\x\Roaming\discord")), None);
        assert!(installed_program("unins000.exe") && installed_program("Uninstall.exe"));
        assert!(!installed_program("package.json") && !installed_program("uninstall.md"));
        assert!(drive_skip("Program Files") && drive_skip("FOUND.000") && !drive_skip("projects"));
        assert!(cloud_folder("OneDrive - Work") && !cloud_folder("code"));
    }
}
