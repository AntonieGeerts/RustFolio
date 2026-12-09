#!/usr/bin/env python3
"""report.py — render results/<ts>/results.json into SUMMARY.md + SVG charts, and update README.md.

    report.py results/<ts> [--no-readme]

Charts are plain SVG written by this script (no matplotlib dependency: deterministic output, diffable).
"Speedup" everywhere = how many times faster RustFolio is than PHP WordPress for that metric
(> 1: RustFolio faster, < 1: RustFolio slower).
"""
from __future__ import annotations

import argparse
import json
import re
import sys
from html import escape
from pathlib import Path

BENCH = Path(__file__).resolve().parent.parent
README = BENCH / "README.md"
BEGIN, END = "<!-- RESULTS:BEGIN -->", "<!-- RESULTS:END -->"
PHP_COLOR, RS_COLOR = "#4f6bed", "#d9622b"


def fmt(v, nd=1, suffix=""):
    if v is None:
        return "–"
    if isinstance(v, float) and abs(v) >= 1000:
        return f"{v:,.0f}{suffix}"
    return f"{v:.{nd}f}{suffix}"


def speed(php, rs, higher_is_better=True):
    if not php or not rs:
        return "–"
    x = (rs / php) if higher_is_better else (php / rs)
    return f"{x:.2f}×"


def noisy(*rows) -> str:
    return " †" if any(r and r.get("noisy_reps") for r in rows) else ""


def rows_by(agg):
    d = {}
    for r in agg:
        d[(r["endpoint"], r["side"], r["concurrency"])] = r
    return d


def endpoints(agg):
    seen = []
    for r in agg:
        if r["endpoint"] not in seen:
            seen.append(r["endpoint"])
    return seen


def concs(agg):
    return sorted({r["concurrency"] for r in agg})


# ------------------------------------------------------------------------------------------------ SVG
def bar_chart(path: Path, title: str, labels: list[str], php: list, rs: list, unit: str, log_note: str = "") -> None:
    """Horizontal grouped bar chart (PHP vs RustFolio) as plain SVG."""
    row_h, bar_h, left, right, top = 34, 12, 190, 90, 56
    width = 860
    height = top + row_h * len(labels) + 40
    vmax = max([v for v in php + rs if v] or [1])
    scale = (width - left - right) / vmax
    o = [f'<svg xmlns="http://www.w3.org/2000/svg" width="{width}" height="{height}" viewBox="0 0 {width} {height}" '
         f'font-family="Helvetica, Arial, sans-serif" font-size="12">',
         f'<rect width="{width}" height="{height}" fill="#ffffff"/>',
         f'<text x="{left}" y="22" font-size="15" font-weight="bold" fill="#222">{escape(title)}</text>',
         f'<rect x="{left}" y="32" width="12" height="12" fill="{PHP_COLOR}"/><text x="{left + 18}" y="42" fill="#333">PHP WordPress</text>',
         f'<rect x="{left + 130}" y="32" width="12" height="12" fill="{RS_COLOR}"/><text x="{left + 148}" y="42" fill="#333">RustFolio</text>']
    if log_note:
        o.append(f'<text x="{width - 10}" y="42" text-anchor="end" fill="#777">{escape(log_note)}</text>')
    for i, lab in enumerate(labels):
        y = top + i * row_h
        o.append(f'<text x="{left - 8}" y="{y + bar_h + 4}" text-anchor="end" fill="#222">{escape(lab)}</text>')
        for j, (v, col) in enumerate(((php[i], PHP_COLOR), (rs[i], RS_COLOR))):
            yy = y + j * (bar_h + 2)
            w = (v or 0) * scale
            o.append(f'<rect x="{left}" y="{yy}" width="{w:.1f}" height="{bar_h}" fill="{col}"/>')
            o.append(f'<text x="{left + w + 4:.1f}" y="{yy + bar_h - 2}" fill="#333">{escape(fmt(v, 1))} {escape(unit)}</text>')
    o.append(f'<line x1="{left}" y1="{top - 4}" x2="{left}" y2="{height - 30}" stroke="#999"/>')
    o.append("</svg>")
    path.write_text("\n".join(o) + "\n")


