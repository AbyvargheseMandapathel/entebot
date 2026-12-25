#!/bin/sh
# Network rules for customer containers. They may reach the internet and nothing else: not this machine, not each
# other, not private networks or the cloud's metadata address, and not mail servers (port 25).
# Installed as /usr/local/sbin/kochukunj-firewall and run after every start of Docker. Safe to repeat.
#
# /etc/kochukunj/deny may list more IPv4 addresses or ranges to block, one per line: for example your other
# servers, when they trust this machine's address.
set -eu
BRIDGE=br-kochukunj
DENY=${KOCHUKUNJ_DENY:-/etc/kochukunj/deny}
no="-j REJECT --reject-with icmp-admin-prohibited"

rules() {
  echo "*filter"
  echo ":KOCHUKUNJ-OUT - [0:0]"
  echo ":KOCHUKUNJ-HOST - [0:0]"
  for r in 0.0.0.0/8 10.0.0.0/8 100.64.0.0/10 127.0.0.0/8 169.254.0.0/16 172.16.0.0/12 192.0.0.0/24 192.168.0.0/16 198.18.0.0/15 224.0.0.0/3; do
    echo "-A KOCHUKUNJ-OUT -d $r $no"
  done
  if [ -f "$DENY" ]; then
    sed 's/#.*//' "$DENY" | tr -d ' \t\r' | while read -r r; do
      [ -n "$r" ] || continue
      case $r in *[!0-9./]*) echo "$DENY: $r is not an IPv4 address or range" >&2; exit 1 ;; esac
      echo "-A KOCHUKUNJ-OUT -d $r $no"
    done
  fi
  echo "-A KOCHUKUNJ-OUT -p tcp --dport 25 $no"
  echo "-A KOCHUKUNJ-HOST $no"
  echo "COMMIT"
}

# One atomic change: the chains are never seen empty or half filled.
all=$(rules)
printf '%s\n' "$all" | iptables-restore --wait --noflush
iptables --wait -N DOCKER-USER 2>/dev/null || true
# First in line, also when another tool has put rules in front since the last run.
first() {
  [ "$(iptables --wait -S "$1" 1 2>/dev/null)" = "-A $1 -i $BRIDGE -j $2" ] && return
  iptables --wait -I "$1" 1 -i "$BRIDGE" -j "$2"
  while iptables --wait -S "$1" | sed 1,2d | grep -qxF -- "-A $1 -i $BRIDGE -j $2"; do
    n=$(iptables --wait -S "$1" | sed 1d | grep -nxF -- "-A $1 -i $BRIDGE -j $2" | tail -n 1 | cut -d: -f1)
    [ "$n" -gt 1 ] || break
    iptables --wait -D "$1" "$n"
  done
}
first DOCKER-USER KOCHUKUNJ-OUT
first INPUT KOCHUKUNJ-HOST
