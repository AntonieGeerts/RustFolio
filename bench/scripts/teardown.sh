#!/bin/bash
# teardown.sh — stop both stacks (by pid file), drop rf_bench_php / rf_bench_rs (databases and their MySQL
# users), delete .run/.
# Results in results/ and the RustFolio build in $BENCH_CARGO_TARGET_DIR are kept.
#   --keep-run    keep .run/ (docroots, configs, logs, DB snapshot) — only stop servers and drop DBs
set -euo pipefail
source "$(dirname "${BASH_SOURCE[0]}")/common.sh"
"$SCRIPTS/stack.sh" stop all
for db in "$BENCH_PHP_DB" "$BENCH_RS_DB"; do
	case "$db" in wp_ref|wp_eval|rustfolio) die "refusing to drop $db" ;; esac
	mysqlq -e "DROP DATABASE IF EXISTS \`$db\`; DROP USER IF EXISTS '$db'@'127.0.0.1', '$db'@'localhost'"
	log "dropped database and MySQL user $db"
done
if [ "${1:-}" != --keep-run ]; then rm -rf "$RUN"; log "removed $RUN"; fi
