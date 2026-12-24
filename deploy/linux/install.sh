#!/usr/bin/env sh
# Build and install KochuKunj for the current user on Linux (no root needed), as a systemd user service.
# Run from the repository root:  sh deploy/linux/install.sh
set -eu

need() { command -v "$1" >/dev/null 2>&1 || { echo "install.sh: $1 is required ($2)"; exit 1; }; }
need cargo "https://rustup.rs"

BIN="$HOME/.local/bin"
SHARE="$HOME/.local/share/kochukunj"
CONF="$HOME/.config/kochukunj"
UNIT="$HOME/.config/systemd/user"

echo "==> Building kochukunj"
cargo build --release -p kochukunj-headless

mkdir -p "$BIN" "$SHARE" "$CONF" "$UNIT"
install -m 0755 target/release/kochukunj "$BIN/kochukunj"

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
#KOCHUKUNJ_ACCOUNT_URL=https://account.example.com
#KOCHUKUNJ_SIGNAL_URL=wss://signal.example.com
# Listen address (keep it on 127.0.0.1; use an SSH tunnel for the web UI)
#KOCHUKUNJ_BIND=127.0.0.1:8787
ENV
  chmod 600 "$CONF/env"
fi

install -m 0644 deploy/linux/kochukunj.service "$UNIT/kochukunj.service"

if command -v systemctl >/dev/null 2>&1 && systemctl --user show-environment >/dev/null 2>&1; then
  systemctl --user daemon-reload
  systemctl --user enable --now kochukunj
  echo "==> KochuKunj is running: systemctl --user status kochukunj"
else
  echo "==> systemd user session not available; start it yourself with: kochukunj serve"
fi

cat <<MSG

Next steps:
  1. Set KOCHUKUNJ_ACCOUNT_URL and KOCHUKUNJ_SIGNAL_URL in $CONF/env, then: systemctl --user restart kochukunj
  2. kochukunj signin --email you@example.com
  3. kochukunj pair            (scan the QR code with the KochuKunj app)
  Keep it running after you log out:  sudo loginctl enable-linger \$USER
  Make sure $BIN is on your PATH.
MSG
