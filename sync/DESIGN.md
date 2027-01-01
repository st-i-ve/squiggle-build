# Sync: how it works and why

Goal: the notes on each device are complete and always usable. A small server of your own keeps the
devices in step, keeps old versions, and lets Claude read and write. Nothing goes to anyone else.

## The parts

| Part | Job |
| --- | --- |
| `notes-sync` | The shared rules: merging, the sync steps, the notes folder. No screen, no Windows code. |
| `notes-server` | One program, one data folder (SQLite and a folder of attachments). |
| `notes` | The command line for people and Claude. Talks to the server, keeps no copy. |
| `slint/src/sync.rs` | The app's background thread. Off until an address and token are set. |

## Data

Three kinds of things are synced, each with its own version number that goes up by one per change:

- **meta**: one small record per page: title, icon, parent, place in the list, in the Trash or not.
- **page**: the blocks of one page, as the app's own JSON.
- **file**: pictures and attachments. Named by the SHA-256 of their content, so they never change.

Pages, blocks, table rows and table columns have random 128-bit ids. Rows, properties and options of
a database have random numbers below a billion. Two devices can create things offline without
agreeing on anything first. If two database rows still get the same number, the merge gives one of
them a new one and keeps both.

What stays on one device: which page is open, open branches, sidebar, favourites, the password.

## Protocol

Plain HTTP with JSON, inside NetBird, which encrypts it. Each device has a token.

- `GET /v1/changes?after=N`: what changed since N. Asked every 5 seconds and after every save.
- `GET /v1/item/<kind>/<id>`: one page or meta record, also in an older version.
- `PUT /v1/item/<kind>/<id>`: "I changed version 7 into this". If the server still has 7, it becomes
  8. If not, the server refuses; the device fetches the newer one, merges and tries again.
- `PUT /v1/items` and `PUT /v1/items/wanted`: up to 200 of them in one request, taken in the order
  they were sent. What is wrong with one is the answer to that one only. An answer about many can be
  shorter than the question; the rest is asked again. Older servers do not have these (`batch` in
  the hello is 0) and get everything one by one.
- `GET`, `PUT /v1/file/<name>`, six at the same time, `/v1/history/...`, `/v1/search`, `/v1/hello`, and `/health`.

So the server never merges. It only makes sure that every version was made from the one before it.
All merging is in one tested function, which runs on the device that arrives second.

## Many at once

Over a distance every question costs the time there and back, however small it is: 2,700 things one
by one took ten minutes over a line of 130 ms, most of it waiting. So a round takes all pages as far
as they get without the server, then asks everything in one go, and each page goes on from there. The
rules for one page are the same as before, also when an answer is lost: a push has its number.

Records are sent parents first, so that no device sees a page before the one it is in. If one has to
wait for its picture, those after it wait, too.

## Merging

A device keeps the last version it had in common with the server (the *base*). The merge compares
the base with the local and the server's version:

| What happened on the two sides | Result |
| --- | --- |
| Different blocks, rows, cells, columns changed | Both changes |
| Different words of the same paragraph | Both changes |
| Both added text at the same spot | Both texts, one after the other |
| Both changed the same words differently | Yours stays; the other version is put right below it, under a note that says so |
| One deleted a block, row or column, the other edited it | It stays, with the edit |
| One moved a block, the other edited it | Moved and edited |
| Both moved the same block | The server's place |
| Both changed the same number, date or choice in a cell | Yours stays in the cell; a note below the table gives the other value |
| Both changed how something looks (colour, width, sorting) | Yours |
| One moved a page to the Trash, the other edited it | In the Trash, with the edit |
| One deleted a page for good, the other edited it | Back in the Trash, with the edit |
| Two pages were each put inside the other | The app moves one of them to the top level |

## What can go wrong

| Case | What happens |
| --- | --- |
| No network | The app works as always. Everything is sent later, however long that takes. |
| The reply to a push is lost | Each push has a random number, stored before it is sent. Sent again, the server recognises it and answers "that is version 8". Nothing is applied twice. |
| Crash while a merge is being saved | Page files carry a mark that says which merge they contain. After a restart the device knows whether to do it again. |
| You type while a merge arrives | The merge is merged once more with what you typed, in memory, in one step. |
| Server restored from a backup | The backup has no server number, so the server gets a new one. Devices notice, forget their bases and join both sides without deleting anything. Deleted blocks can come back; text cannot vanish. |
| Token of a lost PC | Revoke it on the server. The notes on that PC stay there. |
| A page or file is too big | It stays local, and the app says so. The rest syncs. |
| Clocks differ | Clocks are only shown in the history, never used to decide. |

## Old versions

Every edit from the command line, every edit by another device and every edit that removes a good
part of a page keeps the version before it. While one device keeps typing, one version per 10 minutes
is kept. After 90 days, one per day. Restoring an old version is a new edit, so it can be undone too.
Pages deleted for good stay on the server for 30 days, then they are removed, history included.

## Security

- The server refuses to start on an address that is not private, unless told `--allow-public`.
  The app and `notes` refuse to connect to an address that is not private, use no proxy and follow
  no redirects. So a wrong name cannot send notes out to the internet.
- Tokens are 256 random bits. The server stores only their SHA-256. That is enough for random
  tokens; slow hashes are for passwords people choose. A token can be read-only, and can be revoked.
- The app and `notes` keep the token in a file only the user can read. It is never an argument.
- **Not protected:** the notes are plain text on the PC and on the server. Whoever controls the server
  or a device with a token can read all of them. There is no end-to-end encryption, because then the
  server could not search, and Claude needs to read anyway.
- No telemetry, no other addresses, no updates by itself.

## Rejected

- **CRDT crates (yrs, loro, automerge).** They merge without a server. We have one. The app's
  editor replaces blocks and has its own undo, so every edit would have to be translated into CRDT
  operations and back, with a second, unreadable copy of each page. And when two people change the
  same word they mix the letters silently, where we want to show both.
- **A version per block with a log of block edits.** Saves traffic, but a split or a move touches
  several blocks, so the server would need transactions, order keys and tombstones. Merging whole
  pages by block id gives the same result with a server that knows almost nothing.
- **Last writer wins, or conflict copies of whole pages.** Loses text, or leaves the work to you.
- **Syncthing, git, CouchDB.** Moves files but cannot merge blocks; or is a bigger thing to run.

The price: a change sends the whole page, usually a few kilobytes. A database of 10,000 rows is a few
megabytes per pause in typing, fine on a normal connection but not elegant.
