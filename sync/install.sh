#!/bin/bash
# Makes this Linux machine a Squiggle server, and prints the code for the first login.
# Needs the program "notes-server" beside it. Run it as root:
#   sudo bash install.sh [address:port]
# The address is the one of this machine in its private network. Without one, NetBird's is taken.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
unit=/etc/systemd/system/notes-server.service
data=/var/lib/notes
stop() { echo "$1" >&2; exit 1; }

[ "$(id -u)" = 0 ] || stop "Run it as root: sudo bash install.sh"
[ -f "$here/notes-server" ] || stop "The program notes-server is not beside this script"
[ ! -e "$unit" ] || stop "There is a server on this machine already. README.md says how to update it"
[ ! -e "$data" ] || stop "$data is there already. Nothing was changed"
listen=${1:-}
if [ -z "$listen" ]; then
  ip=$(ip -4 -o addr show wt0 2>/dev/null | awk '{ sub("/.*", "", $4); print $4; exit }')
  [ -n "$ip" ] || stop "NetBird was not found. Name the private address of this machine: sudo bash install.sh 192.168.1.5:8484"
  listen=$ip:8484
fi

install -m 755 "$here/notes-server" /usr/local/bin/notes-server
/usr/local/bin/notes-server --version
id notes >/dev/null 2>&1 || useradd --system --home-dir "$data" --shell /usr/sbin/nologin notes
install -d -m 700 -o notes -g notes "$data"
web=
if [ -d "$here/web" ]; then
  install -d -m 755 /usr/local/share/squiggle-web
  cp -r "$here/web/." /usr/local/share/squiggle-web/
  chmod -R a+rX /usr/local/share/squiggle-web
  web=" --web /usr/local/share/squiggle-web"
fi
cat > "$unit" <<UNIT
[Unit]
Description=Notes sync server
After=network-online.target netbird.service
Wants=network-online.target

[Service]
User=notes
ExecStart=/usr/local/bin/notes-server --data $data serve --listen $listen$web
Restart=always
RestartSec=5
UMask=0077
MemoryMax=512M
NoNewPrivileges=yes
ProtectSystem=strict
ProtectHome=yes
PrivateTmp=yes
PrivateDevices=yes
ReadWritePaths=$data

[Install]
WantedBy=multi-user.target
UNIT
systemctl daemon-reload
systemctl enable --now notes-server
for _ in $(seq 20); do
  if curl -fsS "http://$listen/health" >/dev/null 2>&1; then
    echo
    echo "The server runs. In Squiggle, choose \"I have a server: log in\" and enter:"
    echo "  Server address: $listen"
    echo "  Code:           $(runuser -u notes -- /usr/local/bin/notes-server --data "$data" account code 2>/dev/null)"
    exit 0
  fi
  sleep 0.5
done
stop "The server did not answer. Its messages: journalctl -u notes-server"
