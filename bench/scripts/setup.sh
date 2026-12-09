#!/bin/bash
# setup.sh — prepare both stacks for the benchmark (idempotent; re-run to start from scratch).
#
#   1. build RustFolio (release) into $BENCH_CARGO_TARGET_DIR (retries: the workspace is shared)
#   2. PHP docroot  .run/php-docroot  = copy of $BENCH_WP_SRC + wp-config.php (rf_bench_php) + .htaccess
#      RustFolio    .run/rs-web       = symlinks to $BENCH_RS_SRC_WEB + wp-config.php (rf_bench_rs)
#   3. php-fpm / Apache configs in .run/php-fpm, .run/apache, .run/php-conf.d
#   4. rf_bench_php = mysqldump $BENCH_SOURCE_DB (URLs -> :$BENCH_PHP_PORT) + generated content
#      rf_bench_rs  = mysqldump rf_bench_php (URLs -> :$BENCH_RS_PORT)
#
# Options: --skip-build      do not (re)build RustFolio
#          --skip-db         keep the existing databases
#          --reset-db        only restore both databases from the post-generation snapshot (.run/base.sql)
#                            and exit (run.sh does this before every run: requests mutate the DB)
set -euo pipefail
source "$(dirname "${BASH_SOURCE[0]}")/common.sh"

SKIP_BUILD=0; SKIP_DB=0; RESET_DB=0
for a in "$@"; do
	case "$a" in
		--skip-build) SKIP_BUILD=1 ;;
		--skip-db) SKIP_DB=1 ;;
		--reset-db) RESET_DB=1 ;;
		*) die "unknown option $a (use --skip-build / --skip-db / --reset-db)" ;;
	esac
done

copy_db() { # <src> <dst> <from-port> <to-port>
	local src="$1" dst="$2" from="$3" to="$4"
	[ "${#from}" = "${#to}" ] || die "port rewrite $from -> $to changes string lengths in serialized data"
	mysqlq -e "DROP DATABASE IF EXISTS \`$dst\`; CREATE DATABASE \`$dst\` DEFAULT CHARACTER SET utf8mb4 COLLATE utf8mb4_unicode_520_ci"
	mysqldump "${MYSQL_ARGS[@]}" --skip-dump-date --single-transaction "$src" \
		| sed -e "s/127\.0\.0\.1:$from/127.0.0.1:$to/g" -e "s/127\.0\.0\.1%3A$from/127.0.0.1%3A$to/g" \
		| mysqlq "$dst"
}
src_port() {
	mysqlq -N -B "$BENCH_SOURCE_DB" -e "SELECT option_value FROM wp_options WHERE option_name='siteurl'" \
		| sed -E 's#^https?://127\.0\.0\.1:([0-9]+).*#\1#'
}

