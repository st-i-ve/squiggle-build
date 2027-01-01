# Slint version of the notes speed test

Pure Rust and Slint 1.19.1, no web view. It grew from the speed test into a small notes app: pages
in a sidebar, blocks, tables, databases and whiteboards, a local lock. `../FEATURES.md` lists them all.
GitHub builds and tests it.

## Build and test (Windows, MSVC)

Rust 1.95 or newer. Run in this folder, with `../shared/doc.json` in place:

```
rustup update stable
cargo test -p notes-model
cargo build --release
target\release\notes-speedtest-slint.exe --bench bench.json
```

- The first build downloads crates and a prebuilt Skia library from GitHub (`rust-skia`). If that
  download fails, the build tries to compile Skia itself, which needs LLVM and takes far longer.
- There is no `Cargo.lock` yet. Keep the one the first build writes.
- It is a GUI program: PowerShell does not wait for it. Use
  `Start-Process -Wait -PassThru` and read `ExitCode`.
- `--renderer skia|skia-opengl|skia-software|femtovg|software` picks the renderer. Default: `skia`.

**Ship:** `notes-speedtest-slint.exe`. It needs the Visual C++ runtime, which not every PC has.
Check with `dumpbin /dependents`, and put the DLLs it names (`vcruntime140.dll`,
`vcruntime140_1.dll`, `msvcp140.dll`) beside it. The matching prebuilt Skia has no static-runtime
version, so building the runtime in would mean compiling Skia. Fonts and icons are inside the .exe.
Hand on `NOTICE` and `licenses/` with it.

## How it works

| File | Job |
| --- | --- |
| `notes-model/` | Blocks, nesting, undo, Markdown, code colours, tables, databases, the page tree, load and save. No screen code. Has the tests. |
| `src/layout.rs` | Lays out one block with parley: line breaks, caret, hit testing, selection boxes. |
| `src/editor.rs` | Input in, visible blocks out. Scrolling, menus, keys, mouse, drag. |
| `src/table.rs`, `src/database.rs` | Place tables and databases. |
| `src/shell.rs`, `src/store.rs` | Sidebar, Trash, search; the files on disk. |
| `src/media.rs`, `src/login.rs` | Pictures and files from the PC; the password. |
| `src/welcome.rs`, `ui/login.slint`, `ui/splash.slint`, `ui/logo.slint` | The opening screen, the login page and the logo, brought over from BlendFleet. Its colour is `mark` in `ui/theme.slint`; `shared/make_icon.py` draws the icons from both. |
| `src/main.rs`, `src/bench.rs` | Start, callbacks, frames, saving; the hands-free test. |
| `ui/` | Draws what it is given. `theme.slint` has every colour, time and curve. |

**Editing formatted text.** Slint's `StyledText` can show and select formatted text but has no
caret and cannot edit; `TextInput` edits plain text only. So we lay text out ourselves with parley,
the crate and version Slint draws with, and give Slint each piece as a plain `Text`. Formatting is
always visible, and selection runs across blocks. What this gives up:

- **Screen readers** hear each visible block's text, but not the caret, selection or edits.
- **Input methods** (Chinese, Japanese, accents) work through a small hidden text input at the
  caret. Text being composed is drawn over the page, not in line with it, and the input method
  cannot see the surrounding text.
- **Right-to-left text**: arrow keys and mixed lines will not be right.

**Only visible blocks cost anything.** Blocks within 240 px of the screen are laid out. The rest
are one height number each, guessed until they first come near.

**Renderer.** Skia on Direct3D 12. On an i7-8650U (UHD 620) we expect it to be the best mix of
speed, text quality and safety: Direct3D is what Intel's Windows drivers are used for most, and
Skia falls back to the CPU if it cannot start. FemtoVG needs OpenGL, which is weaker on Windows and
missing in remote sessions. This is a judgement, not a measurement: try all five with `--bench`.

