#!/usr/bin/env sh
# Build and install KochuKunj for the current user on Linux (no root needed), as a systemd user service.
# Run from the repository root:  sh deploy/linux/install.sh
set -eu

need() { command -v "$1" >/dev/null 2>&1 || { echo "install.sh: $1 is required ($2)"; exit 1; }; }
need cargo "https://rustup.rs"

BIN="$HOME/.local/bin"
SHARE="$HOME/.local/share/ente"
CONF="$HOME/.config/ente"
UNIT="$HOME/.config/systemd/user"

echo "==> Building ente"
cargo build --release -p ente-headless

mkdir -p "$BIN" "$SHARE" "$CONF" "$UNIT"
install -m 0755 target/release/ente "$BIN/ente"

# The web UI is optional: the phone app works without it.
if command -v npm >/dev/null 2>&1; then
  echo "==> Building the web UI"
  (cd web && npm ci && npm run build)
  rm -rf "$SHARE/web"
  cp -r web/dist "$SHARE/web"
else
  echo "==> npm not found: skipping the web UI (the phone app does not need it)"
fi

if [ ! -f "$CONF/env" ]; then
  cat > "$CONF/env" <<'ENV'
# KochuKunj Remote servers (needed to pair a phone)
#ENTE_ACCOUNT_URL=https://account.example.com
#ENTE_SIGNAL_URL=wss://signal.example.com
# Listen address (keep it on 127.0.0.1; use an SSH tunnel for the web UI)
#ENTE_BIND=127.0.0.1:8787
ENV
  chmod 600 "$CONF/env"
fi

install -m 0644 deploy/linux/ente.service "$UNIT/ente.service"

if command -v systemctl >/dev/null 2>&1 && systemctl --user show-environment >/dev/null 2>&1; then
  systemctl --user daemon-reload
  systemctl --user enable --now ente
  echo "==> KochuKunj is running: systemctl --user status ente"
else
  echo "==> systemd user session not available; start it yourself with: ente serve"
fi

cat <<MSG

Next steps:
  1. Set ENTE_ACCOUNT_URL and ENTE_SIGNAL_URL in $CONF/env, then: systemctl --user restart ente
  2. ente signin --email you@example.com
  3. ente pair            (scan the QR code with the KochuKunj app)
  Keep it running after you log out:  sudo loginctl enable-linger \$USER
  Make sure $BIN is on your PATH.
MSG
