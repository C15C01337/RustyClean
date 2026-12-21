//! The project walk: marker files that identify a project, and the build
//! output / dependency folders that sit next to them.

use super::catalog::*;
use crate::fmtx::DAY;
use crate::model::Rule;

/// Bit flags for files that tell us what kind of project a directory is.
pub mod mk {
    pub const PACKAGE_JSON: u32 = 1 << 0;
    pub const CARGO_TOML: u32 = 1 << 1;
    pub const PYPROJECT: u32 = 1 << 2;
    pub const SETUP_PY: u32 = 1 << 3;
    pub const REQUIREMENTS: u32 = 1 << 4;
    pub const PIPFILE: u32 = 1 << 5;
    pub const GIT: u32 = 1 << 6;
    pub const GO_MOD: u32 = 1 << 7;
    pub const GRADLE: u32 = 1 << 8;
    pub const POM: u32 = 1 << 9;
    pub const MIX: u32 = 1 << 10;
    pub const PUBSPEC: u32 = 1 << 11;
    pub const STACK: u32 = 1 << 12;
    pub const CABAL: u32 = 1 << 13;
    pub const ZIG: u32 = 1 << 14;
    pub const TERRAFORM: u32 = 1 << 15;
    pub const PODFILE: u32 = 1 << 16;
    pub const PYVENV: u32 = 1 << 17;
    pub const CMAKE_CACHE: u32 = 1 << 18;
    pub const ARGS_GN: u32 = 1 << 19;
    pub const BUILD_NINJA: u32 = 1 << 20;
    pub const CONDA_META: u32 = 1 << 21;
    pub const PY_LOCK: u32 = 1 << 22;
    pub const ENV_YML: u32 = 1 << 23;
    pub const CONDA_BASE: u32 = 1 << 24;
    pub const DOTNET: u32 = 1 << 25;
    pub const VISUAL_STUDIO: u32 = 1 << 26;
    pub const UNITY: u32 = 1 << 27;
    pub const UNREAL: u32 = 1 << 28;

    pub const PROJECT: u32 = PACKAGE_JSON
        | CARGO_TOML
        | PYPROJECT
        | SETUP_PY
        | GIT
        | GO_MOD
        | GRADLE
        | POM
        | MIX
        | PUBSPEC
        | STACK
        | CABAL
        | ZIG
        | REQUIREMENTS
        | PIPFILE
        | PY_LOCK
        | DOTNET
        | VISUAL_STUDIO
        | UNITY
        | UNREAL;
    pub const PY_REPRO: u32 = REQUIREMENTS | PYPROJECT | SETUP_PY | PIPFILE | PY_LOCK;
    pub const PY_PROJECT: u32 = PYPROJECT | SETUP_PY;
}

pub fn marker_of(name: &str) -> u32 {
    match name {
        "package.json" => mk::PACKAGE_JSON,
        "Cargo.toml" => mk::CARGO_TOML,
        "pyproject.toml" => mk::PYPROJECT,
        "setup.py" | "setup.cfg" => mk::SETUP_PY,
        "Pipfile" => mk::PIPFILE,
        ".git" => mk::GIT,
        "go.mod" => mk::GO_MOD,
        "build.gradle" | "build.gradle.kts" | "settings.gradle" | "settings.gradle.kts" => mk::GRADLE,
        "pom.xml" => mk::POM,
        "mix.exs" => mk::MIX,
        "pubspec.yaml" => mk::PUBSPEC,
        "stack.yaml" => mk::STACK,
        "build.zig" => mk::ZIG,
        "Podfile" => mk::PODFILE,
        "pyvenv.cfg" => mk::PYVENV,
        "CMakeCache.txt" => mk::CMAKE_CACHE,
        "args.gn" => mk::ARGS_GN,
        "build.ninja" => mk::BUILD_NINJA,
        "conda-meta" => mk::CONDA_META,
        "condabin" => mk::CONDA_BASE,
        "uv.lock" | "poetry.lock" | "pdm.lock" | "Pipfile.lock" => mk::PY_LOCK,
        "environment.yml" | "environment.yaml" => mk::ENV_YML,
        n if n.starts_with("requirements") && n.ends_with(".txt") => mk::REQUIREMENTS,
        n if n.ends_with(".cabal") => mk::CABAL,
        n if n.ends_with(".tf") => mk::TERRAFORM,
        "ProjectSettings" => mk::UNITY,
        n if [".csproj", ".fsproj", ".vbproj"].iter().any(|e| n.ends_with(e)) => mk::DOTNET,
        n if [".sln", ".slnx", ".vcxproj"].iter().any(|e| n.ends_with(e)) => mk::VISUAL_STUDIO,
        n if n.ends_with(".uproject") => mk::UNREAL,
        _ => 0,
    }
}

