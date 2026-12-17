"""Benchmark `rustyclean scan --json` on this machine.

Usage: python3 -I scripts/bench/scan.py target/release/rustyclean

Read-only: it only scans. Prints aggregates (timings, counts, sizes per safety
level and category), never item names or paths, so the output is safe to share.
"""
import json, subprocess, sys, time, statistics
from collections import Counter, defaultdict

BIN = sys.argv[1]
def run(extra):
    t = time.perf_counter()
    out = subprocess.run([BIN, *extra, "scan", "--json"], capture_output=True, check=True).stdout
    wall = time.perf_counter() - t
    return wall, json.loads(out)

def summarize(label, extra, n):
    run(extra)  # warm the page cache
    walls, scans, doc = [], [], None
    for _ in range(n):
        w, doc = run(extra)
        walls.append(w); scans.append(doc["scan_seconds"])
    print(f"{label}: wall median {statistics.median(walls):.3f}s (min {min(walls):.3f}, max {max(walls):.3f}); "
          f"scan median {statistics.median(scans):.3f}s; files {doc['files_measured']:,}; items {len(doc['items'])}")
    return doc

doc = summarize("default (with docker)", [], 5)
summarize("--no-docker", ["--no-docker"], 5)

items = doc["items"]
by_safety = defaultdict(lambda: [0, 0])
by_cat = defaultdict(lambda: [0, 0])
for it in items:
    by_safety[it["safety"]][0] += 1; by_safety[it["safety"]][1] += it["bytes"]
    by_cat[it["category"]][0] += 1; by_cat[it["category"]][1] += it["bytes"]
gb = lambda b: f"{b/1024**3:.2f} GiB"
print("by safety:", {k: (v[0], gb(v[1])) for k, v in sorted(by_safety.items())})
print("by category:", {k: (v[0], gb(v[1])) for k, v in sorted(by_cat.items(), key=lambda kv: -kv[1][1])})
print("rules hit:", len(Counter(it["rule"] for it in items)))
print("actions:", Counter(it["action"]["type"] for it in items))

print("thread scaling (--no-docker, median of 3 scan_seconds):")
for th in [2, 4, 8, 16, 32, 64]:
    run(["--no-docker", "--threads", str(th)])
    s = [run(["--no-docker", "--threads", str(th)])[1]["scan_seconds"] for _ in range(3)]
    print(f"  threads={th:<3} {statistics.median(s):.3f}s")
