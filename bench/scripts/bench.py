#!/usr/bin/env python3
"""bench.py — RustFolio vs PHP WordPress benchmark orchestrator (Python 3.11+ stdlib only).

Normally started through scripts/run.sh, which resets the databases and (re)starts both stacks.

Phases (all results under results/<timestamp>/):
  1. system.json       machine / software versions / configuration, captured automatically
  2. login             admin/admin through wp-login.php once per side; cookies reused
  3. correctness.json  every endpoint once per side: status, size, content type; exclusion decisions
  4. raw/*.json        oha runs: latency at concurrency 1 + throughput at BENCH_THROUGHPUT_CONC,
                       BENCH_REPS repetitions, sides alternated (ABBA) per repetition, warm-up before
                       each measurement; /proc sampling of the stack's processes (RSS, PSS, CPU) and of
                       mysqld (CPU); CPU used by *other* processes on the machine (noise indicator)
  5. coldstart.json    process start -> first HTTP 200, BENCH_COLD_START_REPS times per side
  6. results.json      medians per (endpoint, side, concurrency) — input of report.py
"""
from __future__ import annotations

import argparse
import hashlib
import http.client
import json
import os
import platform
import re
import shutil
import socket
import statistics
import subprocess
import sys
import threading
import time
import tomllib
import urllib.parse
from pathlib import Path

BENCH = Path(__file__).resolve().parent.parent
RUN = BENCH / ".run"
STACK = BENCH / "scripts" / "stack.sh"
CLK_TCK = os.sysconf("SC_CLK_TCK")
SIDES = ("php", "rs")
SIDE_NAMES = {"php": "PHP WordPress 7.1.5 (Apache + php-fpm + OPcache)", "rs": "RustFolio (release)"}


# --------------------------------------------------------------------------------------------- config
def load_env() -> dict[str, str]:
    """bench.env values, overridden by the process environment (same rule as scripts/common.sh)."""
    cfg: dict[str, str] = {}
    for line in (BENCH / "bench.env").read_text().splitlines():
        line = line.split("#", 1)[0]
        m = re.match(r"^\s*([A-Z_][A-Z0-9_]*)=(.*)$", line)
        if m:
            cfg[m.group(1)] = m.group(2).strip().strip('"')
    for k in list(cfg):
        if k in os.environ:
            cfg[k] = os.environ[k]
    cfg["BENCH_FPM_WORKERS"] = cfg.get("BENCH_FPM_WORKERS") or str(os.cpu_count())
    cfg["BENCH_RS_BIN"] = cfg.get("BENCH_RS_BIN") or f"{cfg['BENCH_CARGO_TARGET_DIR']}/release/rustfolio"
    return cfg


def log(msg: str) -> None:
    print(f"[{time.strftime('%H:%M:%S')}] {msg}", file=sys.stderr, flush=True)


def sh(cmd: list[str] | str, check: bool = False, **kw) -> str:
    """Run a command and return stdout+stderr (never raises unless check)."""
    try:
        r = subprocess.run(cmd, shell=isinstance(cmd, str), capture_output=True, text=True, timeout=120, **kw)
    except (OSError, subprocess.TimeoutExpired) as e:
        if check:
            raise
        return f"<error: {e}>"
    if check and r.returncode != 0:
        raise RuntimeError(f"{cmd}: exit {r.returncode}: {r.stderr}")
    return (r.stdout + r.stderr).strip()


def loadavg() -> list[float]:
    return [float(x) for x in Path("/proc/loadavg").read_text().split()[:3]]