/// Rules that match a directory by what it *contains*.
pub fn content_rule(markers: u32) -> Option<&'static Rule> {
    if markers & mk::PYVENV != 0 {
        Some(&PY_VENV)
    } else if markers & mk::CONDA_META != 0 && markers & mk::CONDA_BASE == 0 {
        Some(&CONDA_ENV)
    } else if markers & mk::CMAKE_CACHE != 0 {
        Some(&NATIVE_BUILD)
    } else if markers & mk::ARGS_GN != 0 && markers & mk::BUILD_NINJA != 0 {
        Some(&GN_BUILD)
    } else {
        None
    }
}

#[derive(Debug, Clone, Copy)]
pub struct ChildMatch {
    pub rule: &'static Rule,
    /// Merge all matches inside one project into a single item.
    pub per_project: bool,
    /// Extra caveat that downgrades SAFE to REVIEW.
    pub caveat: Option<&'static str>,
    pub recent_secs: i64,
}

/// Rules that match a child directory by name, given its parent's markers.
pub fn project_child(name: &str, parent: u32) -> Option<ChildMatch> {
    let has = |f: u32| parent & f != 0;
    let single = |rule: &'static Rule| ChildMatch { rule, per_project: false, caveat: None, recent_secs: 2 * DAY };
    let grouped = |rule: &'static Rule| ChildMatch { rule, per_project: true, caveat: None, recent_secs: 0 };

    let hit = match name {
        "node_modules" => {
            let mut c = single(&NODE_MODULES);
            if !has(mk::PACKAGE_JSON) {
                c.caveat = Some("no package.json next to it; it may belong to an installed tool");
            }
            c
        }
        "target" if has(mk::CARGO_TOML) => single(&RUST_TARGET),
        "target" if has(mk::POM) => single(&JVM_BUILD),
        "build" | ".gradle" if has(mk::GRADLE) => single(&JVM_BUILD),
        "__pycache__" | ".pytest_cache" | ".mypy_cache" | ".ruff_cache" | ".hypothesis" | "htmlcov" => {
            grouped(&PY_CACHES)
        }
        n if n.ends_with(".egg-info") && has(mk::PY_PROJECT) => grouped(&PY_CACHES),
        ".tox" | ".nox" => single(&TOX_ENV),
        ".next" | ".nuxt" | ".svelte-kit" | ".angular" | ".parcel-cache" | ".turbo" | ".docusaurus" | ".astro"
        | ".vite" | ".cache"
            if has(mk::PACKAGE_JSON) =>
        {
            single(&JS_BUILD_CACHE)
        }
        "dist" | "build" | "out" | "coverage" | "storybook-static" | ".output" if has(mk::PACKAGE_JSON) => {
            single(&JS_OUTPUT)
        }
        "build" | "dist" if has(mk::PY_PROJECT) => single(&PY_BUILD),
        ".dart_tool" if has(mk::PUBSPEC) => single(&MISC_BUILD),
        "build" if has(mk::PUBSPEC) => single(&MISC_OUTPUT),
        ".stack-work" if has(mk::STACK) => single(&MISC_BUILD),
        "dist-newstyle" if has(mk::CABAL) => single(&MISC_BUILD),
        "_build" if has(mk::MIX) => single(&MISC_BUILD),
        "deps" if has(mk::MIX) => single(&MISC_OUTPUT),
        ".zig-cache" | "zig-cache" => single(&MISC_BUILD),
        "zig-out" if has(mk::ZIG) => single(&MISC_OUTPUT),
        ".terraform" if has(mk::TERRAFORM) => single(&MISC_OUTPUT),
        "Pods" if has(mk::PODFILE) => single(&MISC_OUTPUT),
        ".expo" if has(mk::PACKAGE_JSON) => single(&MISC_OUTPUT),
        n if n.starts_with("cmake-build-") => single(&MISC_BUILD),
        ".ipynb_checkpoints" => grouped(&NOTEBOOK_CKPT),
        "obj" if has(mk::DOTNET) => single(&DOTNET_OBJ),
        "bin" if has(mk::DOTNET) => single(&DOTNET_BIN),
        "Library" if has(mk::UNITY) => single(&ENGINE_CACHE),
        "Intermediate" | "DerivedDataCache" if has(mk::UNREAL) => single(&ENGINE_CACHE),
        #[cfg(windows)]
        ".vs" if has(mk::VISUAL_STUDIO) => single(&VS_STATE),
        #[cfg(windows)]
        "x64" | "Debug" | "Release" if has(mk::VISUAL_STUDIO) => single(&MSVC_BUILD),
        _ => return None,
    };
    Some(hit)
}

