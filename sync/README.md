# Sync

Keeps the notes in step between your own devices, over your own server. How it works: DESIGN.md.

| Folder | What |
| --- | --- |
| `notes-sync` | What the app, the server and the command share |
| `notes-server` | The server: one program, one data folder |
| `notes-cli` | The command `notes` for Claude sessions and people |
| `skill/notes` | Tells Claude how to use the command. Not installed by itself |

Tests: `cargo test --workspace` in this folder.

## Set up the server

On the server, as root. `100.x.y.z` is its own NetBird address (`netbird status`).

1. Copy the program and make a user and a folder that only it can read:
   ```
   install -m 755 notes-server /usr/local/bin/
   useradd --system --home-dir /var/lib/notes --shell /usr/sbin/nologin notes
   install -d -m 700 -o notes -g notes /var/lib/notes
   ```
2. Make `/etc/systemd/system/notes-server.service`:
   ```
   [Unit]
   Description=Notes sync server
   After=network-online.target netbird.service
   Wants=network-online.target

   [Service]
   User=notes
   ExecStart=/usr/local/bin/notes-server --data /var/lib/notes serve --listen 100.x.y.z:8484
   Restart=always
   RestartSec=5
   UMask=0077
   MemoryMax=512M
   NoNewPrivileges=yes
   ProtectSystem=strict
   ProtectHome=yes
   PrivateTmp=yes
   PrivateDevices=yes
   ReadWritePaths=/var/lib/notes

   [Install]
   WantedBy=multi-user.target
   ```
3. Start it: `systemctl daemon-reload && systemctl enable --now notes-server`
4. Check it from another NetBird machine: `curl http://100.x.y.z:8484/health`

It refuses to listen on a public address. If a firewall is on, allow port 8484 on the NetBird interface only (often `wt0`): `ufw allow in on wt0 to any port 8484 proto tcp`.

## Connect a device

Every device gets its own token. It is shown once, and the server only keeps a hash of it.

- The app: `sudo runuser -u notes -- notes-server --data /var/lib/notes token add PC`, then paste the address and the token into the app under "Sync".
- A browser: set a name and a password once, with `sudo runuser -u notes -- notes-server --data /var/lib/notes login set <name>`. It asks for the password and does not show it. Every browser that logs in with them becomes a device of its own in `token list`, such as "Chrome on Windows". A new password does not shut out browsers that are connected: `token revoke` does.
- The command `notes`: make a token the same way, then on that machine:
  ```
  install -d -m 700 ~/.config/notes
  echo 100.x.y.z:8484 > ~/.config/notes/address
  (umask 077; cat > ~/.config/notes/token)     # paste the token, Enter, Ctrl+D
  notes status
  ```
  `--read-only` makes a token that can only read.

`token list` shows all devices and `token revoke PC` shuts one out at once. Its own copy of the notes stays on it.

## Back up

```
runuser -u notes -- notes-server --data /var/lib/notes backup /var/lib/notes/backup-1
```

This works while the server runs. The folder is complete: to go back, stop the server and start it with `--data` on a copy of that folder. Devices notice, and join what they have with it; nothing is deleted.

## Update or remove

Update: stop the service, replace `/usr/local/bin/notes-server`, start it. Keep the old program until the new one runs.

Remove: `systemctl disable --now notes-server`, then delete the unit, the program and, only if no longer needed, `/var/lib/notes`. The app works on without a server.