# ------------------------------------------------------------------------------------- system capture
def capture_system(cfg: dict[str, str], oha: str) -> dict:
    cpuinfo = Path("/proc/cpuinfo").read_text()
    model = re.search(r"model name\s*:\s*(.*)", cpuinfo)
    mem_kb = int(re.search(r"MemTotal:\s*(\d+)", Path("/proc/meminfo").read_text()).group(1))
    osr = dict(re.findall(r'^(\w+)="?([^"\n]*)"?$', Path("/etc/os-release").read_text(), re.M))
    mysql = ["mysql", f"-h{cfg['BENCH_MYSQL_HOST']}", f"-P{cfg['BENCH_MYSQL_PORT']}", "-uroot", "-N", "-B", "-e"]
    rs_bin = Path(cfg["BENCH_RS_BIN"])
    rs_sha = hashlib.sha256(rs_bin.read_bytes()).hexdigest()[:16] if rs_bin.exists() else None
    git = sh(["git", "-C", str(BENCH.parent), "rev-parse", "--short", "HEAD"])
    return {
        "hostname_hash": hashlib.sha256(platform.node().encode()).hexdigest()[:8],
        "cpu_model": model.group(1).strip() if model else platform.processor(),
        "cpu_count": os.cpu_count(),
        "mem_total_gib": round(mem_kb / 1024 / 1024, 1),
        "kernel": platform.release(),
        "wsl": "microsoft" in platform.release().lower(),
        "os": osr.get("PRETTY_NAME", ""),
        "cpu_governor": sh("cat /sys/devices/system/cpu/cpu0/cpufreq/scaling_governor 2>/dev/null || echo n/a"),
        "versions": {
            "php_fpm": sh(["/usr/sbin/php-fpm8.3", "-v"]).splitlines()[0],
            "apache": sh(["/usr/sbin/apache2", "-v"]).splitlines()[0],
            "mysql": sh(mysql + ["SELECT VERSION()"]),
            "rustc": sh(f"bash -c 'source ~/.cargo/env && rustc -V'"),
            "cargo": sh(f"bash -c 'source ~/.cargo/env && cargo -V'"),
            "oha": sh([oha, "--version"]),
            "python": platform.python_version(),
            "wordpress": "7.1.5",
        },
        "mysql_settings": dict(
            line.split("\t", 1)
            for line in sh(mysql + ["SHOW VARIABLES WHERE Variable_name IN ('innodb_buffer_pool_size',"
                                    "'max_connections','innodb_flush_log_at_trx_commit','thread_cache_size')"]).splitlines()
            if "\t" in line
        ),
        "rustfolio": {
            "binary": str(rs_bin),
            "sha256_16": rs_sha,
            "mtime": time.strftime("%Y-%m-%dT%H:%M:%S", time.localtime(rs_bin.stat().st_mtime)) if rs_bin.exists() else None,
            "profile": "release (workspace [profile.release] defaults)",
            "git_rev": git if re.fullmatch(r"[0-9a-f]{4,40}", git or "") else None,
        },
        "php_stack": {
            "fpm_pm": "static",
            "fpm_workers": int(cfg["BENCH_FPM_WORKERS"]),
            "opcache_validate_timestamps": cfg["BENCH_OPCACHE_VALIDATE"],
            "jit": cfg["BENCH_PHP_JIT"],
            "apache_mpm": "event",
            "apache_access_log": cfg["BENCH_APACHE_ACCESS_LOG"],
        },
        "object_cache": "none on either side (no persistent object cache; WordPress' per-request cache only)",
        "db_sha256_16": (RUN / "db.sha256").read_text().strip() if (RUN / "db.sha256").exists() else None,
        "fixtures": json.loads((RUN / "fixtures.json").read_text()),
        "config": {k: v for k, v in cfg.items() if k.startswith("BENCH_")},
    }


# ----------------------------------------------------------------------------------------- HTTP helpers
def request(port: int, method: str, path: str, body: bytes | None = None, headers: dict | None = None,
            timeout: float = 30) -> tuple[int, dict[str, list[str]], bytes, float]:
    """One HTTP/1.1 request (no redirects followed). Returns status, headers (lower-case, multi), body, seconds."""
    t0 = time.perf_counter()
    c = http.client.HTTPConnection("127.0.0.1", port, timeout=timeout)
    h = {"Host": f"127.0.0.1:{port}", "User-Agent": "rustfolio-bench"}
    h.update(headers or {})
    c.request(method, path, body=body, headers=h)
    r = c.getresponse()
    data = r.read()
    hdrs: dict[str, list[str]] = {}
    for k, v in r.getheaders():
        hdrs.setdefault(k.lower(), []).append(v)
    c.close()
    return r.status, hdrs, data, time.perf_counter() - t0


def login(port: int) -> str:
    """Log in as admin/admin through wp-login.php; returns a Cookie header value."""
    body = urllib.parse.urlencode({
        "log": "admin", "pwd": "admin", "wp-submit": "Log In", "testcookie": "1",
        "redirect_to": f"http://127.0.0.1:{port}/wp-admin/",
    }).encode()
    st, h, _, _ = request(port, "POST", "/wp-login.php", body, {
        "Content-Type": "application/x-www-form-urlencoded", "Cookie": "wordpress_test_cookie=WP%20Cookie%20check"})
    cookies = {}
    for sc in h.get("set-cookie", []):
        name, _, rest = sc.partition("=")
        val = rest.split(";", 1)[0]
        if val and val != "deleted" and "expires=Thu, 01-Jan-1970" not in sc:
            cookies[name.strip()] = val
    if st != 302 or not any(n.startswith("wordpress_logged_in_") for n in cookies):
        raise RuntimeError(f"login on :{port} failed (status {st}, cookies {list(cookies)})")
    cookies["wordpress_test_cookie"] = "WP%20Cookie%20check"
    return "; ".join(f"{k}={v}" for k, v in cookies.items())


# ------------------------------------------------------------------------------------------- endpoints
def load_endpoints(fixtures: dict) -> tuple[list[dict], dict]:
    spec = tomllib.loads((BENCH / "endpoints.toml").read_text())
    eps = []
    for e in spec["endpoint"]:
        e = dict(e)
        e.setdefault("method", "GET")
        e.setdefault("auth", False)
        e.setdefault("enabled", True)
        e.setdefault("group", "misc")
        e["path"] = re.sub(r"\{(\w+)\}", lambda m: str(fixtures[m.group(1)]), e["path"])
        eps.append(e)
    return eps, {"placeholder_marker": spec.get("placeholder_marker", ""), "size_tolerance": spec.get("size_tolerance", 0.05)}


