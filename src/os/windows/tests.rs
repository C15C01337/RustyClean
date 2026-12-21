//! These run on real Windows (and mostly under Wine).

use super::handle::{plain, verbatim};
use super::*;
use crate::clean::CleanProgress;
use crate::clean::tests::sandbox;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::os::windows::ffi::OsStringExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::Ordering::Relaxed;

/// A directory junction: needs no special rights, unlike a symlink.
fn junction(link: &Path, target: &Path) {
    let out = Command::new("cmd").args(["/c", "mklink", "/J"]).arg(link).arg(target).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
}

/// Write a file whose name plain Win32 paths cannot express.
fn write_verbatim(path: &Path, data: &[u8]) {
    let mut w = verbatim(path);
    w.pop();
    fs::write(PathBuf::from(OsString::from_wide(&w)), data).unwrap();
}

#[test]
fn path_forms() {
    let text = |p: &str| {
        let mut w = verbatim(Path::new(p));
        assert_eq!(w.pop(), Some(0));
        String::from_utf16(&w).unwrap()
    };
    assert_eq!(text(r"C:\a/b"), r"\\?\C:\a\b");
    assert_eq!(text(r"\\server\share\x"), r"\\?\UNC\server\share\x");
    assert_eq!(text(r"\\?\C:\a"), r"\\?\C:\a");
    let back = |p: &str| plain(&p.encode_utf16().collect::<Vec<_>>());
    assert_eq!(back(r"\\?\C:\a\b"), Path::new(r"C:\a\b"));
    assert_eq!(back(r"\\?\UNC\server\share"), Path::new(r"\\server\share"));
    assert_eq!(fold(Path::new("C:/Users/ME")), r"c:\users\me");
}