**A letter drawn wrong.** One triangle of a letter's rectangle was missing in a screenshot. Our code
only hands Slint whole strings, so the cause is below it: Slint or Skia on Direct3D 12, or the
graphics driver. Which one is not known. Compare `--renderer skia-opengl` with the default.

**Files.** The first workspace is in `%APPDATA%\notes-speedtest-slint`: `library.json` (page tree, icons,
Trash), `pages\<id>.json`, `files\` (copies of pictures and files), `account.json`. Changes are
written 0.8 s after the last edit, on Ctrl+S and on closing, each to a second file that is then
swapped in. The first start takes `page.json` of version 0.1 as its first page and never changes
that file. A file that cannot be read is left alone. A second window saves nothing. `--bench`
reads and writes none of this, and shows no login.

**Workspaces** (`src/spaces.rs`, `notes-model/src/spaces.rs`). Each other workspace is a folder like the
first one, in `workspaces\<id>` inside it. For all of them, in the first folder: `spaces.json` (names,
pictures, which one opens at the start), `pictures\`, `account.json` and `settings.json`. A process only ever
has one workspace. Going to another one starts the program again with `--space <id> --handed yes`; the old
window saves first, hands over its place and the stored password hash through a pipe, and ends once the new
one has drawn its first frame. If that does not happen within 30 s, the new one is ended and the old one says
so and stays. Removing a workspace only marks it; its folder goes when it is deleted for good, after a
question. If `spaces.json` is lost, folders that are found get into the list again. A backup and syncing are
about one workspace.

**Around the pages** (`src/workspace/`). Settings, tabs, two pages side by side, peek, journal, the
list of all pages, collections and backup. Only one copy of a page can be edited: the page beside it
and the peek are copies to look at, and a click in the page beside swaps the two. Undo and unsaved
changes belong to the page, so closing a tab loses nothing. Their files lie beside `library.json`:
`settings.json`, `tabs.json`, `collections.json`. The day of a journal page is `journal` in its page
file. A backup is a plain .zip of all this for one workspace, without `account.json`; restoring never writes over a
page that is here.

**Light and dark.** Every colour is in `ui/theme.slint`, or in `Palette` in `src/layout.rs` for the
text of pages. A colour written anywhere else will be wrong in one of the two themes.

**The password locks the app, not the notes.** The page files are plain text, and deleting
`account.json` removes the lock; that is also the way out if the password is forgotten or the file
is damaged. "Continue without an account" is remembered; the About box can add a password later.

**Network.** Only two things use it, and only after you set them up: syncing with your own server, and
Unsplash for covers, which gets your access key and the words you search for. Bookmarks are plain cards and fetch nothing. A click on a link or bookmark hands the
address to the browser: only `http`, `https` and `mailto`. Common document types open in their own
program, any other file is only shown in its folder.

**Keys.** Typing `/` opens the block menu. Markdown works while typing: `# ` to `###### `, `- `,
`1. `, `[] `, `> `, three backticks, `---`, `**bold**`, `*italic*`, `~~strike~~`, backticks for code,
`[text](address)`, `$x^2$` and a space for an equation in the line, `$$` and a space for one on its
own.

| Keys | |
| --- | --- |
| Ctrl+B, I, U, E, Ctrl+Shift+S | Bold, italic, underline, code, strike |
| Tab, Shift+Tab | Nest, un-nest |
| Alt+Up, Alt+Down, Ctrl+D | Move or duplicate blocks |
| Escape | Select the whole block; then Ctrl+C, Ctrl+X or Delete |
| Shift+Enter, Ctrl+Enter | Line break; paragraph below, the way out of code |
| Ctrl+Z, Ctrl+Y or Ctrl+Shift+Z | Undo, redo |
| Ctrl+K or Ctrl+P, Ctrl+N, Ctrl+\ | Search, new page, sidebar |
| Ctrl+T, Ctrl+W, Ctrl+Shift+T, Ctrl+Tab | New tab, close, open again, next tab |
| F7, F6 | Second page beside this one, go to the other side |
| Ctrl+J, Ctrl+Shift+J, Ctrl+Shift+A | Today's page, calendar, all pages |
| Ctrl+, | Settings, with a list of all keys |
| Ctrl+click | Opens a link; a link to a page opens in a new tab |
| Shift+click | Shows the page behind a link without leaving yours |
| Ctrl+F, Ctrl+H, F3, Shift+F3 | Find in the page, replace, next, previous |
| Ctrl+Shift+O, L, I | Outline, links, tags and details |
| Ctrl+Shift+M, Ctrl+Shift+F | Comment on the selected text, footnote |
| Ctrl+Shift+N | New page from a template |
| Ctrl+Shift+E | Equation in the line, also from selected LaTeX |
| Menu or Shift+F10 | Menu of the block |
| Shift+wheel | Sideways in long lines of code |
| In a selected PDF: Page up, Page down, +, -, 0 | Page, zoom, full width |