def normalize(body: bytes, port: int) -> bytes:
    return body.replace(str(port).encode(), b"PORT")


def check_correctness(cfg: dict, eps: list[dict], meta: dict, ports: dict, cookies: dict, bodies_dir: Path,
                      db_users: dict) -> list[dict]:
    bodies_dir.mkdir(parents=True, exist_ok=True)
    out = []
    for e in eps:
        rec = {"name": e["name"], "group": e["group"], "method": e["method"], "path": e["path"],
               "auth": e["auth"], "note": e.get("note", "")}
        if not e["enabled"]:
            rec.update(decision="disabled", reason="enabled = false in endpoints.toml")
            out.append(rec)
            continue
        for side in SIDES:
            hdr = {"Cookie": cookies[side]} if e["auth"] else {}
            if e.get("content_type"):
                hdr["Content-Type"] = e["content_type"]
            body = e.get("body", "").encode() if e["method"] == "POST" else None
            try:
                st, h, data, secs = request(ports[side], e["method"], e["path"], body, hdr)
            except OSError as ex:
                rec[side] = {"error": str(ex)}
                continue
            (bodies_dir / f"{e['name']}.{side}").write_bytes(data)
            q0 = sql_stats(cfg, db_users[side])
            for _ in range(3):
                request(ports[side], e["method"], e["path"], body, hdr)
            q1 = sql_stats(cfg, db_users[side])
            rec[side] = {
                "sql_per_req": round((q1[0] - q0[0]) / 3, 1) if q0 and q1 else None,
                "db_cmds_per_req": round((q1[1] - q0[1]) / 3, 1) if q0 and q1 else None,
                "sql_ms_per_req": round((q1[2] - q0[2]) / 3, 2) if q0 and q1 else None,
                "status": st, "bytes": len(data), "content_type": (h.get("content-type") or [""])[0],
                "first_request_ms": round(secs * 1000, 2),
                "sha256_16": hashlib.sha256(normalize(data, ports[side])).hexdigest()[:16],
                "placeholder": bool(meta["placeholder_marker"]) and meta["placeholder_marker"].encode() in data,
            }
        p, r = rec.get("php", {}), rec.get("rs", {})
        if "error" in p or "error" in r:
            rec.update(decision="excluded", reason="request error")
        elif r["placeholder"]:
            rec.update(decision="skipped", reason="not implemented in RustFolio yet (placeholder page)")
        elif p["status"] != r["status"]:
            rec.update(decision="excluded", reason=f"status mismatch (PHP {p['status']}, RustFolio {r['status']})")
        elif p["status"] >= 500:
            rec.update(decision="excluded", reason=f"server error on both sides ({p['status']})")
        else:
            rec["decision"] = "measured"
            rec["identical_body"] = p["sha256_16"] == r["sha256_16"]
            rec["size_delta"] = round((r["bytes"] - p["bytes"]) / max(p["bytes"], 1), 4)
            rec["size_flag"] = abs(rec["size_delta"]) > meta["size_tolerance"]
            rec["expected_status"] = p["status"]
        out.append(rec)
        log(f"check {e['name']:<24} php {p.get('status')}/{p.get('bytes')}B/{p.get('sql_per_req')}q/{p.get('db_cmds_per_req')}cmd  "
            f"rs {r.get('status')}/{r.get('bytes')}B/{r.get('sql_per_req')}q/{r.get('db_cmds_per_req')}cmd"
            f"  -> {rec['decision']}{' (' + rec.get('reason', '') + ')' if rec.get('reason') else ''}"
            f"{'  SIZE ' + format(rec['size_delta'], '+.1%') if rec.get('size_flag') else ''}")
    return out


# -------------------------------------------------------------------------------------- /proc sampling
ROOT_PIDFILES = {"php": [RUN / "php-fpm" / "launch.pid", RUN / "apache" / "httpd.pid"], "rs": [RUN / "rs.pid"]}


def _tree(pid: int) -> list[int]:
    out = [pid]
    try:
        for t in Path(f"/proc/{pid}/task").iterdir():
            for c in (t / "children").read_text().split():
                out += _tree(int(c))
    except OSError:
        pass
    return out


def stack_pids(side: str) -> list[int]:
    """The stack's processes: roots from the pid files written by stack.sh, plus all descendants."""
    pids: list[int] = []
    for f in ROOT_PIDFILES[side]:
        try:
            root = int(f.read_text().strip())
        except (OSError, ValueError):
            continue
        if Path(f"/proc/{root}").exists():
            pids += _tree(root)
    return pids


