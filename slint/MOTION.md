# Motion

Subtle, quick, and never in the way of typing. From our design rules, section 7 (the user's own rules, which
win) and the charles-ux-animation skill. Every value lives in `ui/theme.slint`; no number is written elsewhere.

## Never animated
Selection, scrolling, search results, and anything started from the keyboard: Ctrl+\, Ctrl+K,
arrow keys in a menu. The new state is in the next frame. Row and toolbar highlights switch
in 90 ms. Apart from the opening screen nothing plays an entrance when the app starts, and no loops except a live status and the login page.

The user asked for small animations everywhere: what the keyboard starts moves too, with the same short times.

## Tokens
| Token | Value | For |
| --- | --- | --- |
| `ease` | cubic-bezier(.18, .85, .2, 1) | everything that enters, leaves or changes |
| `ease-in-out` | cubic-bezier(.77, 0, .175, 1) | things that move or resize in place |
| `press` | 120 ms | button press |
| `menu-in` / `menu-out` | 160 / 110 ms | menus, toolbar, popovers |
| `panel-in` / `panel-out` | 240 / 180 ms | sidebar, dialogs, toast |
| `move` | 220 ms | reorder, gaps closing, toggles |
| `page` | 180 ms | page change |

No springs or bounces. Exits are 20 to 30 % shorter than entrances.

## Moves
| What | How |
| --- | --- |
| Typing (the user asked for this) | the caret glides to its next place in 90 ms, a new letter clears from 20 % in 130 ms, and lines below slide 90 ms when a line is added or goes. The letter is there in the first frame; nothing waits |
| Button, login button | scale to .97 while pressed. Dense toolbar and sidebar buttons darken instead, at once |
| `/` menu, block menu, language picker, right-click menu | fade and scale from .95, growing from the caret or the button, not from the centre. Leaves with a fade. The `/` menu opens from the keyboard, so it appears at once |
| Selection toolbar | fade and rise 4 px, only after a mouse selection ends |
| Tooltip | 600 ms wait, fade and scale from .97 in 125 ms; the next one beside it appears at once |
| Sidebar | slides out by its own width while the page column follows on the same clock and curve |
| Opening a page by mouse | the new page fades in and rises 6 px. The old one is gone at once. Typing works from the first frame |
| Page tree and toggle block | arrow turns 90 degrees; children fade in while the rows below move to their places |
| Checkbox, in pages and databases | AFFiNE's: the tick appears and six sparks fly out, to 18 px in 240 ms and to 36 px in 360 ms while they fade. Only on ticking, not on unticking |
| Every other text field | types as the page does: gliding caret, new letter clearing |
| Switch | the end of the knob in front leaves at once and the other one follows, so it is pulled long on its way (at most 1.3 times, and thinner by as much); a small squiggle writes itself in the room it leaves, and is taken back when it is turned off. Under the finger the knob gets 4 px longer |
| Choices side by side | the mark glides to the chosen one in `move`; the word gives way to .95 |
| Buttons with an icon only | the icon gives way to .86, the button stays |
| Rail of headings | lines grow towards the pointer, up to 8 px, the nearest the most; the names appear after 120 ms, so that passing by does not open them |
| Page tree | pages that come fade in with their line, the arrow at the right turns half round |
| Highlight in a menu or dropdown | glides from row to row |
| Settings and other dialogs | the card fades and scales up, and stays for its fade when closed |
| Dragging a block or card | the copy stays 1:1 under the pointer, no easing, lifted by a soft shadow at 1.02. A line marks the target. On release the others move to place in `move` |
| Block added or removed by mouse | the blocks below move to their places; the block fades. Only visible blocks take part |
| Copy button | the icon cross-fades to a tick, scale .6 to 1, and back after 1.5 s |
| Going to another workspace | its picture and name fade in over the window, the picture growing from .92; the new window takes the place of the old one without a transition |
| Picture of the user or a workspace | under the pointer a camera fades in over it, pressed it gives way to .97; a new picture fades in |
| Menu of workspaces | grows from the row at the foot of the sidebar, whose arrow turns half round |
| Toast, with Undo after deleting a page | fades and rises 12 px, stays 5 s, pauses under the pointer |
| Table and board view change | cross-fade in place |
| Opening screen (the user asked for one like Paseo's) | the squiggle is written in 700 ms while the notes open behind it, a light passes over it once in 500 ms, and it fades in 200 ms. To the login page it glides to its place there in 380 ms. A click shortens it; without motion it stands still for half a second |
| Login page | from BlendFleet, with its own times in `login.slint`: the squiggle is written from its start to its end in 1.25 s, then a light goes round their edge every 5 s and the drawings light up in turn. All of it stops when the window is minimised or hidden |
| Wrong password | the field swings three times, 10 px and less each time, in 360 ms, keeps focus, message below it |
| Login success | the logo turns once, shrinks and travels on a bent path to its place in the sidebar in 820 ms while the page fades: the one moment of delight |

## Rules
- Interruptible: a change halfway turns round from where it is. Input is never blocked by motion.
- Animate position, opacity, scale and rotation. Never relayout text on every frame: animate an offset that
  ends at zero, over a layout that is already final.
- One main motion at a time. Lists of three or more things that enter together may be 40 ms apart, first six only.
- An idle window draws no frames.
- Windows' "Animation effects" off: no movement, scale or rotation; short fades may stay.
- The user's screen runs at 120 Hz, so a frame has 8.3 ms. If a motion misses it on a UHD 620, make it simpler.