**Equations, diagrams, PDF.** `notes-render` draws them on threads of its own; the page never waits.
LaTeX is laid out by RaTeX as KaTeX does it, Mermaid by mermaid-rs-renderer, PDF pages by hayro.
Source that is not finished or wrong stays visible with a line about what is wrong. There are limits
on length, pages, pixels and time, and a crash in one of these crates only fails that picture. There
is no limit on memory, so a file made to do harm could use a lot of it. Not there: searching and
copying text in a PDF, Chinese, Japanese and Korean letters in equations. In sequence diagrams a note
right beside a loop is drawn inside its frame.

**Audio, video, link cards.** A sound plays in the page through Windows (`src/player.rs`). A film opens
in the user's own player: playing it in the window needs Windows' player fitted into it.
A link card knows YouTube, GitHub, Figma, Loom, Google
Drive and others by the address alone.

## Where each measurement comes from

A frame ends when Slint's draw call, present included, has returned. Queued GPU work, the desktop
compositor and the screen come after that and are not measured. So these are the program's own
times, not what a camera would see.

| Value | From, to |
| --- | --- |
| `first_paint` | Process creation (`GetProcessTimes`) to the end of the first frame after the window is shown. |
| `page_ready` | Same clock, once the page's input also has keyboard focus. Often the same frame. |
| `key_p50`, `key_p95`, `key_max` | 200 characters in one paragraph mid-page: key handed to Slint, to the end of the first frame started after it. Leaves out the keyboard and Windows' message queue. |
| `enter_p95` | 30 real splits, measured the same way. |
| `scroll_p95` | Time between the ends of neighbouring frames, over 4 s from top to bottom. |
| `scroll_over_16ms` | How many of those exceed 16.67 ms. On a 60 Hz screen about half of all good frames do, by jitter alone. |
| `memory_mb` | Private commit of the process tree, 1 s after `page_ready`. |

Extra: `scroll_over_20ms` (frames that were really late), `scroll_frames`, `scroll_work_p95`,
`memory_end_mb`. On failure, or after 90 s, the file has an `error`, all values are `null`, and
the exit code is 1. A build machine has no real GPU, so only numbers from the laptop count.

## Slint's licence

We use the Slint Royalty-free Desktop, Mobile, and Web Applications License 2.0. By its text we:

- must do one of two things: show the `AboutSlint` widget in an "About" screen or dialog reachable
  from the top level menu (or on the splash screen if there is none), or put the Slint attribution
  badge on a public web page, preferably the download page, where it is easy to find;
- may not distribute Slint on its own, use it in embedded systems, or ship an application that
  exposes Slint's APIs;
- may not remove or change the licence notices in Slint's source. There is no warranty.

Here, "About" at the bottom of the sidebar shows `AboutSlint`. The app has no menu bar, so whether
a sidebar entry counts as the "top level menu" is our reading; the badge would settle it.
The other options are GPLv3 and a paid licence.

## Missing

See `../FEATURES.md`. Beyond that: files in `files\` are never deleted, also when their block is. With the plain
`software` renderer, pictures and icons are not turned or scaled by animations.