def proc_cpu_ticks(pid: int) -> tuple[int, int] | None:
    """(utime+stime, cutime+cstime) in clock ticks."""
    try:
        f = Path(f"/proc/{pid}/stat").read_text().rsplit(")", 1)[1].split()
        return int(f[11]) + int(f[12]), int(f[13]) + int(f[14])
    except (OSError, IndexError):
        return None


def proc_mem_kb(pid: int) -> tuple[int, int]:
    """(RSS, PSS) in KiB; PSS from smaps_rollup (shared pages divided among sharers)."""
    rss = pss = 0
    try:
        for line in Path(f"/proc/{pid}/smaps_rollup").read_text().splitlines():
            if line.startswith("Rss:"):
                rss = int(line.split()[1])
            elif line.startswith("Pss:"):
                pss = int(line.split()[1])
    except OSError:
        pass
    return rss, pss


def system_busy_ticks() -> tuple[int, int]:
    """(busy, total) jiffies summed over all CPUs from /proc/stat."""
    f = [int(x) for x in Path("/proc/stat").read_text().splitlines()[0].split()[1:]]
    idle = f[3] + f[4]
    total = sum(f[:8])
    return total - idle, total


class Sampler:
    """Samples a stack's process tree (+ mysqld) during a measurement."""

    def __init__(self, side: str, mysqld_pid: int | None, interval: float):
        self.side, self.mysqld_pid, self.interval = side, mysqld_pid, interval
        self.first: dict[int, int] = {}
        self.last: dict[int, int] = {}
        self.roots: dict[int, tuple[int, int]] = {}
        self.peak_rss = self.peak_pss = 0
        self.nproc_max = 0
        self._stop = threading.Event()
        self._thread = threading.Thread(target=self._run, daemon=True)

    def _sample(self, mem: bool) -> None:
        pids = stack_pids(self.side)
        rss = pss = 0
        for pid in pids:
            t = proc_cpu_ticks(pid)
            if t is None:
                continue
            self.first.setdefault(pid, t[0])
            self.last[pid] = t[0]
            self.roots.setdefault(pid, t)
            if mem:
                r, p = proc_mem_kb(pid)
                rss += r
                pss += p
        self.roots_last = {pid: proc_cpu_ticks(pid) for pid in self.roots}
        self.peak_rss, self.peak_pss = max(self.peak_rss, rss), max(self.peak_pss, pss)
        self.nproc_max = max(self.nproc_max, len(pids))

    def _run(self) -> None:
        while not self._stop.wait(self.interval):
            self._sample(True)

    def __enter__(self):
        self.self0 = os.times()
        self.sys0 = system_busy_ticks()
        self.db0 = proc_cpu_ticks(self.mysqld_pid) if self.mysqld_pid else None
        self._sample(True)
        self.t0 = time.perf_counter()
        self._thread.start()
        return self

    def __exit__(self, *exc):
        self._stop.set()
        self._thread.join()
        self.wall = time.perf_counter() - self.t0
        self._sample(False)
        self.sys1 = system_busy_ticks()
        t = os.times()
        self.self_cpu = (t.user - self.self0.user) + (t.system - self.self0.system)  # this harness (sampler)
        self.db1 = proc_cpu_ticks(self.mysqld_pid) if self.mysqld_pid else None

    def result(self, oha_cpu_s: float) -> dict:
        cpu_ticks = sum(self.last[p] - self.first[p] for p in self.last)
        # children reaped during the run (e.g. Apache child processes) are added to their parent's c-times
        for pid, t0 in self.roots.items():
            t1 = self.roots_last.get(pid)
            if t1:
                cpu_ticks += t1[1] - t0[1]
        stack_cpu = cpu_ticks / CLK_TCK
        db_cpu = (self.db1[0] - self.db0[0]) / CLK_TCK if self.db0 and self.db1 else None
        busy = (self.sys1[0] - self.sys0[0]) / CLK_TCK
        foreign = busy - stack_cpu - (db_cpu or 0) - oha_cpu_s - self.self_cpu
        return {
            "wall_s": round(self.wall, 3),
            "stack_cpu_s": round(stack_cpu, 3),
            "db_cpu_s": round(db_cpu, 3) if db_cpu is not None else None,
            "oha_cpu_s": round(oha_cpu_s, 3),
            "harness_cpu_s": round(self.self_cpu, 3),
            "system_busy_cpu_s": round(busy, 3),
            "foreign_cpu_cores": round(max(foreign, 0) / self.wall, 3),
            "peak_rss_mib": round(self.peak_rss / 1024, 1),
            "peak_pss_mib": round(self.peak_pss / 1024, 1),
            "processes": self.nproc_max,
        }


