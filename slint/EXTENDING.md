# Adding a feature

New code goes in new files. Existing files get a few lines, in the part marked `// ---- your name ----`
of the lists below, so that branches merge without conflicts. Leave the other parts and their order alone.

| File | What goes in |
| --- | --- |
| `src/main.rs` | `mod your_module;` in the list on top, in alphabetical order. Nothing else. |
| `src/extend.rs` | commands, and the hooks `connect`, `opened`, `page_shown`, `changed`, `saved` |
| `ui/extensions.slint` | `export { YourGlobal, YourStruct } from "your.slint";`: Rust only sees what is exported |
| `ui/panels.slint`, `ui/views.slint`, `ui/overlays.slint` | an import and one `if` line |

Rust and Slint talk through a global of your own: `export global Calendar { in property <..>; callback ..; }`,
in Rust `app.global::<ui::Calendar>()`. Do not add properties to `App`.

From Rust, `with_shell`, `with_editor` and `with_app` in main.rs reach the rest. `act(|shell| ..)` and
`input(|editor| ..)` do the same for something the user did: they plan the save too. Never call one of
them inside another one's closure: the inner one gets nothing. Slow work goes on a thread and comes back
with `slint::invoke_from_event_loop`.

## A menu entry and its keys

One `Command` in `COMMANDS` (extend.rs) and one arm in `run`. `Place::Page` shows it in the page menu,
`Place::App` in the menu at the bottom of the sidebar; Ctrl+K finds every command. `keys` such as
"Ctrl+Shift+F" work wherever the focus is. Taken: Ctrl with N K P S \ B I U E A C X V Z Y D and
Ctrl+Alt with 0 to 6. Icons are the numbers in `src/icon.rs`.

## A panel on the right

`if Host.panel == "outline": Outline { width: 100%; height: 100%; }` in panels.slint. Open or close it with
`Host.toggle-panel("outline")`, from Rust `app.global::<ui::Host>().invoke_toggle_panel(..)`. The page makes
room by itself. A close button calls the same function.

## A view in place of the page

The same in views.slint with `Host.view`, and `Host.view-title` for the header. Opening any page sets
`Host.view` back to "". A page that has a view of its own, such as a whiteboard, sets it again in
`extend::page_shown`. The page is hidden but still there, so take the keyboard in `init`.

## A dialog

The same in overlays.slint with `Host.overlay`; close it with `Host.close-overlay()`. The dialog draws its
own backdrop.

Every `TextInput` and `FocusScope` of a panel, view or dialog asks `Host.key(event.text,
event.modifiers.control, event.modifiers.shift, event.modifiers.alt)` first and accepts the key if it
returns true. Dialogs and panels close with Escape.

## A kind of block

1. `notes-model/src/lib.rs`: a `Kind`, `has_text` if it has no text, and `plain_text` for search.
2. `notes-model/src/file.rs`: its name in `NAMES`. What it holds goes in `Block::data` as JSON. A kept file
   has the key `"file"`, or else deleting a page for good would not find it.
3. `src/menu.rs`: a line in `BLOCKS`, after the one it is like. This puts it in the "/" menu.
   If it needs a question first (an address, a file), see `slash_to` and `Request` in editor.rs.
4. `src/layout.rs`: its height in `estimate` and in `lay_out`.
5. `src/editor.rs`: `dress` fills its `BlockView`; `block_act` and `block_action` get its clicks;
   `press_block` says what a click on it does.
6. `ui/blocks.slint`: a value of `Extra`, and `if root.block.extra == Extra.yours: YourBlock { .. }` in
   `BlockBack` (drawn) or `BlockFront` (takes the mouse). The component itself goes in your own file. If it
   needs more than title, note, icon and picture, give `BlockView` one struct field, as tables do.

`Extra`, `Kind`, `NAMES` and `BLOCKS` are lists: add at the end, before `Unknown` where there is one.

## A field of the page file

`Doc::meta()` is a JSON object with every page-level field except the title and the blocks. Take a name
that nobody else has, and set it with `set_field` if the user did it, so that undo takes it back, or
with `set_meta` if not. Unknown fields survive saving. Fields of the page list
(what the sidebar has to know about a page) go in `PageInfo` and `FilePage` in library.rs, with
`#[serde(default)]`, because older files lack them.

Pages and blocks are named by `uid`, which is the same on every device. The numbers `id` only last for the
session: never write them to a file.

## A setting

Belongs to the branch `shell`: `notes-model/src/settings.rs` and `ui/settings.slint`. Tell it what you need.

## Colours

Only from `Theme` in Slint and `layout::palette()` in Rust, because there will be a light theme.
