#!/bin/sh
# Deploy Ente to an Instabox cloud machine (instabox.sh) in one command:
#
#   sh scripts/deploy-instabox.sh                 # or: curl -fsSL <raw url>/scripts/deploy-instabox.sh | sh
#
# It creates a machine, installs Ente there with the one-line installer, runs it as a service and publishes
# it as a PRIVATE (token-gated) HTTPS link, which it prints. Ente's API has no login of its own (it trusts
# that only you can reach it), so the link is always private: anyone holding it controls your agents.
#
# Needs the Instabox CLI signed in (`npx instabox@latest sh`, or INSTABOX_API_KEY set for no browser).
# Options (after `sh -s --` when piped):
#   --name NAME        machine name (default ente)
#   --version vX.Y.Z   Ente release to install (default latest)
#   --remove           delete the machine (asks Instabox to confirm by name)
set -eu

NAME=ente
VERSION=latest
REMOVE=0
REPO="${ENTE_REPO:-AbyvargheseMandapathel/entebot}"
PORT=8787
while [ $# -gt 0 ]; do
  case "$1" in
    --name) NAME="$2"; shift 2 ;;
    --version) VERSION="$2"; shift 2 ;;
    --remove) REMOVE=1; shift ;;
    -h|--help) sed -n '2,17p' "$0" 2>/dev/null || true; exit 0 ;;
    *) echo "deploy-instabox.sh: unknown option $1" >&2; exit 2 ;;
  esac
done
say() { printf '\033[1m==>\033[0m %s\n' "$*"; }
die() { printf 'deploy-instabox.sh: %s\n' "$*" >&2; exit 1; }

if command -v instabox >/dev/null 2>&1; then IB="instabox"
elif command -v npx >/dev/null 2>&1; then IB="npx -y instabox@latest"
else die "the Instabox CLI is needed: npm install -g instabox (Node.js), then sign in with: instabox login"; fi

if [ "$REMOVE" = 1 ]; then
  say "Deleting the Instabox machine $NAME"
  $IB rm "$NAME"
  exit 0
fi

# Runs once on the new machine, as its user. The installer checks the download's SHA-256 itself.
SETUP="$(mktemp)"
trap 'rm -f "$SETUP"' EXIT
cat > "$SETUP" <<SETUPFILE
#!/bin/sh
set -eu
mkdir -p "\$HOME/.config/ente"
# Listen on the machine's network too, so Instabox's port proxy reaches it (only the private link is exposed).
printf 'ENTE_BIND=0.0.0.0:$PORT\n' > "\$HOME/.config/ente/env"
chmod 600 "\$HOME/.config/ente/env"
curl -fsSL https://raw.githubusercontent.com/$REPO/main/scripts/install.sh | ENTE_REPO=$REPO sh -s -- --version $VERSION
# Keep the user service running without a login session, and after the machine restarts.
sudo loginctl enable-linger "\$(id -un)" 2>/dev/null || true
if ! curl -fsS http://127.0.0.1:$PORT/api/agents >/dev/null 2>&1; then
  # No systemd user session here: run it in the background, and again at every boot.
  nohup "\$HOME/.local/bin/ente" serve --bind 0.0.0.0:$PORT >"\$HOME/ente.log" 2>&1 &
  (crontab -l 2>/dev/null; echo "@reboot \$HOME/.local/bin/ente serve --bind 0.0.0.0:$PORT >>\$HOME/ente.log 2>&1") | crontab - 2>/dev/null || true
fi
SETUPFILE

say "Creating the Instabox machine $NAME (Debian, 4 vCPU / 8 GiB) and installing Ente on it"
$IB create --name "$NAME" --setup-file "$SETUP"

say "Waiting for Ente to answer on the machine"
i=0
until $IB exec "$NAME" -- curl -fsS "http://127.0.0.1:$PORT/api/agents" >/dev/null 2>&1; do
  i=$((i + 1)); [ "$i" -ge 30 ] && die "Ente did not start. See the log: $IB exec $NAME -- cat ~/ente.log (or journalctl --user -u ente)"
  sleep 2
done

say "Publishing it as a private HTTPS link"
LINK="$($IB port publish "$NAME" "$PORT" --name ente --private | grep -Eo 'https://[^ ]+' | head -1)"
[ -n "$LINK" ] || die "could not publish port $PORT; try: $IB port publish $NAME $PORT --private"

cat <<MSG

  Ente is running on Instabox:  $LINK

  That link includes a secret token: anyone who has it controls your agents. Keep it to yourself.
  On the free plan the machine pauses after 30 idle minutes; opening the link wakes it.
  Update:  $IB exec $NAME -- sh -c 'curl -fsSL https://raw.githubusercontent.com/$REPO/main/scripts/install.sh | sh'
  Remove:  sh scripts/deploy-instabox.sh --remove
MSG
