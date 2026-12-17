//! Core data types shared by the scanner, planner, cleaner and UI.

use std::fs::Metadata;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Category {
    AiAgents,
    Browser,
    Temp,
    NodeModules,
    VirtualEnvs,
    BuildArtifacts,
    PackageCaches,
    Docker,
    MlModels,
    AppCaches,
}

impl Category {
    pub const ALL: [Category; 10] = [
        Category::AiAgents,
        Category::Browser,
        Category::Temp,
        Category::NodeModules,
        Category::VirtualEnvs,
        Category::BuildArtifacts,
        Category::PackageCaches,
        Category::Docker,
        Category::MlModels,
        Category::AppCaches,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Category::AiAgents => "AI Agents",
            Category::Browser => "Browser Automation",
            Category::Temp => "Temp Files",
            Category::NodeModules => "node_modules",
            Category::VirtualEnvs => "Virtual Envs",
            Category::BuildArtifacts => "Build Artifacts",
            Category::PackageCaches => "Package Caches",
            Category::Docker => "Docker",
            Category::MlModels => "ML Models",
            Category::AppCaches => "App Caches",
        }
    }

    pub fn icon(self) -> &'static str {
        match self {
            Category::AiAgents => "✦",
            Category::Browser => "◎",
            Category::Temp => "○",
            Category::NodeModules => "■",
            Category::VirtualEnvs => "◇",
            Category::BuildArtifacts => "▲",
            Category::PackageCaches => "▤",
            Category::Docker => "◈",
            Category::MlModels => "●",
            Category::AppCaches => "▣",
        }
    }

    pub fn slug(self) -> &'static str {
        match self {
            Category::AiAgents => "ai-agents",
            Category::Browser => "browser",
            Category::Temp => "temp",
            Category::NodeModules => "node-modules",
            Category::VirtualEnvs => "venvs",
            Category::BuildArtifacts => "build",
            Category::PackageCaches => "package-caches",
            Category::Docker => "docker",
            Category::MlModels => "ml-models",
            Category::AppCaches => "app-caches",
        }
    }
}

/// How confident we are that deleting an item is harmless.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Safety {
    /// Regenerable, no user data. Pre-selected by "select safe".
    Safe,
    /// Probably fine, but worth a look.
    Review,
    /// Expensive or impossible to get back (history, models, volumes).
    Caution,
    /// In use, owned by someone else, or a system file. Never deleted.
    Protected,
}

impl Safety {
    pub fn label(self) -> &'static str {
        match self {
            Safety::Safe => "SAFE",
            Safety::Review => "REVIEW",
            Safety::Caution => "CAUTION",
            Safety::Protected => "LOCKED",
        }
    }

    pub fn weight(self) -> f64 {
        match self {
            Safety::Safe => 1.0,
            Safety::Review => 0.45,
            Safety::Caution => 0.12,
            Safety::Protected => 0.0,
        }
    }
}

/// A detection rule: what something is, why it can go, and how it comes back.
#[derive(Debug)]
pub struct Rule {
    pub id: &'static str,
    pub label: &'static str,
    pub category: Category,
    pub safety: Safety,
    pub why: &'static str,
    pub regen: &'static str,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    /// Remove the item's paths from disk.
    Delete,
    /// Run a tool's own cleanup command (docker prune, conda clean, ...).
    Command { program: String, args: Vec<String> },
}

impl Action {
    pub fn describe(&self) -> String {
        match self {
            Action::Delete => "delete files".to_string(),
            Action::Command { program, args } => {
                let prog = Path::new(program)
                    .file_name()
                    .map(|s| s.to_string_lossy().into_owned())
                    .unwrap_or_else(|| program.clone());
                format!("run `{} {}`", prog, args.join(" "))
            }
        }
    }
}

/// Disk usage summary of a file tree.
#[derive(Clone, Copy, Debug, Default)]
pub struct Measure {
    /// Allocated bytes on disk (st_blocks * 512, hard links shared out).
    pub bytes: u64,
    pub files: u64,
    /// Newest mtime anywhere in the tree (unix seconds, 0 = unknown).
    pub newest: i64,
    /// Newest *file* atime in the tree: when something last read it. Directory
    /// atimes are ignored because scanning itself (readdir) bumps them.
    pub accessed: i64,
    /// Entries that could not be read.
    pub errors: u64,
}