def sql_stats(cfg: dict, user: str) -> tuple[int, int, float] | None:
    """(queries, DB commands, server-side time in ms) so far for MySQL user `user` (each side connects as its own
    user, see scripts/common.sh), from performance_schema. queries = text statements (statement/sql/*) + prepared
    statement executions (statement/com/Execute); commands = every client command except Quit (adds pings,
    prepares, statement closes, resets ... = round trips)."""
    out = sh(["mysql", f"-h{cfg['BENCH_MYSQL_HOST']}", f"-P{cfg['BENCH_MYSQL_PORT']}", "-uroot", "-N", "-B", "-e",
              "SELECT COALESCE(SUM(IF(EVENT_NAME LIKE 'statement/sql/%' OR EVENT_NAME = 'statement/com/Execute', COUNT_STAR, 0)),0), "
              "COALESCE(SUM(IF(EVENT_NAME <> 'statement/com/Quit', COUNT_STAR, 0)),0), COALESCE(SUM(SUM_TIMER_WAIT),0) "
              "FROM performance_schema.events_statements_summary_by_user_by_event_name "
              f"WHERE USER='{user}' AND EVENT_NAME LIKE 'statement/%'"])
    try:
        q, c, ps = out.split()
        return int(q), int(c), int(ps) / 1e9
    except ValueError:
        return None


def mysql_refused(cfg: dict) -> int | None:
    """MySQL connections refused because max_connections was reached (server-wide counter; the server is shared)."""
    out = sh(["mysql", f"-h{cfg['BENCH_MYSQL_HOST']}", f"-P{cfg['BENCH_MYSQL_PORT']}", "-uroot", "-N", "-B", "-e",
              "SHOW GLOBAL STATUS LIKE 'Connection_errors_max_connections'"])
    try:
        return int(out.split()[-1])
    except (ValueError, IndexError):
        return None


def opcache_status(port: int) -> dict | None:
    try:
        st, _, data, _ = request(port, "GET", "/bench-opcache.php")
        return json.loads(data) if st == 200 else None
    except (OSError, ValueError):
        return None


def mysqld_pid(cfg: dict) -> int | None:
    for p in (cfg.get("BENCH_MYSQLD_PIDFILE"), "/var/www/wprust/.devdb/mysqld.pid"):
        if p and Path(p).exists():
            try:
                pid = int(Path(p).read_text().strip())
                if proc_cpu_ticks(pid):
                    return pid
            except ValueError:
                pass
    return None


# ------------------------------------------------------------------------------------------------ oha
def run_oha(oha: str, cfg: dict, port: int, e: dict, conc: int, seconds: float, cookie: str | None) -> tuple[dict, float]:
    url = f"http://127.0.0.1:{port}{e['path']}"
    cmd = [oha, "--no-tui", "--output-format", "json", "-c", str(conc), "-z", f"{seconds}s", "-w",
           "--disable-compression", "--worker-threads", cfg["BENCH_OHA_THREADS"], "-m", e["method"],
           "-H", "User-Agent: rustfolio-bench"]
    if cookie:
        cmd += ["-H", f"Cookie: {cookie}"]
    if e["method"] == "POST":
        cmd += ["-d", e.get("body", "")]
        if e.get("content_type"):
            cmd += ["-T", e["content_type"]]
    cmd.append(url)
    p = subprocess.Popen(cmd, stdout=subprocess.PIPE, stderr=subprocess.PIPE)
    out = p.stdout.read()
    err = p.stderr.read()
    _, status, ru = os.wait4(p.pid, 0)
    p.returncode = os.waitstatus_to_exitcode(status)
    if p.returncode != 0:
        raise RuntimeError(f"oha failed ({p.returncode}): {err.decode()[:500]}")
    return json.loads(out), ru.ru_utime + ru.ru_stime


def summarize_oha(j: dict, expected: int) -> dict:
    s = j["summary"]
    pct = j.get("latencyPercentiles", {})
    codes = {int(k): v for k, v in (j.get("statusCodeDistribution") or {}).items()}
    errs = j.get("errorDistribution") or {}
    ok = codes.get(expected, 0)
    total = sum(codes.values()) + sum(errs.values())
    ms = lambda x: round(x * 1000, 3) if x is not None else None  # noqa: E731
    return {
        "requests": total,
        "ok": ok,
        "error_rate": round((total - ok) / total, 5) if total else None,
        "rps": round(s.get("requestsPerSec") or 0, 2),
        "mean_ms": ms(s.get("average")),
        "p50_ms": ms(pct.get("p50")),
        "p90_ms": ms(pct.get("p90")),
        "p99_ms": ms(pct.get("p99")),
        "max_ms": ms(s.get("slowest")),
        "bytes_per_req": round(s.get("sizePerRequest") or 0),
        "status_codes": {str(k): v for k, v in codes.items()},
        "errors": errs,
    }


def idle_foreign_cores(mpid: int | None, seconds: float = 1.0) -> float:
    """CPU cores used by other processes while both stacks are idle (system busy minus mysqld and us)."""
    s0, d0, t0 = system_busy_ticks(), proc_cpu_ticks(mpid) if mpid else None, os.times()
    time.sleep(seconds)
    s1, d1, t1 = system_busy_ticks(), proc_cpu_ticks(mpid) if mpid else None, os.times()
    busy = (s1[0] - s0[0]) / CLK_TCK - ((d1[0] - d0[0]) / CLK_TCK if d0 and d1 else 0)
    busy -= (t1.user - t0.user) + (t1.system - t0.system)
    return max(busy, 0) / seconds


