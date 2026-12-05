#!/usr/bin/env python3
"""Soak report (#28): samples.csv from scripts/soak.sh -> report.md + memory.svg, and a verdict.

Usage: soak-report.py samples.csv [--out DIR] [--max-growth-mb N] [--run-status N] [--title T] [--log FILE]

Memory growth is the median RSS of the last tenth of the run minus the median of the tenth after
warm-up (10-20 %), so start-up allocation and one-off spikes don't count. A pid that changes, or
vanishes and comes back, between samples is a crash (the app restarted); so is one that vanishes
at the end before the run log's `alive_at_end` time (a crash in the last moments). Exits 1 when the run
failed (--run-status != 0), anything crashed, or growth exceeds --max-growth-mb.
Stdlib only.
"""
import argparse
import csv
import datetime
import re
import os
import statistics
import sys


def load(path):
    rows = []
    with open(path, newline="") as f:
        for r in csv.DictReader(f):
            def num(k):
                v = (r.get(k) or "").strip()
                try:
                    return float(v)
                except ValueError:
                    return None
            rows.append({
                "time": (r.get("time") or "").strip(),
                "t": num("elapsed_s") or 0.0,
                "pid": (r.get("pid") or "").strip(),
                "rss_mb": (num("rss_kb") / 1024) if num("rss_kb") is not None else None,
                "cpu": num("cpu_pct"),
                "cpu_time": num("cpu_time_s"),
                "idlew": num("idle_wakeups"),
                "threads": num("threads"),
            })
    return rows


def alive_at_end(log):
    """When the run said the process was still alive at its end (unix seconds), from the run log:
    donut-soak's `alive_at_end N`, or SoakUITests' `DONUT-SOAK alive_at_end N`. None without one."""
    if not log or not os.path.exists(log):
        return None
    found = None
    with open(log, errors="replace") as f:
        for line in f:
            m = re.search(r"alive_at_end (\d+)", line)
            if m:
                found = int(m.group(1))
    return found


def unix(iso):
    try:
        return datetime.datetime.strptime(iso, "%Y-%m-%dT%H:%M:%SZ").replace(tzinfo=datetime.timezone.utc).timestamp()
    except ValueError:
        return None


def crashes(rows, alive_at=None):
    """Times at which the sampled process changed or disappeared after it first appeared. A
    trailing disappearance is the run finishing only when it was sampled after the run said the
    process was alive at its end (`alive_at`); otherwise it is a crash near the end."""
    seen, last, events = False, None, []
    for r in rows:
        if r["pid"]:
            if seen and last is None:
                events.append((r["t"], "came back as pid %s" % r["pid"], r["time"]))
            elif seen and r["pid"] != last:
                events.append((r["t"], "pid %s replaced by %s" % (last, r["pid"]), r["time"]))
            seen, last = True, r["pid"]
        elif seen and last is not None:
            events.append((r["t"], "pid %s gone" % last, r["time"]))
            last = None
    if events and events[-1][1].endswith("gone") and rows and not rows[-1]["pid"]:
        gone_at = unix(events[-1][2])
        if alive_at is not None and gone_at is not None and gone_at >= alive_at:
            events.pop()
        else:
            t, what, iso = events[-1]
            events[-1] = (t, what + " before the run reported it alive at its end", iso)
    return [(t, what) for t, what, _ in events]


def window_median(vals, lo, hi):
    n = len(vals)
    part = vals[int(n * lo):max(int(n * hi), int(n * lo) + 1)]
    return statistics.median(part) if part else None


