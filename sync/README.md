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

Put `notes-server`, `install.sh` and, for the version in the browser, the folder `web` into one folder on the server. Then:

```
sudo bash install.sh
```

It makes the user, the data folder and the service, and ends with the address and a code. Enter both in Squiggle, with an email and a password of your choice: that makes your account. Where NetBird is not in use, name the private address: `sudo bash install.sh 192.168.1.5:8484`.

### The same by hand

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

There is one account: an email and a password, the same on every device. The password never leaves the place where it is typed. The server keeps something to check it with (OPAQUE, RFC 9807), which is not the password and not a plain hash of it. The notes themselves are not encrypted on the server, because search and the command `notes` read them there.

- A PC that has notes and is connected already: Settings > Account > "Use this account everywhere". Add the email and type the password of the app once.
- A new PC: "I have a server: log in" on the first page. It asks for the address, the email and the password, and brings the notes.
- A browser: open the address of the server and log in.
- A server without an account asks for a code: `sudo runuser -u notes -- notes-server --data /var/lib/notes account code`. It is good for one day and for one account.

A new password in the settings of the app is the new one everywhere. Devices that are connected stay connected: `token revoke` shuts them out. Forgotten password: `account remove` on the server, then make the account again from a PC that is connected. The notes stay.

Every device gets a token of its own when it logs in. The server only keeps a hash of it.

- The command `notes`: `sudo runuser -u notes -- notes-server --data /var/lib/notes token add claude` prints a token once. Then on that machine:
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