def wait_quiet(cfg: dict, mpid: int | None) -> tuple[float, float]:
    """Wait (bounded by BENCH_QUIET_WAIT) until other processes use < BENCH_MAX_FOREIGN_CORES. Returns
    (seconds waited, foreign cores at the last check)."""
    limit, budget = float(cfg["BENCH_MAX_FOREIGN_CORES"]), float(cfg["BENCH_QUIET_WAIT"])
    t0 = time.perf_counter()
    while True:
        f = idle_foreign_cores(mpid)
        waited = time.perf_counter() - t0
        if f <= limit or waited >= budget:
            if f > limit and budget > 0:
                log(f"machine still busy ({f:.1f} foreign cores) after waiting {waited:.0f} s; measuring anyway")
            return round(waited, 1), round(f, 2)
        time.sleep(4)


def measure(oha, cfg, ports, cookies, e, side, conc, rep, mpid, raw_dir) -> dict:
    cookie = cookies[side] if e["auth"] else None
    waited, pre_foreign = wait_quiet(cfg, mpid) if float(cfg["BENCH_QUIET_WAIT"]) > 0 else (0.0, None)
    if float(cfg["BENCH_WARMUP"]) > 0:
        run_oha(oha, cfg, ports[side], e, conc, float(cfg["BENCH_WARMUP"]), cookie)
    la0 = loadavg()
    user = cfg["BENCH_PHP_DB"] if side == "php" else cfg["BENCH_RS_DB"]
    q0 = sql_stats(cfg, user)
    refused0 = mysql_refused(cfg)
    with Sampler(side, mpid, float(cfg["BENCH_SAMPLE_INTERVAL"])) as smp:
        j, oha_cpu = run_oha(oha, cfg, ports[side], e, conc, float(cfg["BENCH_DURATION"]), cookie)
    q1 = sql_stats(cfg, user)
    refused1 = mysql_refused(cfg)
    res = summarize_oha(j, e["expected_status"])
    res["mysql_refused_connections"] = refused1 - refused0 if refused0 is not None and refused1 is not None else None
    n_req = res["requests"] or 1  # every request that reached the server ran its queries, ok or not
    res["sql_per_req"] = round((q1[0] - q0[0]) / n_req, 2) if q0 and q1 else None
    res["db_cmds_per_req"] = round((q1[1] - q0[1]) / n_req, 2) if q0 and q1 else None
    res["sql_ms_per_req"] = round((q1[2] - q0[2]) / n_req, 3) if q0 and q1 else None
    res.update(smp.result(oha_cpu))
    res["cpu_ms_per_req"] = round(res["stack_cpu_s"] * 1000 / res["ok"], 4) if res["ok"] else None
    res["db_cpu_ms_per_req"] = round(res["db_cpu_s"] * 1000 / res["ok"], 4) if res["ok"] and res["db_cpu_s"] is not None else None
    res["noisy"] = (res["foreign_cpu_cores"] > float(cfg["BENCH_MAX_FOREIGN_CORES"])
                    or bool(res["mysql_refused_connections"]))
    res.update(endpoint=e["name"], side=side, concurrency=conc, rep=rep, loadavg_before=la0, loadavg_after=loadavg(),
               quiet_wait_s=waited, foreign_cores_before=pre_foreign,
               started=time.strftime("%Y-%m-%dT%H:%M:%S"))
    (raw_dir / f"{e['name']}__{side}__c{conc}__r{rep}.json").write_text(json.dumps({"summary": res, "oha": j}, indent=1))
    return res


