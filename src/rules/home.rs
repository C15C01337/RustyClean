//! Fixed locations in the home directory: package caches, agent state,
//! `~/.cache` children, conda installs and editor server builds.

use super::catalog::*;
use crate::model::Rule;

pub struct Target {
    pub rel: &'static str,
    pub rule: &'static Rule,
    pub label: &'static str,
}

const fn t(rel: &'static str, rule: &'static Rule, label: &'static str) -> Target {
    Target { rel, rule, label }
}

pub static HOME_TARGETS: &[Target] = &[
    t(".npm/_cacache", &NPM_CACHE, "npm download cache"),
    t(".npm/_npx", &NPX_CACHE, "npx cache (MCP servers)"),
    t(".npm/_logs", &NPM_CACHE, "npm debug logs"),
    t(".yarn/berry/cache", &JS_PKG_CACHE, "Yarn Berry cache"),
    t(".local/share/pnpm/store", &PNPM_STORE, "pnpm store"),
    t(".pnpm-store", &PNPM_STORE, "pnpm store"),
    t(".bun/install/cache", &JS_PKG_CACHE, "Bun install cache"),
    t(".nvm/.cache", &JS_PKG_CACHE, "nvm download cache"),
    t(".cargo/registry/cache", &CARGO_CACHE, "Cargo crate archives"),
    t(".cargo/registry/src", &CARGO_CACHE, "Cargo extracted crate sources"),
    t(".cargo/git/checkouts", &CARGO_CACHE, "Cargo git checkouts"),
    t(".rustup/downloads", &TOOLCHAIN_DL, "rustup downloads"),
    t(".rustup/tmp", &TOOLCHAIN_DL, "rustup temp"),
    t("go/pkg/mod", &GO_MOD_CACHE, "Go module cache"),
    t(".gradle/caches", &JVM_CACHE, "Gradle caches"),
    t(".gradle/daemon", &JVM_CACHE, "Gradle daemon logs"),
    t(".gradle/wrapper/dists", &JVM_DISTS, "Gradle wrapper distributions"),
    t(".m2/repository", &JVM_DISTS, "Maven local repository"),
    t(".ccache", &COMPILER_CACHE, "ccache"),
    t(".gem/specs", &OTHER_PKG_CACHE, "RubyGems specs cache"),
    t(".nuget/packages", &NUGET_PACKAGES, "NuGet packages"),
    t(".local/share/NuGet/http-cache", &OTHER_PKG_CACHE, "NuGet HTTP cache"),
    // Claude Code
    t(".claude/debug", &AGENT_LOGS, "Claude Code debug logs"),
    t(".claude/shell-snapshots", &AGENT_LOGS, "Claude Code shell snapshots"),
    t(".claude/statsig", &AGENT_LOGS, "Claude Code telemetry cache"),
    t(".claude/paste-cache", &AGENT_LOGS, "Claude Code paste cache"),
    t(".claude/image-cache", &AGENT_LOGS, "Claude Code image cache"),
    t(".claude/todos", &AGENT_STATE, "Claude Code todo lists"),
    t(".claude/file-history", &AGENT_STATE, "Claude Code file checkpoints"),
    t(".claude/projects", &AGENT_HISTORY, "Claude Code transcripts & memory"),
    // Codex
    t(".codex/log", &AGENT_LOGS, "Codex logs"),
    t(".codex/cache", &AGENT_LOGS, "Codex cache"),
    t(".codex/sessions", &AGENT_HISTORY, "Codex session history"),
    // Cursor / VS Code servers
    t(".cursor-server/data/CachedExtensionVSIXs", &EDITOR_SERVER_CACHE, "Cursor server: cached extension packages"),
    t(".cursor-server/data/logs", &EDITOR_SERVER_CACHE, "Cursor server logs"),
    t(".cursor-server/data/CachedProfilesData", &EDITOR_SERVER_CACHE, "Cursor server profile cache"),
    t(".cursor-server/data/snapshots", &AGENT_STATE, "Cursor agent snapshots"),
    t(".vscode-server/data/CachedExtensionVSIXs", &EDITOR_SERVER_CACHE, "VS Code server: cached extension packages"),
    t(".vscode-server/data/logs", &EDITOR_SERVER_CACHE, "VS Code server logs"),
    t(".vscode-server/data/CachedProfilesData", &EDITOR_SERVER_CACHE, "VS Code server profile cache"),
    t(".windsurf-server/data/logs", &EDITOR_SERVER_CACHE, "Windsurf server logs"),
    // Other agents
    t(".gemini/tmp", &AGENT_STATE, "Gemini CLI temp & checkpoints"),
    t(".local/share/opencode/log", &AGENT_LOGS, "OpenCode logs"),
    t(".local/share/opencode/snapshot", &AGENT_STATE, "OpenCode snapshots"),
    t(".pi/agent/sessions", &AGENT_HISTORY, "Pi agent sessions"),
    t(".aider/caches", &AGENT_LOGS, "Aider caches"),
    // Models & trash
    t(".ollama/models", &ML_MODELS, "Ollama models"),
    t(".lmstudio/models", &ML_MODELS, "LM Studio models"),
    t(".local/share/Trash", &TRASH, "Trash"),
];