/// Is this directory name never worth descending into during the project walk?
pub fn walk_ignored(name: &str) -> bool {
    matches!(name, ".git" | ".hg" | ".svn" | ".jj" | ".bzr")
        // Program data and system folders, when a whole drive is searched.
        || cfg!(windows) && matches!(name, "AppData" | "$Recycle.Bin" | "System Volume Information")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn project_children() {
        let js = mk::PACKAGE_JSON;
        assert_eq!(project_child("node_modules", js).unwrap().rule.id, "NODE_MODULES");
        assert!(project_child("node_modules", 0).unwrap().caveat.is_some());
        assert!(project_child("target", 0).is_none());
        assert_eq!(project_child("target", mk::CARGO_TOML).unwrap().rule.id, "RUST_TARGET");
        assert!(project_child("__pycache__", 0).unwrap().per_project);
        assert!(project_child("build", 0).is_none());
        assert_eq!(project_child("build", mk::GRADLE).unwrap().rule.id, "JVM_BUILD");
        assert_eq!(project_child("dist", js).unwrap().rule.id, "JS_OUTPUT");
        assert_eq!(project_child(".next", js).unwrap().rule.id, "JS_BUILD_CACHE");
        assert!(project_child(".next", 0).is_none());
        assert_eq!(project_child("obj", mk::DOTNET).unwrap().rule.id, "DOTNET_OBJ");
        assert!(project_child("obj", js).is_none() && project_child("bin", mk::GIT).is_none());
        assert_eq!(project_child("Library", mk::UNITY).unwrap().rule.id, "ENGINE_CACHE");
        assert!(project_child("Library", 0).is_none(), "macOS-style or plain Library folders are left alone");
        assert_eq!(project_child("Intermediate", mk::UNREAL).unwrap().rule.id, "ENGINE_CACHE");
    }

    #[test]
    fn content_rules() {
        assert_eq!(content_rule(mk::PYVENV).unwrap().id, "PY_VENV");
        assert_eq!(content_rule(mk::CONDA_META).unwrap().id, "CONDA_ENV");
        assert!(content_rule(mk::CONDA_META | mk::CONDA_BASE).is_none());
        assert!(content_rule(mk::ARGS_GN).is_none());
        assert_eq!(content_rule(mk::ARGS_GN | mk::BUILD_NINJA).unwrap().id, "GN_BUILD");
        assert_eq!(marker_of("requirements-dev.txt"), mk::REQUIREMENTS);
        assert_eq!(marker_of("App.csproj"), mk::DOTNET);
        assert_eq!(marker_of("Game.uproject"), mk::UNREAL);
    }
}