# ----------------------------------------------------------------------------------------- cold start
def cold_start(cfg: dict, ports: dict, reps: int, path: str = "/wp-login.php") -> dict:
    out: dict[str, list] = {s: [] for s in SIDES}
    for i in range(reps):
        for side in (SIDES if i % 2 == 0 else SIDES[::-1]):
            sh([str(STACK), "stop", side], check=True)
            time.sleep(0.5)
            t0 = time.perf_counter()
            subprocess.run([str(STACK), "start", side, "--no-wait"], check=True, capture_output=True)
            ready = None
            first_ok = None
            first_resp = None
            while time.perf_counter() - t0 < 60:
                # Probe the port with a 20 ms connect timeout first: on this WSL2 kernel a SYN to a port nobody
                # listens on is dropped (no RST), so a plain blocking connect would only succeed after the
                # 1 s SYN retransmission and add ~1 s to the measured start time.
                try:
                    socket.create_connection(("127.0.0.1", ports[side]), timeout=0.02).close()
                except OSError:
                    time.sleep(0.002)
                    continue
                try:
                    st, _, _, secs = request(ports[side], "GET", path, timeout=30)
                    if ready is None:
                        ready = time.perf_counter() - t0 - secs  # when the request that got the first answer was sent
                        first_resp = {"status": st, "ms": round(secs * 1000, 1)}
                    if st == 200:
                        first_ok = time.perf_counter() - t0
                        break
                except OSError:
                    pass
                time.sleep(0.005)
            # second request: warm path after the first one (OPcache populated / caches filled)
            st2, _, _, secs2 = request(ports[side], "GET", path)
            idle_rss = sum(proc_mem_kb(p)[0] for p in stack_pids(side)) / 1024
            idle_pss = sum(proc_mem_kb(p)[1] for p in stack_pids(side)) / 1024
            rec = {"rep": i, "first_200_ms": round(first_ok * 1000, 1) if first_ok else None,
                   "listening_ms": round(ready * 1000, 1) if ready else None,
                   "first_response": first_resp,
                   "second_request_ms": round(secs2 * 1000, 2), "idle_rss_mib": round(idle_rss, 1),
                   "idle_pss_mib": round(idle_pss, 1), "processes": len(stack_pids(side))}
            out[side].append(rec)
            log(f"cold start {side}: first 200 after {rec['first_200_ms']} ms, 2nd request {rec['second_request_ms']} ms, "
                f"idle RSS {rec['idle_rss_mib']} MiB / PSS {rec['idle_pss_mib']} MiB")
    agg = {}
    for side, recs in out.items():
        vals = lambda k: [r[k] for r in recs if r[k] is not None]  # noqa: E731
        agg[side] = {k: round(statistics.median(vals(k)), 2) if vals(k) else None
                     for k in ("first_200_ms", "second_request_ms", "idle_rss_mib", "idle_pss_mib")}
    return {"path": path, "runs": out, "median": agg}