#[test]
fn quoting_survives_the_command_line_parser() {
    let q = |s: &str| quote(OsStr::new(s)).to_string_lossy().into_owned();
    assert_eq!(q("--dry-run"), r#""--dry-run""#);
    assert_eq!(q(r"C:\my dir\"), r#""C:\my dir\\""#);
    assert_eq!(q(r#"a"b"#), r#""a\"b""#);
    assert_eq!(q(r#"a\"b"#), r#""a\\\"b""#);
}

#[test]
fn measures_trees_without_following_junctions() {
    let root = sandbox("measure");
    fs::create_dir_all(root.join("a/b")).unwrap();
    fs::create_dir_all(root.join("outside")).unwrap();
    fs::write(root.join("outside/big"), vec![7u8; 5_000_000]).unwrap();
    fs::write(root.join("a/one"), vec![1u8; 100_000]).unwrap();
    fs::write(root.join("a/b/two"), vec![2u8; 200_000]).unwrap();
    junction(&root.join("a").join("link"), &root.join("outside"));
    let m = measure(&root.join("a"), false, None);
    assert_eq!(m.files, 3, "two files and the junction itself");
    assert!((300_000..1_000_000).contains(&m.bytes), "bytes={}", m.bytes);
    let now = crate::fmtx::now();
    assert!((now - 600..=now + 5).contains(&m.newest), "newest={} now={now}", m.newest);
    assert_eq!(m.errors, 0);
    // A directory with more entries than one listing batch holds.
    let many = root.join("many");
    fs::create_dir_all(&many).unwrap();
    for i in 0..1500 {
        fs::write(many.join(format!("a-rather-long-file-name-to-fill-the-buffer-{i:05}")), b"").unwrap();
    }
    assert_eq!(measure(&many, false, None).files, 1500);
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn hard_links_are_shared_out_when_asked() {
    let root = sandbox("links");
    fs::write(root.join("one"), vec![1u8; 400_000]).unwrap();
    fs::hard_link(root.join("one"), root.join("two")).unwrap();
    let plain = measure(&root, false, None).bytes;
    let shared = measure(&root, true, None).bytes;
    assert!(plain >= 800_000 && (400_000..500_000).contains(&shared), "plain={plain} shared={shared}");
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn removes_trees_but_never_what_a_junction_points_to() {
    let root = sandbox("rm");
    let victim = root.join("tmp").join("junk");
    let precious = root.join("precious");
    fs::create_dir_all(victim.join("deep").join("er")).unwrap();
    fs::create_dir_all(&precious).unwrap();
    fs::write(precious.join("keep.txt"), b"keep").unwrap();
    fs::write(victim.join("deep").join("er").join("f"), b"x").unwrap();
    junction(&victim.join("link"), &precious);
    // Read-only files, as in the Go module cache.
    let ro = victim.join("read-only");
    fs::write(&ro, b"x").unwrap();
    let mut perms = fs::metadata(&ro).unwrap().permissions();
    perms.set_readonly(true);
    fs::set_permissions(&ro, perms).unwrap();
    // Names that Win32 paths treat specially.
    write_verbatim(&victim.join("nul"), b"x");
    write_verbatim(&victim.join("trailing."), b"x");
    // A path longer than 260 characters.
    let long = (0..8).fold(victim.join("long"), |p, _| p.join("x".repeat(50)));
    fs::create_dir_all(&long).unwrap();
    fs::write(long.join("f"), b"x").unwrap();

    assert_eq!(measure(&victim, false, None).files, 6);
    let prog = CleanProgress::default();
    remove_path(&victim, &prog).unwrap();
    assert!(fs::symlink_metadata(&victim).is_err());
    assert_eq!(fs::read(precious.join("keep.txt")).unwrap(), b"keep", "junction target must survive");
    assert_eq!(prog.files_removed.load(Relaxed), 6);
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn a_top_level_junction_is_removed_as_a_link() {
    let root = sandbox("rm-link");
    fs::create_dir_all(root.join("target")).unwrap();
    fs::create_dir_all(root.join("tmp")).unwrap();
    fs::write(root.join("target").join("keep"), b"keep").unwrap();
    let link = root.join("tmp").join("link");
    junction(&link, &root.join("target"));
    remove_path(&link, &CleanProgress::default()).unwrap();
    assert!(fs::symlink_metadata(&link).is_err());
    assert!(root.join("target").join("keep").exists());
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn refuses_a_parent_that_is_a_junction() {
    let root = sandbox("rm-parent");
    fs::create_dir_all(root.join("real").join("victim")).unwrap();
    junction(&root.join("alias"), &root.join("real"));
    let err = remove_path(&root.join("alias").join("victim"), &CleanProgress::default()).unwrap_err();
    assert!(err.to_string().contains("parent directory changed"), "{err}");
    assert!(root.join("real").join("victim").exists());
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn a_busy_file_stays_and_everything_else_goes() {
    use std::os::windows::fs::OpenOptionsExt;
    let root = sandbox("rm-busy");
    let victim = root.join("junk");
    for d in ["a", "b", "c"] {
        fs::create_dir_all(victim.join(d)).unwrap();
        fs::write(victim.join(d).join("f"), b"x").unwrap();
    }
    // Opened without delete sharing, as most programs do.
    let busy = fs::OpenOptions::new().read(true).share_mode(1).open(victim.join("b").join("f")).unwrap();
    assert!(delete_blocker(&victim.join("b").join("f")).is_some_and(|why| why.contains("another program")));

    let err = remove_path(&victim, &CleanProgress::default()).unwrap_err().to_string();
    assert!(err.contains("1 entry is still in use") && err.contains(r"b\f"), "{err}");
    assert!(!victim.join("a").exists() && !victim.join("c").exists());
    assert!(victim.join("b").join("f").exists());

    drop(busy);
    remove_path(&victim, &CleanProgress::default()).unwrap();
    assert!(!victim.exists());
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn sees_open_files_and_working_directories_of_other_processes() {
    let root = sandbox("held");
    fs::create_dir_all(root.join("cwd")).unwrap();
    fs::create_dir_all(root.join("idle")).unwrap();
    let mut child = Command::new("ping")
        .args(["-n", "30", "127.0.0.1"])
        .current_dir(root.join("cwd"))
        .stdout(std::process::Stdio::null())
        .spawn()
        .unwrap();
    let file = fs::File::create(root.join("open.log")).unwrap();
    std::thread::sleep(std::time::Duration::from_millis(300));

    let inuse = crate::inuse::InUse::snapshot(std::slice::from_ref(&root));
    let cwd = inuse.holder(&root.join("cwd")).map(|(pid, name)| (pid, name.to_lowercase()));
    let open = inuse.holder(&root.join("open.log")).map(|(pid, _)| pid);
    let idle = inuse.holder(&root.join("idle")).is_some();
    let _ = child.kill();
    let _ = child.wait();
    drop(file);
    assert_eq!(cwd, Some((child.id(), "ping.exe".into())));
    assert_eq!(open, Some(std::process::id()));
    assert!(!idle);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn knows_the_user_and_the_disks() {
    assert!(user_sid().is_some_and(|s| s.starts_with("S-1-")));
    let disks = disks();
    assert_eq!(disks.iter().filter(|d| d.system).count(), 1, "{disks:?}");
    assert!(disks.iter().all(|d| d.root.is_dir() && d.total >= d.free && d.letter().is_some()), "{disks:?}");
}

#[test]
fn programs_are_found_by_full_path_only() {
    let root = sandbox("path");
    for dir in ["bin", "downloads"] {
        fs::create_dir_all(root.join(dir)).unwrap();
        fs::write(root.join(dir).join("docker.exe"), "").unwrap();
    }
    let find = |path: &str| find_in(OsStr::new(path), "docker.exe");
    let bin = root.join("bin");
    assert_eq!(find(&format!(r"relative;.;{}", bin.display())), Some(bin.join("docker.exe")));
    assert_eq!(find(""), None);
    assert_eq!(find("."), None);
    assert!(docker_program().is_none_or(|p| Path::new(&p).is_absolute()));
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn system_folders_come_from_windows() {
    let windows = windows_dir();
    assert!(windows.join("System32").is_dir(), "{windows:?}");
    assert!(program_data().is_some_and(|p| p.is_dir()));
    assert!(program_files().iter().any(|p| p.ends_with("Program Files")), "{:?}", program_files());
}
