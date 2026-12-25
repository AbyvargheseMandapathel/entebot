#!/bin/sh
# Prepares a Linux machine for customer containers: the Docker network and its firewall. Run it as root, from a clone
# of this repository. Safe to repeat.
set -eu
[ "$(id -u)" = 0 ] || { echo "Run this as root." >&2; exit 1; }
here=$(cd "$(dirname "$0")" && pwd)
for c in docker iptables iptables-restore systemctl; do command -v "$c" >/dev/null || { echo "$c is needed." >&2; exit 1; }; done

if ! docker network inspect kochukunj-hosted >/dev/null 2>&1; then
  docker network create --driver bridge --opt com.docker.network.bridge.name=br-kochukunj --opt com.docker.network.bridge.enable_icc=false kochukunj-hosted >/dev/null
  echo "Made the Docker network kochukunj-hosted."
fi
install -m 0755 "$here/firewall.sh" /usr/local/sbin/kochukunj-firewall
install -m 0644 "$here/kochukunj-firewall.service" /etc/systemd/system/kochukunj-firewall.service
systemctl daemon-reload
systemctl enable kochukunj-firewall.service
systemctl restart kochukunj-firewall.service
echo "The firewall is on."

docker info --format '{{.SecurityOptions}}' | grep -q userns || echo "Advice: turn on userns-remap in /etc/docker/daemon.json (see deploy/hosting/README.md)."
root=$(docker info --format '{{.DockerRootDir}}')
if [ "$(stat -f -c %T "$root")" != xfs ] || ! findmnt -no OPTIONS -T "$root" | grep -Eq 'prjquota|pquota'; then
  echo "Advice: $root is not on XFS with pquota, so disk limits will not work (see deploy/hosting/README.md)."
fi