# ----------------------------------------------------------------------------------------------- main
def median_of(runs: list[dict], key: str):
    v = [r[key] for r in runs if r.get(key) is not None]
    return round(statistics.median(v), 4) if v else None


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--out", help="results directory (results/<timestamp>)")
    ap.add_argument("--coldstart-into", metavar="DIR",
                    help="only re-measure cold start and store it in an existing results directory (the previous "
                         "values are kept as coldstart_superseded and the report says so)")
    ap.add_argument("--force", action="store_true", help="run even if the machine is busy (load average)")
    ap.add_argument("--preliminary", action="store_true", help="label the results as preliminary")
    ap.add_argument("--only", help="comma-separated endpoint names")
    ap.add_argument("--skip-cold-start", action="store_true")
    ap.add_argument("--label", default="", help="free-text label stored in the results")
    a = ap.parse_args()

    cfg = load_env()
    ports = {"php": int(cfg["BENCH_PHP_PORT"]), "rs": int(cfg["BENCH_RS_PORT"])}
    if a.coldstart_into:
        d = Path(a.coldstart_into)
        res = json.loads((d / "results.json").read_text())
        cs = cold_start(cfg, ports, int(cfg["BENCH_COLD_START_REPS"]))
        cs["note"] = (f"re-measured on {time.strftime('%Y-%m-%dT%H:%M:%S%z')} with `bench.py --coldstart-into` "
                      f"(load average {loadavg()[0]}); the values measured during the run are kept in results.json "
                      f"as coldstart_superseded")
        res["coldstart_superseded"] = res.get("coldstart")
        res["coldstart"] = cs
        (d / "results.json").write_text(json.dumps(res, indent=1))
        (d / "coldstart.json").write_text(json.dumps(cs, indent=1))
        log(f"cold start stored in {d}")
        return 0
    if not a.out:
        ap.error("--out is required")
    out = Path(a.out)
    raw = out / "raw"
    raw.mkdir(parents=True, exist_ok=True)
    oha = shutil.which(cfg["BENCH_OHA"]) or str(Path.home() / ".cargo/bin/oha")
    if not Path(oha).exists():
        log("oha not found: cargo install --locked oha")
        return 2

    la = loadavg()
    max_load = float(cfg["BENCH_MAX_LOAD"])
    busy = la[0] > max_load
    if busy and not a.force:
        log(f"1-min load average {la[0]} > BENCH_MAX_LOAD={max_load}: machine is busy, refusing (use --force)")
        return 3
    if busy:
        log(f"WARNING: 1-min load average {la[0]} > {max_load}; continuing because of --force")

    system = capture_system(cfg, oha)
    meta = {"started": time.strftime("%Y-%m-%dT%H:%M:%S%z"), "preliminary": a.preliminary, "forced": a.force,
            "busy_at_start": busy, "loadavg_start": la, "max_load": max_load, "label": a.label,
            "sides": SIDE_NAMES}
    (out / "system.json").write_text(json.dumps(system, indent=1))
    log(f"system: {system['cpu_model']}, {system['cpu_count']} CPUs, {system['mem_total_gib']} GiB, {system['kernel']}")

    cookies = {s: login(ports[s]) for s in SIDES}
    log("logged in as admin on both sides")
    eps, emeta = load_endpoints(system["fixtures"])
    if a.only:
        wanted = set(a.only.split(","))
        eps = [e for e in eps if e["name"] in wanted]
    db_users = {"php": cfg["BENCH_PHP_DB"], "rs": cfg["BENCH_RS_DB"]}
    checks = check_correctness(cfg, eps, emeta, ports, cookies, RUN / "bodies", db_users)
    (out / "correctness.json").write_text(json.dumps(checks, indent=1))
    by_name = {c["name"]: c for c in checks}
    todo = [dict(e, expected_status=by_name[e["name"]]["expected_status"]) for e in eps
            if by_name[e["name"]]["decision"] == "measured"]

    mpid = mysqld_pid(cfg)
    concs = [int(cfg["BENCH_LATENCY_CONC"])] + [int(x) for x in cfg["BENCH_THROUGHPUT_CONC"].split()]
    reps = int(cfg["BENCH_REPS"])
    n = len(todo) * len(concs) * reps * 2
    est = n * (float(cfg["BENCH_DURATION"]) + float(cfg["BENCH_WARMUP"]) + 0.5)
    log(f"{len(todo)} endpoints x {len(concs)} concurrency levels x {reps} reps x 2 sides = {n} measurements, ~{est / 60:.0f} min")

    runs: list[dict] = []
    k = 0
    for e in todo:
        for conc in concs:
            for rep in range(reps):
                for side in (SIDES if rep % 2 == 0 else SIDES[::-1]):  # ABBA ordering against drift
                    k += 1
                    r = measure(oha, cfg, ports, cookies, e, side, conc, rep, mpid, raw)
                    runs.append(r)
                    log(f"[{k}/{n}] {e['name']:<22} {side:<3} c={conc:<3} rep {rep}: {r['rps']:>9.1f} req/s  "
                        f"{'NOISY ' if r['noisy'] else ''}{'DB-REFUSED ' + str(r['mysql_refused_connections']) + ' ' if r['mysql_refused_connections'] else ''}"
                        f"p50 {r['p50_ms']} ms  p99 {r['p99_ms']} ms  err {r['error_rate']}  "
                        f"cpu {r['cpu_ms_per_req']} ms/req  db {r['db_cpu_ms_per_req']} ms/req  "
                        f"PSS {r['peak_pss_mib']} MiB  foreign {r['foreign_cpu_cores']} cores")

    meta["opcache_after_measurements"] = opcache_status(ports["php"])
    log(f"OPcache after measurements: {meta['opcache_after_measurements']}")
    coldstart = None
    if not a.skip_cold_start:
        coldstart = cold_start(cfg, ports, int(cfg["BENCH_COLD_START_REPS"]))
        (out / "coldstart.json").write_text(json.dumps(coldstart, indent=1))

    # aggregate: medians over repetitions
    agg = []
    keys = ("rps", "mean_ms", "p50_ms", "p90_ms", "p99_ms", "error_rate", "cpu_ms_per_req", "db_cpu_ms_per_req",
            "sql_per_req", "db_cmds_per_req", "sql_ms_per_req",
            "peak_rss_mib", "peak_pss_mib", "foreign_cpu_cores", "bytes_per_req")
    for e in todo:
        for conc in concs:
            for side in SIDES:
                rr = [r for r in runs if r["endpoint"] == e["name"] and r["side"] == side and r["concurrency"] == conc]
                if not rr:
                    continue
                row = {"endpoint": e["name"], "group": e["group"], "side": side, "concurrency": conc, "reps": len(rr)}
                row.update({k_: median_of(rr, k_) for k_ in keys})
                row["rps_min"] = min(r["rps"] for r in rr)
                row["rps_max"] = max(r["rps"] for r in rr)
                row["errors_total"] = sum(r["requests"] - r["ok"] for r in rr)
                row["noisy_reps"] = sum(1 for r in rr if r.get("noisy"))
                agg.append(row)
    meta.update(finished=time.strftime("%Y-%m-%dT%H:%M:%S%z"), loadavg_end=loadavg(),
                foreign_cpu_cores_max=max((r["foreign_cpu_cores"] for r in runs), default=None),
                foreign_cpu_cores_median=median_of(runs, "foreign_cpu_cores"),
                max_foreign_cores=float(cfg["BENCH_MAX_FOREIGN_CORES"]),
                noisy_measurements=sum(1 for r in runs if r.get("noisy")), measurements=len(runs),
                mysql_refused_connections=sum(r.get("mysql_refused_connections") or 0 for r in runs),
                quiet_wait_total_s=round(sum(r.get("quiet_wait_s") or 0 for r in runs), 1))
    results = {"meta": meta, "system": system, "correctness": checks, "coldstart": coldstart, "aggregate": agg}
    (out / "results.json").write_text(json.dumps(results, indent=1))
    log(f"results written to {out}/results.json")
    return 0


if __name__ == "__main__":
    sys.exit(main())
