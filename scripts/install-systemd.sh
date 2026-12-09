#!/usr/bin/env bash
# Install RustFolio as a systemd service (run as root):
#
#   sudo scripts/install-systemd.sh            # from a source checkout (after cargo build --release)
#   sudo ./scripts/install-systemd.sh          # from an extracted release tarball
#
# Creates the `rustfolio` system user, copies the binary and web root to /opt/rustfolio
# (an existing uploads directory is kept), installs packaging/systemd/rustfolio.service and
# starts it on 127.0.0.1:8090. Re-run it to upgrade. Environment overrides:
#   PREFIX=/opt/rustfolio   BIN=<path to the rustfolio binary>
#   NO_START=1 (only install files and the unit; no systemctl calls)
set -euo pipefail

SRC="$(cd "$(dirname "$0")/.." && pwd)"
PREFIX="${PREFIX:-/opt/rustfolio}"
BIN="${BIN:-}"
if [[ -z "$BIN" ]]; then
  for c in "$SRC/rustfolio" "$SRC/target/release/rustfolio"; do
    [[ -f "$c" && -x "$c" ]] && { BIN="$c"; break; }
  done
fi
[[ $EUID -eq 0 ]] || { echo "run as root (sudo $0)" >&2; exit 1; }
[[ -n "$BIN" && -x "$BIN" ]] || { echo "no rustfolio binary found: run 'cargo build --release -p rustfolio' or set BIN=" >&2; exit 1; }
[[ -d "$SRC/web/wp-includes" ]] || { echo "$SRC/web is not a RustFolio web root" >&2; exit 1; }

id rustfolio >/dev/null 2>&1 || useradd --system --home-dir /var/lib/rustfolio --no-create-home \
  --shell /usr/sbin/nologin rustfolio

install -d -m 0755 "$PREFIX" "$PREFIX/web"
install -m 0755 "$BIN" "$PREFIX/rustfolio.new" && mv -f "$PREFIX/rustfolio.new" "$PREFIX/rustfolio"
# Web root: replace everything except uploads (and a wp-config.php someone put there).
if command -v rsync >/dev/null; then
  rsync -a --delete --exclude /wp-content/uploads/ --exclude /wp-config.php "$SRC/web/" "$PREFIX/web/"
else
  find "$PREFIX/web" -mindepth 1 -maxdepth 1 ! -name wp-content ! -name wp-config.php -exec rm -rf {} +
  find "$PREFIX/web/wp-content" -mindepth 1 -maxdepth 1 ! -name uploads -exec rm -rf {} + 2>/dev/null || true
  (cd "$SRC/web" && tar --exclude ./wp-content/uploads --exclude ./wp-config.php -cf - .) | (cd "$PREFIX/web" && tar -xf -)
fi
chown -R root:root "$PREFIX/web"
install -d -o rustfolio -g rustfolio -m 0755 "$PREFIX/web/wp-content/uploads"
[[ -f "$PREFIX/web/wp-content/uploads/index.php" ]] || printf '<?php\n// Silence is golden.\n' > "$PREFIX/web/wp-content/uploads/index.php"
install -d -o rustfolio -g rustfolio -m 0750 /var/lib/rustfolio
ln -sfn /var/lib/rustfolio/rustfolio-mail.log "$PREFIX/rustfolio-mail.log"
install -d -m 0755 /etc/rustfolio
[[ -f /etc/rustfolio/rustfolio.env ]] || cat > /etc/rustfolio/rustfolio.env <<'ENV'
# Environment for rustfolio.service (KEY=value). See README.md, "Configuration".
# RUSTFOLIO_LISTEN=127.0.0.1:8090
# RUSTFOLIO_WORKERS=16
# RUSTFOLIO_TRUSTED_PROXIES=127.0.0.1,::1
ENV
chmod 0640 /etc/rustfolio/rustfolio.env

unit="$SRC/packaging/systemd/rustfolio.service"
install -d -m 0755 /etc/systemd/system
sed "s#/opt/rustfolio#$PREFIX#g" "$unit" > /etc/systemd/system/rustfolio.service
if [[ -z "${NO_START:-}" ]]; then
  systemctl daemon-reload
  systemctl enable rustfolio >/dev/null
  systemctl restart rustfolio
  sleep 1
  systemctl --no-pager --lines=5 status rustfolio || true
  echo
  echo "RustFolio runs on http://127.0.0.1:8090/ - put nginx or Caddy in front (packaging/)."
  echo "Open the site to run the setup wizard (it writes /var/lib/rustfolio/wp-config.php)."
fi