ensure_db_user() { # <db> — a MySQL user named like the database, with all privileges on it only
	mysqlq -e "CREATE USER IF NOT EXISTS '$1'@'127.0.0.1' IDENTIFIED BY 'bench'; CREATE USER IF NOT EXISTS '$1'@'localhost' IDENTIFIED BY 'bench';
		GRANT ALL PRIVILEGES ON \`$1\`.* TO '$1'@'127.0.0.1'; GRANT ALL PRIVILEGES ON \`$1\`.* TO '$1'@'localhost';"
}
reset_dbs() {
	[ -f "$RUN/base.sql" ] || die "no snapshot $RUN/base.sql: run scripts/setup.sh first"
	mysqlq -e "DROP DATABASE IF EXISTS \`$BENCH_PHP_DB\`; CREATE DATABASE \`$BENCH_PHP_DB\` DEFAULT CHARACTER SET utf8mb4 COLLATE utf8mb4_unicode_520_ci"
	mysqlq "$BENCH_PHP_DB" < "$RUN/base.sql"
	log "cloning $BENCH_PHP_DB -> $BENCH_RS_DB (URLs :$BENCH_PHP_PORT -> :$BENCH_RS_PORT)"
	copy_db "$BENCH_PHP_DB" "$BENCH_RS_DB" "$BENCH_PHP_PORT" "$BENCH_RS_PORT"
	ensure_db_user "$BENCH_PHP_DB"; ensure_db_user "$BENCH_RS_DB"
}
if [ "$RESET_DB" = 1 ]; then
	log "restoring $BENCH_PHP_DB and $BENCH_RS_DB from $RUN/base.sql"
	reset_dbs; exit 0
fi

# --- 1. RustFolio release build --------------------------------------------------------------------
build_rs() {
	local try
	for try in 1 2 3 4 5; do
		log "building RustFolio (release, CARGO_TARGET_DIR=$BENCH_CARGO_TARGET_DIR), attempt $try"
		if (cd "$BENCH_DIR/.." && source "$HOME/.cargo/env" && CARGO_TARGET_DIR="$BENCH_CARGO_TARGET_DIR" \
			cargo build --release -p rustfolio) > "$RUN/build-release.log" 2>&1; then
			log "build ok: $BENCH_RS_BIN"; return 0
		fi
		log "build failed (the workspace may be mid-edit by others); see $RUN/build-release.log — retrying in 60 s"
		tail -5 "$RUN/build-release.log" >&2
		sleep 60
	done
	die "RustFolio build failed 5 times"
}
if [ "$SKIP_BUILD" = 0 ]; then build_rs; fi
[ -x "$BENCH_RS_BIN" ] || die "no RustFolio binary at $BENCH_RS_BIN"

# --- 2. web roots ----------------------------------------------------------------------------------
if [ ! -f "$PHP_DOCROOT/wp-settings.php" ]; then
	log "copying $BENCH_WP_SRC -> $PHP_DOCROOT"
	mkdir -p "$PHP_DOCROOT"
	cp -a "$BENCH_WP_SRC/." "$PHP_DOCROOT/"
	rm -f "$PHP_DOCROOT/wp-config-sample.php"
fi
mkdir -p "$PHP_DOCROOT/wp-content/uploads"
write_wp_config "$PHP_DOCROOT/wp-config.php" "$BENCH_PHP_DB"
cp "$TEMPLATES/bench-opcache.php" "$PHP_DOCROOT/bench-opcache.php"
if [ -n "$BENCH_PERMALINKS" ]; then cp "$TEMPLATES/htaccess" "$PHP_DOCROOT/.htaccess"; else rm -f "$PHP_DOCROOT/.htaccess"; fi

mkdir -p "$RS_WEB/wp-content"
for e in "$BENCH_RS_SRC_WEB"/*; do
	b="$(basename "$e")"
	case "$b" in wp-content|wp-config.php) continue ;; esac
	ln -sfn "$e" "$RS_WEB/$b"
done
for e in "$BENCH_RS_SRC_WEB"/wp-content/*; do
	b="$(basename "$e")"
	case "$b" in uploads|*.log) continue ;; esac
	ln -sfn "$e" "$RS_WEB/wp-content/$b"
done
mkdir -p "$RS_WEB/wp-content/uploads"
write_wp_config "$RS_WEB/wp-config.php" "$BENCH_RS_DB"

# --- 3. server configs -----------------------------------------------------------------------------
mkdir -p "$RUN/apache" "$RUN/php-fpm" "$RUN/php-conf.d"
if [ "$BENCH_APACHE_ACCESS_LOG" = on ]; then access="CustomLog \"$RUN/apache/access.log\" bench"; else access="# access log disabled (BENCH_APACHE_ACCESS_LOG=off)"; fi
sed -e "s#@RUN@#$RUN#g" -e "s#@PORT@#$BENCH_PHP_PORT#g" -e "s#@DOCROOT@#$PHP_DOCROOT#g" -e "s|@ACCESS_LOG@|$access|" \
	"$TEMPLATES/httpd.conf.tmpl" > "$RUN/apache/httpd.conf"
sed -e "s#@RUN@#$RUN#g" -e "s#@WORKERS@#$BENCH_FPM_WORKERS#g" "$TEMPLATES/php-fpm.conf.tmpl" > "$RUN/php-fpm/php-fpm.conf"
case "$BENCH_PHP_JIT" in
	off) jit=disable; jitbuf=0 ;;
	tracing) jit=tracing; jitbuf=128M ;;
	*) die "BENCH_PHP_JIT must be off or tracing" ;;
esac
# conf.d = Ubuntu's fpm conf.d (extensions) + our 99-bench.ini, which is read last and wins.
rm -f "$RUN/php-conf.d"/*.ini
for f in /etc/php/8.3/fpm/conf.d/*.ini; do ln -s "$f" "$RUN/php-conf.d/$(basename "$f")"; done
sed -e "s#@OPCACHE_VALIDATE@#$BENCH_OPCACHE_VALIDATE#" -e "s#@JIT@#$jit#" -e "s#@JIT_BUFFER@#$jitbuf#" \
	"$TEMPLATES/php-bench.ini.tmpl" > "$RUN/php-conf.d/99-bench.ini"
/usr/sbin/apache2 -t -f "$RUN/apache/httpd.conf" 2>&1 | grep -v '^Syntax OK' >&2 || true

# --- 4. databases + content --------------------------------------------------------------------------
if [ "$SKIP_DB" = 0 ]; then
	log "creating $BENCH_PHP_DB from $BENCH_SOURCE_DB (read-only dump)"
	copy_db "$BENCH_SOURCE_DB" "$BENCH_PHP_DB" "$(src_port)" "$BENCH_PHP_PORT"
	ensure_db_user "$BENCH_PHP_DB"
	log "generating content ($BENCH_POSTS posts, $BENCH_PAGES pages, $BENCH_COMMENTS comments, $BENCH_CATEGORIES categories, $BENCH_TAGS tags, $BENCH_USERS users)"
	t0=$(date +%s)
	# Permalinks first, in their own process: taxonomies only register pretty permastructs at boot.
	php_in_bench "global \$wp_rewrite; \$wp_rewrite->set_permalink_structure(getenv('BENCH_PERMALINKS') ?: '');"
	php_in_bench "require '$SCRIPTS/gen-content.php';" > "$RUN/fixtures.json.tmp"
	php_in_bench "flush_rewrite_rules(false); echo count(get_option('rewrite_rules') ?: []), \" rewrite rules\n\";" >&2
	mv "$RUN/fixtures.json.tmp" "$RUN/fixtures.json"
	log "content generated in $(( $(date +%s) - t0 )) s: $(cat "$RUN/fixtures.json")"
	mysqldump "${MYSQL_ARGS[@]}" --skip-dump-date --single-transaction "$BENCH_PHP_DB" > "$RUN/base.sql"
	sha256sum < "$RUN/base.sql" | cut -c1-16 > "$RUN/db.sha256"
	reset_dbs
fi
[ -f "$RUN/fixtures.json" ] || die "no $RUN/fixtures.json (run without --skip-db)"
log "setup done (PHP docroot $PHP_DOCROOT, RustFolio web root $RS_WEB)"
