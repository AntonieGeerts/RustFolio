#!/usr/bin/env bash
# Local RustFolio dev server: scripts/serve.sh start|stop|restart|status|build|logs
# Env overrides: RUSTFOLIO_LISTEN (default 127.0.0.1:8090), RUSTFOLIO_WEB_ROOT (default web/).
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
RUN="$ROOT/.run"; mkdir -p "$RUN"
PID="$RUN/serve.pid"; LOG="$RUN/serve.log"
TARGET="${CARGO_TARGET_DIR:-$ROOT/target-serve}"
BIN="$TARGET/release/rustfolio"
LISTEN="${RUSTFOLIO_LISTEN:-127.0.0.1:8090}"
WEBROOT="${RUSTFOLIO_WEB_ROOT:-$ROOT/web}"

running() { [[ -f "$PID" ]] && kill -0 "$(cat "$PID")" 2>/dev/null; }
build() { source "$HOME/.cargo/env" 2>/dev/null || true; (cd "$ROOT" && CARGO_TARGET_DIR="$TARGET" cargo build --release -p rustfolio); }
start() {
  if running; then echo "already running (pid $(cat "$PID")) on http://$LISTEN"; return; fi
  [[ -x "$BIN" ]] || build
  RUSTFOLIO_LISTEN="$LISTEN" RUSTFOLIO_WEB_ROOT="$WEBROOT" setsid nohup "$BIN" >>"$LOG" 2>&1 < /dev/null &
  echo $! > "$PID"
  for _ in $(seq 1 50); do curl -fsS -o /dev/null "http://$LISTEN/wp-login.php" 2>/dev/null && break; sleep 0.1; done
  if running; then echo "RustFolio running (pid $(cat "$PID")) on http://$LISTEN  — log: $LOG"; else echo "failed to start, see $LOG"; tail -20 "$LOG"; exit 1; fi
}
stop() { if running; then kill "$(cat "$PID")"; rm -f "$PID"; echo stopped; else echo "not running"; rm -f "$PID"; fi; }
case "${1:-status}" in
  start) start ;;
  stop) stop ;;
  restart) stop; start ;;
  build) build ;;
  rebuild) build; stop; start ;;
  logs) tail -f "$LOG" ;;
  status) if running; then echo "running (pid $(cat "$PID")) on http://$LISTEN"; else echo "not running"; fi ;;
  *) echo "usage: $0 start|stop|restart|rebuild|status|logs"; exit 2 ;;
esac
