"""Render the README charts (docs/charts/*.svg) from the numbers below.

Usage: python3 -I scripts/charts.py

Stdlib only. Update the DATA section after re-running scripts/bench/*.py or
changing the rule catalog, then re-run this script.

Design notes: dark surface to match the screenshots; status colours (SAFE /
REVIEW / CAUTION) come from a colour-blind-validated status palette and always
carry a text label; magnitudes use one hue; bars are <= 24px with a 4px rounded
data end, square at the baseline, and a 2px surface gap between touching marks.
"""

from pathlib import Path

# ── DATA ────────────────────────────────────────────────────────────────────
# The Windows build; the Linux build has the same rules without WINDOWS_ONLY of them.
WINDOWS_ONLY = 20
RULES_BY_SAFETY = [("SAFE", 47), ("REVIEW", 29), ("CAUTION", 4), ("LOCKED", 4)]
RULES_BY_CATEGORY = [
    ("Package caches", 17), ("Build artifacts", 16), ("App caches", 12), ("Windows system", 10),
    ("AI agents", 8), ("Temp files", 8), ("Browser automation", 4), ("Docker", 4), ("Virtual envs", 3),
    ("node_modules", 1), ("ML models", 1),
]
# scripts/bench/scan.py, --no-docker, median of 3 (Ryzen 7 5800H, 16 threads, WSL2, ext4)
SCAN_BY_THREADS = [(2, 1.735), (4, 1.394), (8, 0.925), (16, 0.423), (32, 0.368), (64, 0.626)]
DEFAULT_THREADS = 32
SCAN_FILES, SCAN_SECS = 410_555, 0.38
# scripts/bench/clean.py, median of 3
CLEAN_FILES, CLEAN_DIRS, CLEAN_TOTAL, RM_RF = 74_040, 18_030, 0.664, 3.457

# ── STYLE ───────────────────────────────────────────────────────────────────
SURFACE, PANEL, EDGE = "#16161e", "#1f2335", "#3b4261"
TEXT, TEXT_2, TEXT_3 = "#e6ebff", "#8189b3", "#4a5175"
SERIES = "#338ced"  # single hue for magnitudes
STATUS = {"SAFE": "#0aac23", "REVIEW": "#fbb315", "CAUTION": "#dc3c3d", "LOCKED": "#6b7394"}
FONT = "font-family=\"-apple-system,BlinkMacSystemFont,'Segoe UI',Helvetica,Arial,sans-serif\""
W = 880


def esc(s: str) -> str:
    return s.replace("&", "&amp;").replace("<", "&lt;").replace(">", "&gt;")


def text(x, y, s, size=13, fill=TEXT_2, weight=400, anchor="start"):
    return (f'<text x="{x:.1f}" y="{y:.1f}" font-size="{size}" fill="{fill}" font-weight="{weight}" '
            f'text-anchor="{anchor}">{esc(s)}</text>')


def hbar(x, y, w, h, fill, r=4):
    """Horizontal bar: square at the baseline (left), rounded data end (right)."""
    r = min(r, w / 2, h / 2)
    return (f'<path d="M{x:.1f} {y:.1f}H{x + w - r:.1f}Q{x + w:.1f} {y:.1f} {x + w:.1f} {y + r:.1f}'
            f'V{y + h - r:.1f}Q{x + w:.1f} {y + h:.1f} {x + w - r:.1f} {y + h:.1f}H{x:.1f}Z" fill="{fill}"/>')


def vbar(x, base, w, h, fill, r=4):
    """Vertical bar growing up from `base`: square at the baseline, rounded top."""
    r = min(r, w / 2, h / 2)
    top = base - h
    return (f'<path d="M{x:.1f} {base:.1f}V{top + r:.1f}Q{x:.1f} {top:.1f} {x + r:.1f} {top:.1f}'
            f'H{x + w - r:.1f}Q{x + w:.1f} {top:.1f} {x + w:.1f} {top + r:.1f}V{base:.1f}Z" fill="{fill}"/>')


def svg(h, title, body):
    return (f'<svg xmlns="http://www.w3.org/2000/svg" width="{W}" height="{h}" viewBox="0 0 {W} {h}" '
            f'role="img" aria-label="{esc(title)}" {FONT}>\n<title>{esc(title)}</title>\n'
            f'<rect width="{W}" height="{h}" rx="10" fill="{SURFACE}"/>\n' + "\n".join(body) + "\n</svg>\n")


