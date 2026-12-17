"""Synthetic cleanup benchmark: `rustyclean clean` vs `rm -rf` on identical trees.

Usage: python3 -I scripts/bench/clean.py target/release/rustyclean /path/to/scratch/dir

Works only inside `<scratch dir>/rustyclean-bench/`, which it creates and
removes; nothing else in the scratch dir is touched. It builds two identical fake homes (30 JS projects with 300 packages each, 10 Rust
projects with 2,000 build files each; everything aged 40 days) inside the
scratch dir, cleans one with rustyclean (`--home`/`--tmp` point into the
scratch dir, Docker off) and removes the same folders from the other with
`rm -rf`.
"""
import os, re, shutil, subprocess, sys, time, statistics
BIN = sys.argv[1]
if not os.path.isdir(sys.argv[2]):
    sys.exit(f"scratch dir {sys.argv[2]} does not exist")
BASE = os.path.join(os.path.realpath(sys.argv[2]), "rustyclean-bench")
if os.path.exists(BASE):
    sys.exit(f"{BASE} already exists; remove it or pick another scratch dir")
OLD = time.time() - 40 * 86400

def gen(home):
    files = dirs = 0
    for p in range(30):                      # 30 JS projects
        proj = f"{home}/code/web{p}"
        os.makedirs(proj); open(f"{proj}/package.json", "w").write("{}"); files += 1
        for k in range(300):                 # 300 packages each
            pkg = f"{proj}/node_modules/pkg{k}/lib"
            os.makedirs(pkg); dirs += 2
            for f in range(5):
                open(f"{pkg}/m{f}.js", "w").write("x" * 200); files += 1
            open(f"{proj}/node_modules/pkg{k}/package.json", "w").write("{}"); files += 1
    for p in range(10):                      # 10 Rust projects
        proj = f"{home}/code/rs{p}"
        os.makedirs(f"{proj}/target/debug/deps"); dirs += 3
        open(f"{proj}/Cargo.toml", "w").write("[package]"); files += 1
        for f in range(2000):
            open(f"{proj}/target/debug/deps/lib{f}.rlib", "w").write("x" * 200); files += 1
    for root, ds, fs in os.walk(home, topdown=False):   # age everything, children first
        for n in fs + ds:
            os.utime(os.path.join(root, n), (OLD, OLD), follow_symlinks=False)
    os.utime(home, (OLD, OLD))
    return files, dirs

def targets(home):
    return [f"{home}/code/{d}/{t}" for d in sorted(os.listdir(f"{home}/code"))
            for t in ("node_modules", "target") if os.path.isdir(f"{home}/code/{d}/{t}")]

rc, rm = [], []
for i in range(3):
    shutil.rmtree(BASE, ignore_errors=True)  # only our own subdir from the previous run
    a, b = f"{BASE}/a", f"{BASE}/b"
    files, dirs = gen(f"{a}/home"); gen(f"{b}/home"); os.makedirs(f"{a}/tmp")
    t = time.perf_counter()
    out = subprocess.run([BIN, "--home", f"{a}/home", "--tmp", f"{a}/tmp", "--no-docker", "clean", "--yes"],
                         capture_output=True, text=True, check=True).stdout
    rc_wall = time.perf_counter() - t
    m = re.search(r"Freed (.+?) in ([\d.]+)s · (\d+) ok · (\d+) failed", out)
    left = [p for p in targets(f"{a}/home")]
    t = time.perf_counter()
    subprocess.run(["rm", "-rf", *targets(f"{b}/home")], check=True)
    rm_wall = time.perf_counter() - t
    rc.append((rc_wall, float(m.group(2)))); rm.append(rm_wall)
    print(f"run {i}: {files:,} files + {dirs:,} dirs | rustyclean total {rc_wall:.3f}s (delete phase {m.group(2)}s, "
          f"freed {m.group(1)}, ok {m.group(3)}, failed {m.group(4)}, leftovers {len(left)}) | rm -rf {rm_wall:.3f}s")
shutil.rmtree(BASE, ignore_errors=True)
print(f"median: rustyclean scan+clean {statistics.median(r[0] for r in rc):.3f}s, "
      f"delete phase {statistics.median(r[1] for r in rc):.3f}s, rm -rf {statistics.median(rm):.3f}s")