def speedup_chart(path: Path, title: str, labels: list[str], ratios: list) -> None:
    """RustFolio/PHP ratio per endpoint on a log2 axis centred on 1x (right = RustFolio faster)."""
    import math
    row_h, left, top, width = 26, 190, 50, 860
    height = top + row_h * len(labels) + 40
    span = max([abs(math.log2(r)) for r in ratios if r] + [1.0])
    span = math.ceil(span)
    mid = left + (width - left - 40) / 2
    half = (width - left - 40) / 2
    xo = lambda r: mid + math.log2(r) / span * half  # noqa: E731
    o = [f'<svg xmlns="http://www.w3.org/2000/svg" width="{width}" height="{height}" viewBox="0 0 {width} {height}" '
         f'font-family="Helvetica, Arial, sans-serif" font-size="12">',
         f'<rect width="{width}" height="{height}" fill="#ffffff"/>',
         f'<text x="{left}" y="22" font-size="15" font-weight="bold" fill="#222">{escape(title)}</text>',
         f'<text x="{left}" y="40" fill="#777">left of 1×: PHP faster · right of 1×: RustFolio faster (log scale)</text>']
    for k in range(-span, span + 1):
        x = mid + k / span * half
        o.append(f'<line x1="{x:.1f}" y1="{top - 4}" x2="{x:.1f}" y2="{height - 30}" stroke="{"#444" if k == 0 else "#e3e3e3"}"/>')
        o.append(f'<text x="{x:.1f}" y="{height - 14}" text-anchor="middle" fill="#555">{2 ** k:g}×</text>')
    for i, (lab, r) in enumerate(zip(labels, ratios)):
        y = top + i * row_h
        o.append(f'<text x="{left - 8}" y="{y + 14}" text-anchor="end" fill="#222">{escape(lab)}</text>')
        if not r:
            continue
        x = xo(r)
        x0, w = (mid, x - mid) if r >= 1 else (x, mid - x)
        col = RS_COLOR if r >= 1 else PHP_COLOR
        o.append(f'<rect x="{x0:.1f}" y="{y + 2}" width="{max(w, 1):.1f}" height="16" fill="{col}"/>')
        tx, anchor = (x + 4, "start") if r >= 1 else (x - 4, "end")
        o.append(f'<text x="{tx:.1f}" y="{y + 14}" text-anchor="{anchor}" fill="#333">{r:.2f}×</text>')
    o.append("</svg>")
    path.write_text("\n".join(o) + "\n")