/// Rules for direct children of ~/.cache. A trailing `*` means prefix match.
pub static CACHE_CHILDREN: &[(&str, &Rule, &str)] = &[
    ("pip", &PIP_CACHE, "pip cache"),
    ("uv", &UV_CACHE, "uv cache"),
    ("pypoetry", &PY_PKG_CACHE, "Poetry cache"),
    ("pdm", &PY_PKG_CACHE, "PDM cache"),
    ("pipenv", &PY_PKG_CACHE, "pipenv cache"),
    ("pre-commit", &PY_PKG_CACHE, "pre-commit environments"),
    ("vpython-root*", &PY_PKG_CACHE, "depot_tools vpython envs"),
    ("yarn", &JS_PKG_CACHE, "Yarn cache"),
    ("node-gyp", &JS_PKG_CACHE, "node-gyp headers"),
    ("typescript", &JS_PKG_CACHE, "TypeScript typings cache"),
    ("node", &JS_PKG_CACHE, "Node / corepack cache"),
    ("deno", &OTHER_PKG_CACHE, "Deno cache"),
    ("bun", &JS_PKG_CACHE, "Bun cache"),
    ("composer", &OTHER_PKG_CACHE, "Composer cache"),
    ("gem", &OTHER_PKG_CACHE, "RubyGems cache"),
    ("go-build", &GO_BUILD_CACHE, "Go build cache"),
    ("sccache", &COMPILER_CACHE, "sccache"),
    ("ccache", &COMPILER_CACHE, "ccache"),
    ("huggingface", &ML_MODELS, "Hugging Face models & datasets"),
    ("torch", &ML_MODELS, "PyTorch hub cache"),
    ("whisper", &ML_MODELS, "Whisper models"),
    ("lm-studio", &ML_MODELS, "LM Studio cache"),
    ("ollama", &ML_MODELS, "Ollama cache"),
    ("clip", &ML_MODELS, "CLIP models"),
    ("ms-playwright-mcp", &BROWSER_MCP, "Playwright MCP browsers"),
    ("chrome-devtools-mcp", &BROWSER_MCP, "chrome-devtools-mcp browser"),
    ("ms-playwright-go", &BROWSER_BINARIES, "playwright-go browsers"),
    ("ms-playwright", &BROWSER_BINARIES, "Playwright browsers"),
    ("puppeteer", &BROWSER_BINARIES, "Puppeteer browsers"),
    ("rod", &BROWSER_BINARIES, "go-rod browser"),
    ("google-chrome-for-testing*", &BROWSER_BINARIES, "Chrome for Testing"),
    ("selenium", &BROWSER_BINARIES, "Selenium drivers"),
    ("google-chrome", &BROWSER_CACHE, "Chrome HTTP cache"),
    ("chromium", &BROWSER_CACHE, "Chromium HTTP cache"),
    ("mozilla", &BROWSER_CACHE, "Firefox HTTP cache"),
    ("BraveSoftware", &BROWSER_CACHE, "Brave HTTP cache"),
    ("microsoft-edge*", &BROWSER_CACHE, "Edge HTTP cache"),
    ("claude", &AGENT_LOGS, "Claude Code cache"),
    ("claude-cli-nodejs", &AGENT_LOGS, "Claude Code MCP & CLI logs"),
    ("opencode", &AGENT_LOGS, "OpenCode cache"),
    ("kimi-code", &AGENT_LOGS, "Kimi Code cache"),
    ("antigravity", &AGENT_LOGS, "Antigravity cache"),
    ("cursor-compile-cache", &AGENT_LOGS, "Cursor compile cache"),
    ("@zcodedesktop-updater", &AGENT_LOGS, "ZCode updater downloads"),
    ("codex*", &AGENT_LOGS, "Codex cache"),
    ("gemini*", &AGENT_LOGS, "Gemini cache"),
    ("aider*", &AGENT_LOGS, "Aider cache"),
    ("github-copilot*", &AGENT_LOGS, "Copilot cache"),
    ("mesa_shader_cache*", &GFX_CACHE, "Mesa shader cache"),
    ("radv_builtin_shaders*", &GFX_CACHE, "RADV shader cache"),
    ("nvidia", &GFX_CACHE, "NVIDIA shader cache"),
    ("fontconfig", &GFX_CACHE, "fontconfig cache"),
    ("thumbnails", &GFX_CACHE, "Thumbnail cache"),
    ("jedi", &TOOL_CACHE, "Jedi cache"),
    ("matplotlib", &TOOL_CACHE, "matplotlib font cache"),
    (".pwntools-cache*", &TOOL_CACHE, "pwntools cache"),
    ("tldr", &TOOL_CACHE, "tldr pages"),
    ("pocl", &TOOL_CACHE, "PoCL kernel cache"),
    ("JNA", &TOOL_CACHE, "JNA native cache"),
    ("jadx", &TOOL_CACHE, "jadx cache"),
    ("goimports", &TOOL_CACHE, "goimports cache"),
    ("gopls", &TOOL_CACHE, "gopls cache"),
    ("pylint", &TOOL_CACHE, "pylint cache"),
    ("black", &TOOL_CACHE, "black cache"),
    ("ruff", &TOOL_CACHE, "ruff cache"),
    ("mypy", &TOOL_CACHE, "mypy cache"),
];