impl Measure {
    #[inline]
    pub fn add_meta(&mut self, md: &Metadata) {
        let alloc = md.blocks().saturating_mul(512);
        if md.is_dir() {
            self.bytes += alloc;
        } else {
            self.files += 1;
            let links = md.nlink().max(1);
            // A hard-linked file is only freed when every link goes; share it out.
            self.bytes += if links > 1 { alloc / links } else { alloc };
            if md.file_type().is_file() {
                self.accessed = self.accessed.max(md.atime());
            }
        }
        self.newest = self.newest.max(md.mtime());
    }

    #[inline]
    pub fn merge(mut self, o: Measure) -> Measure {
        self.bytes += o.bytes;
        self.files += o.files;
        self.newest = self.newest.max(o.newest);
        self.accessed = self.accessed.max(o.accessed);
        self.errors += o.errors;
        self
    }
}

/// A single path found by the scanner, before grouping into an [`Item`].
#[derive(Clone, Debug)]
pub struct Candidate {
    pub rule: &'static Rule,
    /// Display name (or group label when `group` is set).
    pub name: String,
    pub path: PathBuf,
    pub m: Measure,
    pub owner: Option<u32>,
    pub safety: Safety,
    pub notes: Vec<String>,
    pub action: Action,
    /// Last time the thing was *used* (read), from file atimes.
    pub last_used: Option<i64>,
    /// Anything used more recently than this is downgraded from SAFE to REVIEW
    /// (0 = usage does not matter, e.g. for download caches).
    pub use_secs: i64,
    /// Candidates with the same rule + group key are merged into one item.
    pub group: Option<String>,
    /// Anything modified more recently than this is downgraded from SAFE to REVIEW.
    pub recent_secs: i64,
    /// Explains the recency downgrade ("may belong to an active session").
    pub recent_hint: &'static str,
    /// Overrides the location column (used for docker, which has no path).
    pub display: Option<String>,
}

impl Candidate {
    pub fn new(rule: &'static Rule, name: impl Into<String>, path: impl Into<PathBuf>) -> Self {
        Candidate {
            rule,
            name: name.into(),
            path: path.into(),
            m: Measure::default(),
            owner: None,
            safety: rule.safety,
            notes: Vec::new(),
            action: Action::Delete,
            last_used: None,
            use_secs: 0,
            group: None,
            recent_secs: 0,
            recent_hint: "may belong to an active session",
            display: None,
        }
    }

    pub fn grouped(mut self, key: impl Into<String>) -> Self {
        self.group = Some(key.into());
        self
    }

    pub fn recent(mut self, secs: i64, hint: &'static str) -> Self {
        self.recent_secs = secs;
        self.recent_hint = hint;
        self
    }

    pub fn used_within(mut self, secs: i64) -> Self {
        self.use_secs = secs;
        self
    }

    pub fn downgrade(&mut self, to: Safety, note: impl Into<String>) {
        if to > self.safety {
            self.safety = to;
        }
        self.notes.push(note.into());
    }
}

#[derive(Clone, Debug)]
pub struct Entry {
    pub path: PathBuf,
    pub bytes: u64,
}

/// One row in the UI: a single path, or a group of similar paths.
#[derive(Clone, Debug)]
pub struct Item {
    pub id: usize,
    pub rule: &'static Rule,
    pub name: String,
    pub location: String,
    /// Sorted largest first.
    pub entries: Vec<Entry>,
    pub bytes: u64,
    pub files: u64,
    pub newest: i64,
    pub last_used: Option<i64>,
    pub safety: Safety,
    pub notes: Vec<String>,
    pub action: Action,
    pub score: f64,
    pub checked: bool,
    pub partial: bool,
}

impl Item {
    pub fn category(&self) -> Category {
        self.rule.category
    }

    pub fn selectable(&self) -> bool {
        self.safety != Safety::Protected
    }
}
