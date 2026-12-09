#!/bin/bash
# stack.sh — start/stop the two benchmarked stacks (pid files in .run/; never pattern-based kills).
#
#   stack.sh start php|rs|all [--no-wait]   php = php-fpm (pm=static) + apache2 (mpm_event) on :BENCH_PHP_PORT
#                                           rs  = RustFolio release binary on :BENCH_RS_PORT
#   stack.sh stop  php|rs|all
#   stack.sh status
#   stack.sh pids  php|rs                   all pids of the stack (master + children), one per line
set -euo pipefail
source "$(dirname "${BASH_SOURCE[0]}")/common.sh"

FPM_PID="$RUN/php-fpm/php-fpm.pid"
FPM_LAUNCH_PID="$RUN/php-fpm/launch.pid"
APACHE_PID="$RUN/apache/httpd.pid"
RS_PID="$RUN/rs.pid"

wait_http() { # <port> <name> — until the server answers HTTP at all (any status)
	local i
	for i in $(seq 1 400); do
		if curl -s -o /dev/null --max-time 2 "http://127.0.0.1:$1/wp-login.php"; then return 0; fi
		sleep 0.05
	done
	die "$2 did not answer on :$1"
}

start_php() {
	local nowait="$1"
	[ -f "$RUN/apache/httpd.conf" ] || die "not set up: run scripts/setup.sh"
	if pid_alive "$APACHE_PID" && pid_alive "$FPM_LAUNCH_PID"; then log "php stack already running"; return; fi
	port_open "$BENCH_PHP_PORT" && die "port $BENCH_PHP_PORT already in use"
	rm -f "$RUN/php-fpm/php-fpm.sock"
	# php-fpm: Ubuntu's php.ini-production + Ubuntu's conf.d + 99-bench.ini (OPcache), foreground (pid = $!).
	PHP_INI_SCAN_DIR="$RUN/php-conf.d" nohup /usr/sbin/php-fpm8.3 --nodaemonize \
		-c /etc/php/8.3/fpm/php.ini -y "$RUN/php-fpm/php-fpm.conf" > "$RUN/php-fpm/stdout.log" 2>&1 &
	echo $! > "$FPM_LAUNCH_PID"
	local i
	for i in $(seq 1 200); do [ -S "$RUN/php-fpm/php-fpm.sock" ] && break; sleep 0.02; done
	[ -S "$RUN/php-fpm/php-fpm.sock" ] || die "php-fpm did not create its socket; see $RUN/php-fpm/"
	# apache2 -k start daemonizes and writes its pid file.
	/usr/sbin/apache2 -f "$RUN/apache/httpd.conf" -k start
	for i in $(seq 1 200); do [ -s "$APACHE_PID" ] && break; sleep 0.02; done
	[ "$nowait" = 1 ] || { wait_http "$BENCH_PHP_PORT" apache; log "php stack up: http://127.0.0.1:$BENCH_PHP_PORT (php-fpm pid $(cat "$FPM_LAUNCH_PID"), apache pid $(cat "$APACHE_PID"))"; }
}

stop_php() {
	if pid_alive "$APACHE_PID"; then
		local pid; pid="$(cat "$APACHE_PID")"
		/usr/sbin/apache2 -f "$RUN/apache/httpd.conf" -k stop 2>/dev/null || kill -TERM "$pid" 2>/dev/null || true
		local i; for i in $(seq 1 200); do kill -0 "$pid" 2>/dev/null || break; sleep 0.05; done
		kill -0 "$pid" 2>/dev/null && kill -KILL "$pid" 2>/dev/null || true
		log "stopped apache (pid $pid)"
	fi
	rm -f "$APACHE_PID"
	kill_pidfile "$FPM_LAUNCH_PID" php-fpm
	rm -f "$FPM_PID" "$RUN/php-fpm/php-fpm.sock"
}

start_rs() {
	local nowait="$1"
	[ -f "$RS_WEB/wp-config.php" ] || die "not set up: run scripts/setup.sh"
	[ -x "$BENCH_RS_BIN" ] || die "no RustFolio binary at $BENCH_RS_BIN"
	if pid_alive "$RS_PID"; then log "rs already running"; return; fi
	port_open "$BENCH_RS_PORT" && die "port $BENCH_RS_PORT already in use"
	RUST_LOG="${RUST_LOG:-warn}" RUSTFOLIO_WEB_ROOT="$RS_WEB" RUSTFOLIO_CONFIG="$RS_WEB/wp-config.php" \
		RUSTFOLIO_LISTEN="127.0.0.1:$BENCH_RS_PORT" nohup "$BENCH_RS_BIN" > "$RUN/rs.log" 2>&1 &
	echo $! > "$RS_PID"
	[ "$nowait" = 1 ] || { wait_http "$BENCH_RS_PORT" RustFolio; log "RustFolio up: http://127.0.0.1:$BENCH_RS_PORT (pid $(cat "$RS_PID"))"; }
}

stop_rs() { kill_pidfile "$RS_PID" rustfolio; }

# All descendants of a pid (inclusive).
tree() { # <pid>
	local p="$1" c
	echo "$p"
	for c in $(cat /proc/"$p"/task/*/children 2>/dev/null); do tree "$c"; done
}

pids() {
	case "$1" in
		php) pid_alive "$FPM_LAUNCH_PID" && tree "$(cat "$FPM_LAUNCH_PID")"; pid_alive "$APACHE_PID" && tree "$(cat "$APACHE_PID")" ;;
		rs) pid_alive "$RS_PID" && tree "$(cat "$RS_PID")" ;;
		*) die "pids php|rs" ;;
	esac
	return 0
}

status() {
	if pid_alive "$APACHE_PID"; then echo "php: running (apache pid $(cat "$APACHE_PID"), php-fpm pid $(cat "$FPM_LAUNCH_PID" 2>/dev/null), $(pids php | wc -l) processes) on :$BENCH_PHP_PORT"; else echo "php: stopped"; fi
	if pid_alive "$RS_PID"; then echo "rs: running (pid $(cat "$RS_PID")) on :$BENCH_RS_PORT"; else echo "rs: stopped"; fi
}

cmd="${1:-status}"; what="${2:-all}"; nowait=0; [ "${3:-}" = --no-wait ] && nowait=1
case "$cmd" in
	start) case "$what" in php) start_php $nowait ;; rs) start_rs $nowait ;; all) start_php $nowait; start_rs $nowait ;; *) die "start php|rs|all" ;; esac ;;
	stop) case "$what" in php) stop_php ;; rs) stop_rs ;; all) stop_php; stop_rs ;; *) die "stop php|rs|all" ;; esac ;;
	restart) "$0" stop "$what"; "$0" start "$what" ;;
	status) status ;;
	pids) pids "$what" ;;
	*) die "usage: stack.sh start|stop|restart|status|pids [php|rs|all] [--no-wait]" ;;
esac
