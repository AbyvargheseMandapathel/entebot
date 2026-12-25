#!/bin/sh
# Install KochuKunj on macOS or Linux, for the current user (no root needed):
#
#   curl -fsSL https://raw.githubusercontent.com/AbyvargheseMandapathel/kochukunj/main/scripts/install.sh | sh
#
# It downloads the latest release for this system, checks its SHA-256, installs it under ~/.local,
# runs it in the background (a systemd user service on Linux, a launchd agent on macOS) and prints
# the address to open. Run it again to update.
#
# Options (after `sh -s --` when piped):
#   --version vX.Y.Z   install that release instead of the latest
#   --no-service       install only; start it yourself with `kochukunj serve`
#   --uninstall        stop it and remove the program (your data is kept)
# Environment:
#   KOCHUKUNJ_REPO          GitHub owner/repo to download from (default AbyvargheseMandapathel/kochukunj)
#   KOCHUKUNJ_DOWNLOAD_URL  folder holding the release files, instead of GitHub (mirrors, testing)
set -eu

REPO="${KOCHUKUNJ_REPO:-AbyvargheseMandapathel/kochukunj}"
VERSION=latest
SERVICE=1
UNINSTALL=0
while [ $# -gt 0 ]; do
  case "$1" in
    --version) VERSION="$2"; shift 2 ;;
    --no-service) SERVICE=0; shift ;;
    --uninstall) UNINSTALL=1; shift ;;
    -h|--help) sed -n '2,16p' "$0" 2>/dev/null || true; exit 0 ;;
    *) echo "install.sh: unknown option $1" >&2; exit 2 ;;
  esac
done

say() { printf '\033[1m==>\033[0m %s\n' "$*"; }
die() { printf 'install.sh: %s\n' "$*" >&2; exit 1; }

BIN="$HOME/.local/bin"
SHARE="$HOME/.local/share/kochukunj"
CONF="$HOME/.config/kochukunj"
UNIT="$HOME/.config/systemd/user/kochukunj.service"
PLIST="$HOME/Library/LaunchAgents/com.kochukunj.agent.plist"
URL_FILE="http://127.0.0.1:8787"

case "$(uname -s)" in
  Linux) OS=linux ;;
  Darwin) OS=macos ;;
  MINGW*|MSYS*|CYGWIN*) die "this is Windows: use the PowerShell installer (irm .../scripts/install.ps1 | iex)" ;;
  *) die "unsupported system $(uname -s)" ;;
esac
case "$(uname -m)" in
  x86_64|amd64) ARCH=x64 ;;
  arm64|aarch64) ARCH=arm64 ;;
  *) die "unsupported processor $(uname -m)" ;;
esac

stop_service() {
  if [ "$OS" = linux ] && command -v systemctl >/dev/null 2>&1 && [ -f "$UNIT" ]; then
    systemctl --user disable --now kochukunj >/dev/null 2>&1 || true
  fi
  if [ "$OS" = macos ] && [ -f "$PLIST" ]; then
    launchctl bootout "gui/$(id -u)" "$PLIST" >/dev/null 2>&1 || launchctl unload "$PLIST" >/dev/null 2>&1 || true
  fi
}

if [ "$UNINSTALL" = 1 ]; then
  say "Removing KochuKunj"
  stop_service
  rm -f "$BIN/kochukunj" "$UNIT" "$PLIST"
  rm -rf "$SHARE/web"
  say "Done. Your agents and chats are still in $SHARE (delete that folder to remove them too)."
  exit 0
fi

need() { command -v "$1" >/dev/null 2>&1 || die "$1 is needed"; }
need tar
if command -v curl >/dev/null 2>&1; then fetch() { curl -fsSL "$1" -o "$2"; }
elif command -v wget >/dev/null 2>&1; then fetch() { wget -qO "$2" "$1"; }
else die "curl or wget is needed"; fi
if command -v sha256sum >/dev/null 2>&1; then sha() { sha256sum "$1" | cut -d' ' -f1; }
elif command -v shasum >/dev/null 2>&1; then sha() { shasum -a 256 "$1" | cut -d' ' -f1; }
else die "sha256sum or shasum is needed to check the download"; fi

NAME="kochukunj-$OS-$ARCH"
if [ -n "${KOCHUKUNJ_DOWNLOAD_URL:-}" ]; then BASE="${KOCHUKUNJ_DOWNLOAD_URL%/}"
elif [ "$VERSION" = latest ]; then BASE="https://github.com/$REPO/releases/latest/download"
else BASE="https://github.com/$REPO/releases/download/$VERSION"; fi

TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT
say "Downloading $NAME ($VERSION)"
fetch "$BASE/$NAME.tar.gz" "$TMP/$NAME.tar.gz" || die "could not download $BASE/$NAME.tar.gz (is there a release for this system?)"
fetch "$BASE/$NAME.tar.gz.sha256" "$TMP/sum" || die "could not download the checksum"
want="$(cut -d' ' -f1 < "$TMP/sum")"
got="$(sha "$TMP/$NAME.tar.gz")"
[ "$want" = "$got" ] || die "checksum mismatch: the download is damaged or was changed (expected $want, got $got)"
say "Checksum OK"
tar -xzf "$TMP/$NAME.tar.gz" -C "$TMP"

stop_service
mkdir -p "$BIN" "$SHARE" "$CONF"
install -m 0755 "$TMP/$NAME/kochukunj" "$BIN/kochukunj"
rm -rf "$SHARE/web"
cp -R "$TMP/$NAME/web" "$SHARE/web" # kochukunj looks for ../share/kochukunj/web next to ~/.local/bin
if [ "$OS" = macos ]; then xattr -d com.apple.quarantine "$BIN/kochukunj" 2>/dev/null || true; fi
say "Installed $BIN/kochukunj"

if [ ! -f "$CONF/env" ]; then
  cat > "$CONF/env" <<'ENV'
# Settings for the KochuKunj service (one NAME=value per line). See `kochukunj help`.
#KOCHUKUNJ_BIND=127.0.0.1:8787
#KOCHUKUNJ_ACCOUNT_URL=https://account.example.com
#KOCHUKUNJ_SIGNAL_URL=wss://signal.example.com
ENV
  chmod 600 "$CONF/env"
fi

started=0
if [ "$SERVICE" = 1 ] && [ "$OS" = linux ] && command -v systemctl >/dev/null 2>&1 && systemctl --user show-environment >/dev/null 2>&1; then
  mkdir -p "$(dirname "$UNIT")"
  cat > "$UNIT" <<UNITFILE
[Unit]
Description=KochuKunj agent workspace
After=network-online.target

[Service]
ExecStart=%h/.local/bin/kochukunj serve
EnvironmentFile=-%h/.config/kochukunj/env
Restart=on-failure
RestartSec=3
NoNewPrivileges=true
PrivateTmp=true

[Install]
WantedBy=default.target
UNITFILE
  systemctl --user daemon-reload
  systemctl --user enable --now kochukunj >/dev/null
  started=1
  say "Running as a user service (systemctl --user status kochukunj)"
elif [ "$SERVICE" = 1 ] && [ "$OS" = macos ]; then
  mkdir -p "$(dirname "$PLIST")" "$SHARE"
  cat > "$PLIST" <<PLISTFILE
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>Label</key><string>com.kochukunj.agent</string>
  <key>ProgramArguments</key><array><string>$BIN/kochukunj</string><string>serve</string></array>
  <key>RunAtLoad</key><true/>
  <key>KeepAlive</key><true/>
  <key>StandardOutPath</key><string>$SHARE/kochukunj.log</string>
  <key>StandardErrorPath</key><string>$SHARE/kochukunj.log</string>
</dict></plist>
PLISTFILE
  launchctl bootstrap "gui/$(id -u)" "$PLIST" 2>/dev/null || launchctl load -w "$PLIST"
  started=1
  say "Running as a launchd agent (log: $SHARE/kochukunj.log)"
elif [ "$SERVICE" = 1 ]; then
  say "No systemd user session here: start KochuKunj yourself with: kochukunj serve"
fi

if [ "$started" = 1 ]; then
  i=0
  until fetch "$URL_FILE/api/agents" "$TMP/ping" 2>/dev/null; do
    i=$((i + 1)); [ "$i" -ge 20 ] && { say "KochuKunj is starting; if $URL_FILE does not open, check the log"; break; }
    sleep 0.5
  done
fi

case ":$PATH:" in *":$BIN:"*) ;; *) say "Add $BIN to your PATH to use the kochukunj command: export PATH=\"$BIN:\$PATH\"" ;; esac
cat <<MSG

  KochuKunj is installed. Open $URL_FILE in your browser.

  Next: add a model key (menu → Providers and keys), or pick "Ollama (local models)"
  when you create an agent. Pair your phone from the menu → Pair phone.
  Update: run this installer again.   Remove: … | sh -s -- --uninstall
MSG