def rules_chart():
    total = sum(n for _, n in RULES_BY_SAFETY)
    body = [text(28, 40, f"{total} detection rules", 18, TEXT, 700),
            text(28, 62, f"{total - WINDOWS_ONLY} on Linux, {WINDOWS_ONLY} more on Windows. Each one carries a safety level, "
                 "a reason and how it comes back.", 13)]
    # Tall segmented bar: one whole, parts read at a glance. 2px surface gap between segments.
    x0, y0, bw, bh, gap = 28, 84, W - 56, 24, 2
    x = x0
    for i, (name, n) in enumerate(RULES_BY_SAFETY):
        last = i == len(RULES_BY_SAFETY) - 1
        w = (bw - gap * (len(RULES_BY_SAFETY) - 1)) * n / total
        body.append(hbar(x, y0, w, bh, STATUS[name], r=4 if last else 0))
        label = f"{name} {n}"
        if w > 9 * len(label) + 16:  # only label a segment the text fits inside
            body.append(text(x + 10, y0 + 16.5, label, 13, "#11131c", 700))
        x += w + gap
    # Legend (kept for the segmented bar): swatch + name + count + share.
    lx = x0
    for name, n in RULES_BY_SAFETY:
        body.append(f'<rect x="{lx}" y="{y0 + 40}" width="12" height="12" rx="2" fill="{STATUS[name]}"/>')
        label = f"{name}  {n}  ({n / total:.0%})"
        body.append(text(lx + 18, y0 + 50.5, label, 13, TEXT))
        lx += 18 + 8.2 * len(label) + 28

    # Meter list: a name, a bar and a figure per row, bars aligned. One hue.
    top = y0 + 92
    body.append(text(28, top, "Rules per category", 14, TEXT, 700))
    name_w, row, bar_h = 170, 26, 14
    max_n = max(n for _, n in RULES_BY_CATEGORY)
    track = W - 56 - name_w - 40
    for i, (name, n) in enumerate(RULES_BY_CATEGORY):
        y = top + 18 + i * row
        body.append(text(28, y + 11.5, name, 13, TEXT))
        body.append(hbar(28 + name_w, y, max(track * n / max_n, 4), bar_h, SERIES))
        body.append(text(28 + name_w + track * n / max_n + 8, y + 11.5, str(n), 13, TEXT_2))
    h = top + 18 + len(RULES_BY_CATEGORY) * row + 14
    return svg(h, f"{total} detection rules by safety level and category", body)


def tile(x, y, w, h, value, label, note):
    return [f'<rect x="{x}" y="{y}" width="{w}" height="{h}" rx="8" fill="{PANEL}" stroke="{EDGE}"/>',
            text(x + 18, y + 44, value, 32, TEXT, 700),
            text(x + 18, y + 70, label, 13, TEXT),
            text(x + 18, y + 90, note, 12, TEXT_2)]


def performance_chart():
    body = [text(28, 40, "Performance", 18, TEXT, 700),
            text(28, 62, "Ryzen 7 5800H (8 cores / 16 threads), WSL2, ext4, warm page cache; medians of repeated runs.",
                 13)]
    tw, th, ty = (W - 56 - 2 * 16) / 3, 104, 82
    speedup = RM_RF / CLEAN_TOTAL
    body += tile(28, ty, tw, th, f"{SCAN_SECS:.2f} s", f"scan {SCAN_FILES:,} files", "a real dev home, Docker skipped")
    body += tile(28 + tw + 16, ty, tw, th, f"{CLEAN_TOTAL:.2f} s",
                 f"clean {CLEAN_FILES // 1000}k files + {CLEAN_DIRS // 1000}k dirs", "synthetic tree, scan included")
    body += tile(28 + 2 * (tw + 16), ty, tw, th, f"{speedup:.1f}×", "faster than rm -rf",
                 f"rm -rf took {RM_RF:.2f} s on the same tree")

    # Column chart: scan time by thread count. One series, one hue, no legend.
    top = ty + th + 44
    body.append(text(28, top, "Scan time by thread count (lower is better)", 14, TEXT, 700))
    px, pw, ph = 80, W - 80 - 40, 190
    base = top + 26 + ph
    ymax = 2.0
    for t in (0.0, 0.5, 1.0, 1.5, 2.0):  # recessive grid
        gy = base - ph * t / ymax
        body.append(f'<line x1="{px}" y1="{gy:.1f}" x2="{px + pw}" y2="{gy:.1f}" stroke="{EDGE}" '
                    f'stroke-width="1" stroke-opacity="{1 if t == 0 else 0.5}"/>')
        body.append(text(px - 10, gy + 4, f"{t:.1f} s", 12, TEXT_2, anchor="end"))
    slot = pw / len(SCAN_BY_THREADS)
    bar_w = 24
    best = min(s for _, s in SCAN_BY_THREADS)
    for i, (threads, secs) in enumerate(SCAN_BY_THREADS):
        cx = px + slot * i + slot / 2
        body.append(vbar(cx - bar_w / 2, base, bar_w, ph * secs / ymax, SERIES))
        body.append(text(cx, base + 20, f"{threads}", 13, TEXT, anchor="middle"))
        # Selective direct labels: the slowest, the default, the fastest.
        if threads == DEFAULT_THREADS or secs == best or i == 0:
            body.append(text(cx, base - ph * secs / ymax - 8, f"{secs:.2f} s", 12, TEXT, 700, "middle"))
        if threads == DEFAULT_THREADS:
            body.append(text(cx, base + 37, "default (2 × cores)", 12, TEXT_2, anchor="middle"))
    body.append(text(px + pw / 2, base + 56, "scanner threads (--threads)", 12, TEXT_2, anchor="middle"))
    return svg(base + 72, "rustyclean performance: scan and cleanup timings", body)


if __name__ == "__main__":
    out = Path(__file__).resolve().parent.parent / "docs" / "charts"
    out.mkdir(parents=True, exist_ok=True)
    (out / "rules.svg").write_text(rules_chart())
    (out / "performance.svg").write_text(performance_chart())
    print("wrote", ", ".join(str(p) for p in sorted(out.glob("*.svg"))))