# ------------------------------------------------------------------------------------------- markdown
def render(res: dict, outdir: Path) -> tuple[str, str]:
    meta, sysi, agg = res["meta"], res["system"], res["aggregate"]
    by = rows_by(agg)
    eps = endpoints(agg)
    cs = concs(agg)
    lat_c = cs[0] if cs else 1
    tp = [c for c in cs if c != lat_c]
    cfg = sysi["config"]
    prelim = meta.get("preliminary")
    L = []
    title = "RustFolio vs PHP WordPress 7.1.5 — benchmark results"
    L.append(f"# {title}{' (PRELIMINARY)' if prelim else ''}\n")
    if prelim or meta.get("busy_at_start"):
        L.append("> **Preliminary / noisy run.** "
                 + ("This run validated the harness and is *not* a definitive result. " if prelim else "")
                 + f"The 1-min load average was {meta['loadavg_start'][0]} at the start "
                 f"(threshold {meta['max_load']}{', overridden with --force' if meta.get('forced') else ''}); "
                 f"other processes used a median of {meta.get('foreign_cpu_cores_median')} and up to "
                 f"{meta.get('foreign_cpu_cores_max')} CPU cores during the measurements. Treat the numbers as indicative.\n")
    L.append(f"* Run: {meta['started']} → {meta.get('finished')}{(' — ' + meta['label']) if meta.get('label') else ''}")
    L.append(f"* Machine: {sysi['cpu_model']}, {sysi['cpu_count']} logical CPUs, {sysi['mem_total_gib']} GiB RAM, "
             f"kernel {sysi['kernel']}{' (WSL2)' if sysi.get('wsl') else ''}, {sysi['os']}")
    v = sysi["versions"]
    L.append(f"* Software: {v['php_fpm']}; {v['apache']}; MySQL {v['mysql']}; {v['rustc']}; {v['oha']}")
    rf = sysi["rustfolio"]
    L.append(f"* RustFolio binary: sha256 `{rf['sha256_16']}…`, built {rf['mtime']}"
             f"{', git ' + rf['git_rev'] if rf.get('git_rev') else ''}")
    ps = sysi["php_stack"]
    oc = meta.get("opcache_after_measurements") or {}
    L.append(f"* PHP stack: Apache mpm_{ps['apache_mpm']} → mod_proxy_fcgi → php-fpm pm=static × {ps['fpm_workers']}; "
             f"OPcache {'on' if oc.get('opcache_enabled') else '?'} (hit rate {oc.get('hit_rate')}%, "
             f"validate_timestamps={ps['opcache_validate_timestamps']}), JIT {ps['jit']}; access log {ps['apache_access_log']}")
    L.append(f"* Object cache: {sysi['object_cache']}")
    fx = sysi["fixtures"]["counts"]
    L.append(f"* Data: identical DB on both sides (sha `{sysi.get('db_sha256_16')}`): {fx['posts']} published posts, "
             f"{fx['pages']} pages, {fx['comments']} comments, {fx['terms']} terms, {fx['users']} users")
    L.append(f"* Load: oha, {cfg['BENCH_DURATION']} s per measurement after {cfg['BENCH_WARMUP']} s warm-up, "
             f"median of {cfg['BENCH_REPS']} repetitions (sides alternated), oha threads {cfg['BENCH_OHA_THREADS']}, "
             f"keep-alive, no compression")
    L.append("* **Speedup** = how many times faster RustFolio is (> 1 faster, < 1 slower).\n")

    # correctness
    L.append("## Correctness gate\n")
    L.append("| endpoint | request | PHP status / bytes | RustFolio status / bytes | Δ size | identical | SQL/req PHP | SQL/req RF | DB cmds/req PHP | DB cmds/req RF | decision |")
    L.append("|---|---|---|---|---:|:---:|---:|---:|---:|---:|---|")
    for c in res["correctness"]:
        p, r = c.get("php") or {}, c.get("rs") or {}
        req = f"`{c['method']} {c['path']}`" + (" (admin)" if c["auth"] else "")
        dec = c["decision"] + (f": {c['reason']}" if c.get("reason") else "")
        if c.get("size_flag"):
            dec += " — **size differs**"
        L.append(f"| {c['name']} | {req} | {p.get('status', '–')} / {p.get('bytes', '–')} | {r.get('status', '–')} / "
                 f"{r.get('bytes', '–')} | {format(c['size_delta'], '+.1%') if 'size_delta' in c else '–'} | "
                 f"{'yes' if c.get('identical_body') else ('no' if 'identical_body' in c else '–')} | "
                 f"{fmt(p.get('sql_per_req'))} | {fmt(r.get('sql_per_req'))} | {fmt(p.get('db_cmds_per_req'))} | "
                 f"{fmt(r.get('db_cmds_per_req'))} | {dec} |")
    L.append("\n\"identical\" compares bodies after replacing the port; admin pages differ by nonces, so \"no\" with "
             "Δ size 0 is expected there. SQL/req = queries per request (text statements + prepared-statement executions); "
             "DB cmds/req = all client commands = round trips to MySQL (adds pings, prepares, closes …). From "
             "performance_schema, each side connects as its own MySQL user; mean of 3 requests after the first.\n")

    # latency
    L.append(f"## Latency at concurrency {lat_c} (ms)\n")
    L.append("| endpoint | PHP p50 | PHP p90 | PHP p99 | PHP mean | RF p50 | RF p90 | RF p99 | RF mean | speedup (p50) |")
    L.append("|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|")
    for e in eps:
        p, r = by.get((e, "php", lat_c)), by.get((e, "rs", lat_c))
        if not p or not r:
            continue
        L.append(f"| {e}{noisy(p, r)} | {fmt(p['p50_ms'], 2)} | {fmt(p['p90_ms'], 2)} | {fmt(p['p99_ms'], 2)} | {fmt(p['mean_ms'], 2)} | "
                 f"{fmt(r['p50_ms'], 2)} | {fmt(r['p90_ms'], 2)} | {fmt(r['p99_ms'], 2)} | {fmt(r['mean_ms'], 2)} | "
                 f"{speed(p['p50_ms'], r['p50_ms'], False)} |")

    # throughput
    for c in tp:
        L.append(f"\n## Throughput at concurrency {c}\n")
        L.append("| endpoint | PHP req/s | RF req/s | speedup | PHP p99 ms | RF p99 ms | PHP err | RF err | PHP req/s range | RF req/s range |")
        L.append("|---|---:|---:|---:|---:|---:|---:|---:|---|---|")
        for e in eps:
            p, r = by.get((e, "php", c)), by.get((e, "rs", c))
            if not p or not r:
                continue
            L.append(f"| {e}{noisy(p, r)} | {fmt(p['rps'])} | {fmt(r['rps'])} | {speed(p['rps'], r['rps'])} | {fmt(p['p99_ms'], 1)} | "
                     f"{fmt(r['p99_ms'], 1)} | {fmt((p['error_rate'] or 0) * 100, 2, '%')} | {fmt((r['error_rate'] or 0) * 100, 2, '%')} | "
                     f"{fmt(p['rps_min'])}–{fmt(p['rps_max'])} | {fmt(r['rps_min'])}–{fmt(r['rps_max'])} |")

    # resources
    rc = tp[-1] if tp else lat_c
    mid = tp[len(tp) // 2] if tp else lat_c
    L.append(f"\n## Resources\n")
    L.append(f"CPU time is measured from `/proc/<pid>/stat` of every process of the stack (Apache + php-fpm master and "
             f"workers, or the RustFolio process) and of `mysqld`, divided by successful requests, at concurrency {mid}; "
             f"SQL/req counts the statements each side sent (performance_schema, per-side MySQL user). "
             f"Memory is the peak sum over the stack's processes during the concurrency-{rc} run: RSS double-counts "
             f"pages shared between php-fpm workers / Apache children (OPcache SHM, libraries), PSS divides them among "
             f"sharers and is the fairer number.\n")
    L.append(f"| endpoint | PHP CPU ms/req | RF CPU ms/req | CPU speedup | PHP mysqld ms/req | RF mysqld ms/req | "
             f"PHP SQL/req | RF SQL/req | PHP peak PSS MiB | RF peak PSS MiB | PHP peak RSS MiB | RF peak RSS MiB |")
    L.append("|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|")
    for e in eps:
        p, r = by.get((e, "php", mid)), by.get((e, "rs", mid))
        p2, r2 = by.get((e, "php", rc)), by.get((e, "rs", rc))
        if not p or not r:
            continue
        L.append(f"| {e}{noisy(p, r)} | {fmt(p['cpu_ms_per_req'], 2)} | {fmt(r['cpu_ms_per_req'], 2)} | "
                 f"{speed(p['cpu_ms_per_req'], r['cpu_ms_per_req'], False)} | {fmt(p['db_cpu_ms_per_req'], 2)} | "
                 f"{fmt(r['db_cpu_ms_per_req'], 2)} | {fmt(p.get('sql_per_req'))} | {fmt(r.get('sql_per_req'))} | "
                 f"{fmt(p2 and p2['peak_pss_mib'])} | {fmt(r2 and r2['peak_pss_mib'])} | "
                 f"{fmt(p2 and p2['peak_rss_mib'])} | {fmt(r2 and r2['peak_rss_mib'])} |")

    cold = res.get("coldstart")
    if cold:
        m = cold["median"]
        L.append(f"\n## Cold start (median of {len(cold['runs']['php'])})\n")
        L.append(f"Process launch → first HTTP 200 for `GET {cold['path']}` (PHP: php-fpm + Apache start, empty OPcache; "
                 f"RustFolio: process start incl. boot). Idle memory measured right after.\n")
        if cold.get("note"):
            L.append(f"> Note: {cold['note']}.\n")
        L.append("| | PHP WordPress | RustFolio | speedup |")
        L.append("|---|---:|---:|---:|")
        L.append(f"| first 200 (ms) | {fmt(m['php']['first_200_ms'])} | {fmt(m['rs']['first_200_ms'])} | "
                 f"{speed(m['php']['first_200_ms'], m['rs']['first_200_ms'], False)} |")
        L.append(f"| 2nd request (ms) | {fmt(m['php']['second_request_ms'], 2)} | {fmt(m['rs']['second_request_ms'], 2)} | "
                 f"{speed(m['php']['second_request_ms'], m['rs']['second_request_ms'], False)} |")
        L.append(f"| idle PSS (MiB) | {fmt(m['php']['idle_pss_mib'])} | {fmt(m['rs']['idle_pss_mib'])} | |")
        L.append(f"| idle RSS (MiB) | {fmt(m['php']['idle_rss_mib'])} | {fmt(m['rs']['idle_rss_mib'])} | |")

    L.append("\n## Noise\n")
    L.append(f"* Load average at start {meta['loadavg_start']}, at end {meta.get('loadavg_end')} "
             f"(the end value includes the benchmark's own load).")
    L.append(f"* CPU used by other processes during measurements (system busy − stack − mysqld − oha − harness): "
             f"median {meta.get('foreign_cpu_cores_median')} cores, max {meta.get('foreign_cpu_cores_max')} cores. "
             f"Per-measurement values are in `raw/*.json` (`foreign_cpu_cores`).")
    if meta.get("measurements"):
        L.append(f"* {meta.get('noisy_measurements')} of {meta['measurements']} measurements had other processes using more "
                 f"than {meta.get('max_foreign_cores')} cores or MySQL refused connections (marked † in the tables: at least "
                 f"one repetition of that row was noisy). The harness waited {meta.get('quiet_wait_total_s')} s in total for "
                 f"the machine to become quiet.")
        L.append(f"* MySQL connections refused server-wide (max_connections reached; the server is shared) during "
                 f"measurements: {meta.get('mysql_refused_connections')}. Errors caused by this show up as HTTP 500 "
                 f"(\"Error establishing a database connection\") in the error-rate columns.")
    else:
        L.append("* († markers are not available for this run: it predates the per-measurement noise flag.)")

    # charts (the static-file baseline is left out of the absolute charts: it is ~100x faster than any page)
    groups = {r["endpoint"]: r.get("group") for r in agg}
    dyn = [e for e in eps if groups.get(e) != "static"]
    if dyn:
        L.append("\n## Charts\n")
        if tp:
            c = tp[len(tp) // 2]
            bar_chart(outdir / "throughput.svg", f"Throughput at concurrency {c} (req/s, higher is better)", dyn,
                      [by.get((e, "php", c), {}).get("rps") for e in dyn],
                      [by.get((e, "rs", c), {}).get("rps") for e in dyn], "req/s")
            speedup_chart(outdir / "speedup.svg", f"RustFolio throughput relative to PHP WordPress, concurrency {c}", eps,
                          [(by.get((e, "rs", c), {}).get("rps") or 0) / by[(e, "php", c)]["rps"]
                           if by.get((e, "php", c), {}).get("rps") else None for e in eps])
            L.append("![speedup](speedup.svg)\n")
            L.append("![throughput](throughput.svg)\n")
        bar_chart(outdir / "latency.svg", f"Median latency at concurrency {lat_c} (ms, lower is better)", dyn,
                  [by.get((e, "php", lat_c), {}).get("p50_ms") for e in dyn],
                  [by.get((e, "rs", lat_c), {}).get("p50_ms") for e in dyn], "ms")
        L.append("![latency](latency.svg)")
    L.append("\nRaw data: `results.json` (medians), `raw/*.json` (every oha run incl. its full JSON output), "
             "`correctness.json`, `coldstart.json`, `system.json`.")
    summary = "\n".join(L) + "\n"

    # README block
    rel = outdir.relative_to(BENCH) if outdir.is_relative_to(BENCH) else outdir
    mid_c = tp[len(tp) // 2] if tp else lat_c
    R = [BEGIN,
         f"### Latest results{' — PRELIMINARY (noisy machine, harness validation only)' if prelim else ''}\n",
         f"Run `{rel.name}` ({meta['started'][:10]}), {sysi['cpu_count']} CPUs / {sysi['mem_total_gib']} GiB, "
         f"kernel {sysi['kernel']}; load average at start {meta['loadavg_start'][0]}, other processes used a median of "
         f"{meta.get('foreign_cpu_cores_median')} cores. Full report: [`{rel}/SUMMARY.md`]({rel}/SUMMARY.md).\n",
         f"| endpoint | p50 ms @c{lat_c} PHP | p50 ms @c{lat_c} RF | speedup | req/s @c{mid_c} PHP | req/s @c{mid_c} RF | speedup | "
         f"CPU ms/req PHP | CPU ms/req RF |",
         "|---|---:|---:|---:|---:|---:|---:|---:|---:|"]
    for e in eps:
        p1, r1 = by.get((e, "php", lat_c)), by.get((e, "rs", lat_c))
        p2, r2 = by.get((e, "php", mid_c)), by.get((e, "rs", mid_c))
        if not (p1 and r1 and p2 and r2):
            continue
        R.append(f"| {e}{noisy(p1, r1, p2, r2)} | {fmt(p1['p50_ms'], 2)} | {fmt(r1['p50_ms'], 2)} | {speed(p1['p50_ms'], r1['p50_ms'], False)} | "
                 f"{fmt(p2['rps'])} | {fmt(r2['rps'])} | {speed(p2['rps'], r2['rps'])} | {fmt(p2['cpu_ms_per_req'], 2)} | "
                 f"{fmt(r2['cpu_ms_per_req'], 2)} |")
    if cold:
        m = cold["median"]
        R.append(f"\nCold start to first 200: PHP {fmt(m['php']['first_200_ms'])} ms, RustFolio {fmt(m['rs']['first_200_ms'])} ms. "
                 f"Idle memory (PSS): PHP {fmt(m['php']['idle_pss_mib'])} MiB, RustFolio {fmt(m['rs']['idle_pss_mib'])} MiB.")
    skipped = [c["name"] for c in res["correctness"] if c["decision"] != "measured"]
    flagged = [c["name"] for c in res["correctness"] if c.get("size_flag")]
    if skipped:
        R.append(f"\nNot measured (see SUMMARY): {', '.join(skipped)}.")
    if flagged:
        R.append(f"\nResponse size differs by more than the tolerance (not like-for-like yet): {', '.join(flagged)}.")
    if any(noisy(r) for r in agg):
        R.append("\n† at least one repetition was measured while other processes used more than "
                 f"{meta.get('max_foreign_cores', '?')} CPU cores, or while the shared MySQL server refused connections.")
    R.append(END)
    return summary, "\n".join(R)


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("outdir")
    ap.add_argument("--no-readme", action="store_true")
    a = ap.parse_args()
    outdir = Path(a.outdir).resolve()
    res = json.loads((outdir / "results.json").read_text())
    summary, block = render(res, outdir)
    (outdir / "SUMMARY.md").write_text(summary)
    print(f"wrote {outdir / 'SUMMARY.md'}", file=sys.stderr)
    if not a.no_readme and README.exists():
        text = README.read_text()
        if BEGIN in text and END in text:
            text = re.sub(re.escape(BEGIN) + ".*?" + re.escape(END), lambda _: block, text, flags=re.S)
            README.write_text(text)
            print(f"updated results table in {README}", file=sys.stderr)
        else:
            print(f"{README} has no {BEGIN} … {END} markers; not updated", file=sys.stderr)
    return 0


if __name__ == "__main__":
    sys.exit(main())
