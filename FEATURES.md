# Squiggle: every feature, one by one

Measured against Notion and AFFiNE. How sure we are of each one:

- **Seen**: in a picture of the real program on Windows.
- **Tested**: its logic passes automatic tests; how it looks or feels has not been judged.
- **Built**: written and compiling, but nobody has tried it yet. Look at these first.

## Writing

| Feature | State |
| --- | --- |
| Text, headings 1 to 6, quote, callout, divider | Seen |
| Bulleted, numbered and to-do lists, nesting | Seen |
| Toggles, toggle headings | Seen |
| Columns side by side | Seen |
| Bold, italic, underline, code, text colour | Seen |
| Strike, links, highlight | Tested |
| Markdown while typing (`# `, `- `, `[] `, three backticks and so on) | Tested |
| `/` menu, `@` menu for pages and dates | Seen in earlier versions |
| Code with colours, line numbers, wrapping, copy | Seen |
| Brackets and quotes close themselves, words complete themselves | Seen |
| Equations, on their own and in the line; Mermaid diagrams | Seen |
| Table: rows, columns, header row, sorting, drag | Tested |
| Pictures: paste, resize, align, caption | Tested |
| Crop a picture | Built |
| PDF pages in a note, files, link cards | Tested |
| Sound files play in the page | Built; the build machine has no sound |
| Button that adds a copy of what is in it | Seen |
| Synced blocks: the same text in several pages | Seen; the copying between pages is tested |
| Table of contents, breadcrumb | Seen |
| Footnotes, comments | Tested |
| Spelling: wrong words are underlined | Seen |
| Better words on the right button | Built |
| Drag, duplicate, turn into, move blocks | Tested |
| Undo and redo everywhere, earlier versions of a page | Tested |
| Animations while typing (every text field), folding, opening | Built; a picture cannot show them |
| Checkbox with AFFiNE's six sparks | Seen in a trial of the box itself, not in the program yet |
| Drawings behind the page, with a setting to turn them off | Seen |
| Headings in Plus Jakarta Sans, or the font of the text | Seen |

## Pages

| Feature | State |
| --- | --- |
| Page tree, favourites, Trash, delete for good | Seen |
| Move a page into another one, by dragging or by name | Tested |
| Covers: drawn ones, your own pictures | Seen |
| Covers from Unsplash | Built; needs your own free access key |
| Icons in ten colours with their background, emoji | Seen |
| Tabs, two pages side by side, peek | Tabs seen, the rest built |
| Journal with calendar, all pages, collections with rules | Tested |
| Search everything, find and replace in a page | Tested |
| Outline, links to this page, properties, tags, word count | Tested |
| Page templates | Tested |
| Fonts, small text, full width, light and dark | Seen |
| Lock a page | Built |
| Own top bar in the window | Seen |
| Size of everything, from 80 to 200 %, with Ctrl and + or - | Built |
| Tree of pages with lines, as on YouTube | Tested |
| One branch of the tree open at a time, a button that closes all, full names on hover | Tested; seen in a preview |
| Rows of a database stay out of the tree, with a switch in Settings > Sidebar | Tested |
| Recents at the top of the sidebar | Built |
| Your own picture as the icon of a page | Tested |
| Rail of headings beside the page | Built |
| Drawn icons; covers from Unsplash with your own key | Tested; Unsplash not tried without a key |
| Accent colour: black and white, or one of nine colours, also on the login page | Built |
| Fonts to try before choosing them | Built |
| Print | Built; the build machine has no printer |

## Databases

| Feature | State |
| --- | --- |
| Table, board, gallery, list, calendar | Seen |
| Solid background behind every table, calendar and other view | Built |
| Stages: every project has its own, with levels, a limit for each and ready-made sets | Tested; seen in a preview |
| Task views: stages board, open tasks, calendar; cards and whole stages are dragged | Tested; dragging not tried |
| Charts: bars, lines, donut, one number | Bars and donut seen, the rest tested |
| Timeline, form, feed | Seen |
| Many views on one database, each with its own settings | Seen |
| 24 kinds of property, with status, relation, rollup, formula, button | Tested |
| Groups, groups inside groups | Seen |
| Filters with groups, sorting, totals | Tested |
| Rows coloured by a property | Seen |
| Search in a database | Tested |
| Rows under rows | Seen |
| Templates that make a row every day, week or month | Tested |
| Templates for rows, hidden columns, CSV in and out | Tested |
| Long text over three lines | Seen |
| First column stays in sight | Built |
| Arrows on the timeline: a row waits for another and moves along | Seen; pulling one with the mouse not tried |
| Linked databases | Tested |
| A click on an entry opens its page, in every view; the page gets the fields of the entry under its title | Tested |
| The name of an entry and of its page stay the same | Built |
| Deleting a card also takes its page out of the sidebar | Tested |

## Whiteboard

| Feature | State |
| --- | --- |
| Shapes, text, pan, zoom | Seen |
| Pen, highlighter, eraser, notes, pictures, links | Tested |
| A whiteboard is a page of its own; other pages show it as a card or a link | Tested |
| Dotted background | Seen |
| Pull a line from the edge of a box to another box | Tested |
| A point where lines cross that joins them | Tested |
| Nodes: moving, joining, settings of their own, values that go through the lines | Tested |
| Mind maps: a box goes where it is dragged, with its branch or alone, and back in order | Tested |
| Mind maps, pen and highlighter: random colours or one, on the board and in the settings | Tested |
| Connectors, mind maps, frames, presenting, templates | Tested |
| Layers, groups, align, snap, small map, save as picture | Tested |

## Sticky notes

| Feature | State |
| --- | --- |
| A wall of coloured notes: write, pin, drag, search, throw away with Undo | Tested |
| Lists with boxes to tick | Tested |
| A copy of a note on any whiteboard, from the wall or from the board | Tested |

## In, out and safe

| Feature | State |
| --- | --- |
| Import from Notion, Markdown, HTML, Obsidian, Bear, Word | Tested with samples, and compared with your first import from Notion |
| Export as Markdown, HTML, PDF, picture; back up and restore | Tested |
| Opening screen with the logo | Built |
| Login page and password | Seen |
| Profile picture, name, change of password | Built |
| Several workspaces, each with its own notes, name and picture | Tested; the switch is built |
| Settings in groups, with a search | Built |
| Account menu at the bottom left, log out or create an account | Seen; logging out is built |
| Path of pages at the top, with the way back; settings as a card that closes with a click beside it | Seen |
| Sync to your own server, `notes` command for Claude, also for notes while developing | Seen: the user's own notes went to their server on 2027-01-01; many at once since 1.2.0: tested |
| One account on every device: log in on a new PC or in a browser with server address, email and password; the password never leaves the device | Tested on Windows and in Chrome with a real server (1.3.0) |
| Newer versions: found on GitHub every few hours, downloaded, changed to with one click; can be turned off | Tested on the build machine (1.2.0) |

## Not there yet

- Film playing inside the page (it opens in your player)
- Map view: it would have to fetch maps from another company

## Left out on purpose

These need another company's cloud or a web browser inside the app: AI chat (Claude works through the `notes` command
instead), sharing links, members and billing, two people in one page at the same time, live web pages in a note,
recording meetings.