def svg(rows, path, title):
    pts = [(r["t"], r["rss_mb"]) for r in rows if r["rss_mb"] is not None]
    w, h, pad = 900, 320, 50
    if not pts:
        body = '<text x="20" y="40">no samples</text>'
    else:
        tmax = max(p[0] for p in pts) or 1
        lo, hi = min(p[1] for p in pts), max(p[1] for p in pts)
        lo, hi = lo * 0.95, hi * 1.05 if hi > lo else lo + 1
        x = lambda t: pad + (w - 2 * pad) * t / tmax
        y = lambda m: h - pad - (h - 2 * pad) * (m - lo) / (hi - lo)
        line = " ".join("%.1f,%.1f" % (x(t), y(m)) for t, m in pts)
        ticks = "".join(
            '<text x="%d" y="%.1f" font-size="11" text-anchor="end">%.0f MB</text>' % (pad - 6, y(lo + (hi - lo) * k / 4) + 4, lo + (hi - lo) * k / 4)
            for k in range(5))
        body = ('<polyline fill="none" stroke="currentColor" stroke-width="1.5" points="%s"/>' % line + ticks +
                '<text x="%d" y="%d" font-size="11">0</text><text x="%d" y="%d" font-size="11" text-anchor="end">%.0f s</text>'
                % (pad, h - pad + 16, w - pad, h - pad + 16, tmax))
    with open(path, "w") as f:
        f.write('<svg xmlns="http://www.w3.org/2000/svg" width="%d" height="%d" font-family="sans-serif">'
                '<text x="%d" y="24" font-size="14">%s: resident memory</text>%s</svg>\n'
                % (w, h, pad, title.replace("&", "&amp;").replace("<", "&lt;"), body))


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("csv")
    ap.add_argument("--out", default=None)
    ap.add_argument("--max-growth-mb", type=float, default=64)
    ap.add_argument("--run-status", type=int, default=0)
    ap.add_argument("--title", default="donut soak")
    ap.add_argument("--log", default=None)
    a = ap.parse_args()
    out = a.out or os.path.dirname(os.path.abspath(a.csv))
    rows = load(a.csv)
    live = [r for r in rows if r["rss_mb"] is not None]
    rss = [r["rss_mb"] for r in live]
    problems = []
    if a.run_status != 0:
        problems.append("the run itself failed (exit %d)" % a.run_status)
    if len(live) < 3:
        problems.append("only %d samples of a live process" % len(live))
    events = crashes(rows, alive_at_end(a.log))
    for t, what in events:
        problems.append("crash at %ds: %s" % (t, what))
    base, end = window_median(rss, 0.1, 0.2), window_median(rss, 0.9, 1.0)
    growth = (end - base) if base is not None and end is not None else None
    if growth is not None and growth > a.max_growth_mb:
        problems.append("memory grew %.1f MB (cap %.0f MB)" % (growth, a.max_growth_mb))
    span = (live[-1]["t"] - live[0]["t"]) if len(live) > 1 else 0
    ct = [r["cpu_time"] for r in live if r["cpu_time"] is not None]
    mean_cpu = (100 * (ct[-1] - ct[0]) / span) if len(ct) > 1 and span > 0 else None
    wake = [r["idlew"] for r in live if r["idlew"] is not None]
    thr = [r["threads"] for r in live if r["threads"] is not None]

    fmt = lambda v, f="%.1f": "-" if v is None else f % v
    lines = [
        "# %s" % a.title, "",
        "**%s**" % ("PASS" if not problems else "FAIL: " + "; ".join(problems)), "",
        "| Metric | Value |", "|---|---|",
        "| Samples (live) | %d of %d |" % (len(live), len(rows)),
        "| Span | %s s |" % fmt(span, "%.0f"),
        "| RSS start / warm (10-20 %%) / end (last 10 %%) | %s / %s / %s MB |" % (fmt(rss[0] if rss else None), fmt(base), fmt(end)),
        "| RSS max | %s MB |" % fmt(max(rss) if rss else None),
        "| Growth (end - warm) | %s MB (cap %.0f) |" % (fmt(growth), a.max_growth_mb),
        "| Mean CPU (cpu time / wall) | %s %% |" % fmt(mean_cpu),
        "| Idle wakeups/s median / max | %s / %s |" % (fmt(statistics.median(wake) if wake else None, "%.0f"), fmt(max(wake) if wake else None, "%.0f")),
        "| Threads start / end | %s / %s |" % (fmt(thr[0] if thr else None, "%.0f"), fmt(thr[-1] if thr else None, "%.0f")),
        "| Crashes / restarts | %d |" % len(events),
        "", "![memory](memory.svg)", "",
        "Raw samples: `samples.csv`%s." % (", run output: `%s`" % os.path.basename(a.log) if a.log else ""),
    ]
    if a.log and os.path.exists(a.log):
        with open(a.log, errors="replace") as f:
            tail = f.read().splitlines()[-15:]
        lines += ["", "Run output (tail):", "", "```"] + tail + ["```"]
    with open(os.path.join(out, "report.md"), "w") as f:
        f.write("\n".join(lines) + "\n")
    svg(rows, os.path.join(out, "memory.svg"), a.title)
    print("\n".join(lines[:15]))
    print("report: %s" % os.path.join(out, "report.md"))
    sys.exit(1 if problems else 0)


if __name__ == "__main__":
    main()