pub fn cache_child(name: &str) -> Option<(&'static Rule, &'static str)> {
    CACHE_CHILDREN.iter().find_map(|(pat, rule, label)| {
        let hit = match pat.strip_suffix('*') {
            Some(prefix) => name.starts_with(prefix),
            None => name == *pat,
        };
        hit.then_some((*rule, *label))
    })
}

/// Conda / mamba installs whose `pkgs` cache can be cleaned.
pub static CONDA_BASES: &[&str] =
    &["miniconda3", "anaconda3", "miniforge3", "mambaforge", "miniforge", "micromamba", ".conda"];

/// The conda program inside such an install.
pub const CONDA_PROGRAM: &str = if cfg!(windows) { "Scripts/conda.exe" } else { "bin/conda" };

/// Editor remote-server install dirs: every build except the newest is stale.
pub static EDITOR_BINS: &[(&str, &str)] = &[
    (".cursor-server/bin", "Cursor"),
    (".vscode-server/bin", "VS Code"),
    (".vscode-server/cli/servers", "VS Code"),
    (".vscode-server-insiders/bin", "VS Code Insiders"),
    (".windsurf-server/bin", "Windsurf"),
];

/// Top-level home dirs the project walk never enters (tool installs, SDKs).
pub static HOME_SKIP_TOP: &[&str] = &[
    "snap",
    "miniconda3",
    "anaconda3",
    "miniforge3",
    "mambaforge",
    "miniforge",
    "micromamba",
    "Android",
    "AndroidStudioProjects-cache",
    #[cfg(windows)]
    "AppData",
    #[cfg(windows)]
    "scoop",
    #[cfg(windows)]
    "VirtualBox VMs",
];

/// Absolute dirs the project walk never enters (when a root like / is given).
#[cfg(unix)]
pub static SYSTEM_SKIP: &[&str] = &[
    "/proc",
    "/sys",
    "/dev",
    "/run",
    "/mnt",
    "/media",
    "/boot",
    "/usr",
    "/lib",
    "/lib32",
    "/lib64",
    "/bin",
    "/sbin",
    "/etc",
    "/var/lib",
    "/var/cache",
    "/var/log",
    "/snap",
    "/lost+found",
    "/srv",
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cache_children() {
        assert_eq!(cache_child("pip").unwrap().0.id, "PIP_CACHE");
        assert_eq!(cache_child("vpython-root.1000").unwrap().0.id, "PY_PKG_CACHE");
        assert_eq!(cache_child("ms-playwright-mcp").unwrap().0.id, "BROWSER_MCP");
        assert_eq!(cache_child("ms-playwright").unwrap().0.id, "BROWSER_BINARIES");
        assert!(cache_child("some-app").is_none());
    }

    #[test]
    fn home_targets_are_relative_and_unique() {
        let mut rels: Vec<_> = HOME_TARGETS.iter().map(|t| t.rel).collect();
        assert!(rels.iter().all(|r| !r.starts_with('/') && !r.contains("..")));
        let n = rels.len();
        rels.sort_unstable();
        rels.dedup();
        assert_eq!(rels.len(), n);
    }
}
