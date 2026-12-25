#!/bin/sh
# Deploy KochuKunj to an Instabox cloud machine (instabox.sh) and connect your phone to it:
#
#   sh scripts/deploy-instabox.sh --email you@example.com --account-url https://… --signal-url wss://…
#
# It creates a machine, installs KochuKunj there with the one-line installer and runs it as a service on the
# machine's own 127.0.0.1: no port is published and there is no web address to protect. You use it from
# the KochuKunj phone app, which reaches it end to end encrypted through KochuKunj Remote (the account and Signal
# servers in deploy/). The script signs the machine in (you type the emailed code here) and shows the QR
# code to scan.
#
# Needs the Instabox CLI signed in (`npx instabox@latest sh`, or INSTABOX_API_KEY set for no browser).
# Options (after `sh -s --` when piped):
#   --email EMAIL        your KochuKunj Remote account (required unless --remove)
#   --account-url URL    your account server  (or KOCHUKUNJ_ACCOUNT_URL)
#   --signal-url URL     your Signal server   (or KOCHUKUNJ_SIGNAL_URL)
#   --name NAME          machine name (default kochukunj)
#   --version vX.Y.Z     KochuKunj release to install (default latest)
#   --pair               only show a new pairing QR code for an existing machine
#   --remove             delete the machine
set -eu

NAME=kochukunj
VERSION=latest
EMAIL=""
ACCOUNT_URL="${KOCHUKUNJ_ACCOUNT_URL:-}"
SIGNAL_URL="${KOCHUKUNJ_SIGNAL_URL:-}"
MODE=deploy
REPO="${KOCHUKUNJ_REPO:-AbyvargheseMandapathel/kochukunj}"
while [ $# -gt 0 ]; do
  case "$1" in
    --email) EMAIL="$2"; shift 2 ;;
    --account-url) ACCOUNT_URL="$2"; shift 2 ;;
    --signal-url) SIGNAL_URL="$2"; shift 2 ;;
    --name) NAME="$2"; shift 2 ;;
    --version) VERSION="$2"; shift 2 ;;
    --pair) MODE=pair; shift ;;
    --remove) MODE=remove; shift ;;
    -h|--help) sed -n '2,21p' "$0" 2>/dev/null || true; exit 0 ;;
    *) echo "deploy-instabox.sh: unknown option $1" >&2; exit 2 ;;
  esac
done
say() { printf '\033[1m==>\033[0m %s\n' "$*"; }
die() { printf 'deploy-instabox.sh: %s\n' "$*" >&2; exit 1; }

if command -v instabox >/dev/null 2>&1; then IB="instabox"
elif command -v npx >/dev/null 2>&1; then IB="npx -y instabox@latest"
else die "the Instabox CLI is needed: npm install -g instabox (Node.js), then sign in: npx instabox@latest sh"; fi
KOCHUKUNJ='$HOME/.local/bin/kochukunj'
on_box() { $IB exec "$NAME" -- sh -lc "$1"; }

pair() {
  say "Pairing code for your phone (open the KochuKunj app → Pair, and scan it):"
  on_box "$KOCHUKUNJ pair --light"
}

case "$MODE" in
  remove) say "Deleting the Instabox machine $NAME"; $IB rm "$NAME"; exit 0 ;;
  pair) pair; exit 0 ;;
esac

[ -n "$EMAIL" ] || die "--email is needed: the KochuKunj Remote account your phone uses"
[ -n "$ACCOUNT_URL" ] && [ -n "$SIGNAL_URL" ] || die "--account-url and --signal-url are needed: your KochuKunj Remote servers (see deploy/README.md)"

# Runs once on the new machine. The installer checks the download's SHA-256 itself. KochuKunj stays on 127.0.0.1.
SETUP="$(mktemp)"
trap 'rm -f "$SETUP"' EXIT
cat > "$SETUP" <<SETUPFILE
#!/bin/sh
set -eu
mkdir -p "\$HOME/.config/kochukunj"
printf 'KOCHUKUNJ_ACCOUNT_URL=%s\nKOCHUKUNJ_SIGNAL_URL=%s\n' '$ACCOUNT_URL' '$SIGNAL_URL' > "\$HOME/.config/kochukunj/env"
chmod 600 "\$HOME/.config/kochukunj/env"
curl -fsSL https://raw.githubusercontent.com/$REPO/main/scripts/install.sh | KOCHUKUNJ_REPO=$REPO sh -s -- --version $VERSION
# Keep the user service running without a login session, and after the machine restarts.
sudo loginctl enable-linger "\$(id -un)" 2>/dev/null || true
if ! curl -fsS http://127.0.0.1:8787/api/agents >/dev/null 2>&1; then
  # No systemd user session here: run it in the background, and again at every boot.
  set -a; . "\$HOME/.config/kochukunj/env"; set +a
  nohup "\$HOME/.local/bin/kochukunj" serve >"\$HOME/kochukunj.log" 2>&1 &
  (crontab -l 2>/dev/null; echo "@reboot set -a; . \$HOME/.config/kochukunj/env; \$HOME/.local/bin/kochukunj serve >>\$HOME/kochukunj.log 2>&1") | crontab - 2>/dev/null || true
fi
SETUPFILE

say "Creating the Instabox machine $NAME and installing KochuKunj on it"
$IB create --name "$NAME" --setup-file "$SETUP"

say "Waiting for KochuKunj to start on the machine"
i=0
until on_box "curl -fsS http://127.0.0.1:8787/api/agents" >/dev/null 2>&1; do
  i=$((i + 1)); [ "$i" -ge 30 ] && die "KochuKunj did not start. Its log: $IB exec $NAME -- sh -lc 'cat ~/kochukunj.log; journalctl --user -u kochukunj -n 50'"
  sleep 2
done

say "Signing the machine in to KochuKunj Remote as $EMAIL"
on_box "$KOCHUKUNJ signin --email '$EMAIL' --account-url '$ACCOUNT_URL' --signal-url '$SIGNAL_URL' --no-wait"
printf 'Code from the email: '
read -r CODE </dev/tty || die "no code typed"
on_box "$KOCHUKUNJ signin --email '$EMAIL' --code '$CODE'"

pair

cat <<MSG

  KochuKunj is running on Instabox ($NAME) with no public address: only your paired phone reaches it,
  end to end encrypted. Use the KochuKunj app.

  On the free plan the machine pauses after 30 idle minutes; start it again with: $IB start $NAME
  Another phone:  sh scripts/deploy-instabox.sh --name $NAME --pair
  Update KochuKunj:    $IB exec $NAME -- sh -lc 'curl -fsSL https://raw.githubusercontent.com/$REPO/main/scripts/install.sh | sh'
  Remove:         sh scripts/deploy-instabox.sh --name $NAME --remove
MSG
