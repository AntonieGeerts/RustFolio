#!/bin/bash
# run.sh — one complete benchmark run: load check, DB reset, fresh stacks, measurements, report.
#
#   scripts/run.sh [--force] [--preliminary] [--quick] [--only a,b,c] [--skip-cold-start]
#                  [--label "text"] [--keep-running] [--no-readme]
#
#   --force          run even when the 1-min load average is above BENCH_MAX_LOAD (results are labelled)
#   --preliminary    label the results PRELIMINARY in SUMMARY.md and README.md
#   --quick          shorter run for harness validation: 8 s measurements, 2 s warm-up, 2 reps, 3 cold starts,
#                    quiet-wait at most 10 s
#   --only           comma-separated endpoint names (see endpoints.toml)
#   --keep-running   leave both stacks running afterwards (default: stop them)
#   --no-readme      do not update the results table in README.md
# Results: results/<timestamp>/{SUMMARY.md,results.json,correctness.json,coldstart.json,system.json,raw/,*.svg}
set -euo pipefail
source "$(dirname "${BASH_SOURCE[0]}")/common.sh"

FORCE=0; KEEP=0; NO_README=0; PY_ARGS=()
while [ $# -gt 0 ]; do
	case "$1" in
		--force) FORCE=1; PY_ARGS+=(--force) ;;
		--preliminary) PY_ARGS+=(--preliminary) ;;
		--quick) export BENCH_DURATION=8 BENCH_WARMUP=2 BENCH_REPS=2 BENCH_COLD_START_REPS=3 BENCH_QUIET_WAIT=10 ;;
		--only) PY_ARGS+=(--only "$2"); shift ;;
		--skip-cold-start) PY_ARGS+=(--skip-cold-start) ;;
		--label) PY_ARGS+=(--label "$2"); shift ;;
		--keep-running) KEEP=1 ;;
		--no-readme) NO_README=1 ;;
		-h|--help) sed -n '2,/^set -euo/p' "$0" | sed '$d'; exit 0 ;;
		*) die "unknown option $1 (see --help)" ;;
	esac
	shift
done

load1="$(cut -d' ' -f1 /proc/loadavg)"
if awk -v l="$load1" -v m="$BENCH_MAX_LOAD" 'BEGIN { exit !(l > m) }'; then
	if [ "$FORCE" = 1 ]; then log "WARNING: 1-min load average $load1 > $BENCH_MAX_LOAD (continuing: --force)"
	else die "1-min load average $load1 > BENCH_MAX_LOAD=$BENCH_MAX_LOAD: the machine is busy. Wait, or use --force (results get labelled)."; fi
fi
command -v python3 >/dev/null || die "python3 is required"
oha_bin >/dev/null || die "oha not found: cargo install --locked oha"
[ -f "$RUN/base.sql" ] && [ -f "$RUN/fixtures.json" ] || { log "not set up yet: running scripts/setup.sh"; "$SCRIPTS/setup.sh"; }
[ -x "$BENCH_RS_BIN" ] || die "no RustFolio binary at $BENCH_RS_BIN (run scripts/setup.sh)"

ts="$(date +%Y%m%d-%H%M%S)"
out="$BENCH_DIR/results/$ts"
mkdir -p "$out"

cleanup() { if [ "$KEEP" = 0 ]; then "$SCRIPTS/stack.sh" stop all || true; fi; }
trap cleanup EXIT

# Fresh state for every run: requests mutate the DB (sessions, transients), RustFolio caches boot state.
"$SCRIPTS/stack.sh" stop all
"$SCRIPTS/setup.sh" --reset-db
"$SCRIPTS/stack.sh" start all

python3 "$SCRIPTS/bench.py" --out "$out" "${PY_ARGS[@]}" 2>&1 | tee "$out/run.log"
[ "${PIPESTATUS[0]}" = 0 ] || die "bench.py failed (see $out/run.log)"
if [ "$NO_README" = 1 ]; then python3 "$SCRIPTS/report.py" "$out" --no-readme; else python3 "$SCRIPTS/report.py" "$out"; fi
log "done: $out/SUMMARY.md"
