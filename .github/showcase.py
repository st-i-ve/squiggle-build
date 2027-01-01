"""Writes sample notes for the start test: python3 showcase.py <folder>. All made up."""
import json, os, sys, hashlib
out = sys.argv[1]; os.makedirs(out + '/pages', exist_ok=True)
uid = lambda name: hashlib.md5(name.encode()).hexdigest()
pages = []
def T(*parts): return [p if isinstance(p, dict) else {"t": p} for p in parts]
def b(kind, *parts, **more): return {"type": kind, **({"text": T(*parts)} if parts else {}), **more}
def page(name, title, icon, cover, blocks, parent=None, opened=False, **meta):
    pages.append({"uid": uid(name), "title": title, "icon": icon, "place": (len(pages) + 1) * 1000000, "open": opened, **({"parent": uid(parent)} if parent else {})})
    json.dump({"title": title, "cover": {"gallery": cover, "y": 50}, **meta, "blocks": blocks}, open(f"{out}/pages/{uid(name)}.json", "w"), ensure_ascii=False)
C = lambda row, at: {"col": {"row": row, "at": at, "width": 500}}
page("welcome", "Welcome", "leaf:green", "lagoon", [
    b("p", "Everything here stays on this PC. ", {"t": "Bold", "b": True}, ", ", {"t": "italic", "i": True}, ", ", {"t": "underlined", "u": True}, ", ", {"t": "code", "code": True}, " and ", {"t": "colour", "ink": "orange"}, "."),
    b("callout", "Type / for blocks and @ for pages and dates."),
    b("h2", "Today", **C("r1", 0)), b("todo", "Water the plants", done=True, **C("r1", 0)), b("todo", "Plan the week", done=False, **C("r1", 0)),
    b("h2", "Later", **C("r1", 1)), b("bullet", "Fix the shelf", **C("r1", 1)), b("bullet", "Sort old photos", **C("r1", 1)),
    b("code", 'fn main() {\n    let pages = ["Welcome", "Trips"];\n    println!("{} pages", pages.len()); // hello\n}', data={"lang": "rust"}),
    b("toggle", "Open me"), b("p", "Hidden until you open it.", depth=1), b("quote", "A short line worth keeping.")])
trips = [("Coast walk", "waves:blue", "ocean", 11), ("Forest cabin", "tree-pine:green", "forest", 12), ("Desert night", "moon:purple", "night", 11), ("Hill sunrise", "mountain:orange", "dawn", 13), ("Harbour market", "ship:teal", "lagoon", 12), ("Tea farm", "coffee:brown", "meadow", 13), ("City rooftops", "building-2:pink", "dusk", 11), ("Lake camp", "tent:red", "sunset", 12)]
opts = [{"id": 11, "name": "Idea", "tint": 1}, {"id": 12, "name": "Planned", "tint": 4}, {"id": 13, "name": "Done", "tint": 6}]
def db(name, active, rows):
    kinds = [("Gallery", "gallery"), ("Table", "table"), ("Board", "board"), ("List", "list"), ("Calendar", "calendar")]
    return {"type": "database", "data": {"name": name, "active": active,
        "properties": [{"id": 1, "name": "Name", "type": "title", "width": 260}, {"id": 2, "name": "Status", "type": "select", "options": opts}, {"id": 3, "name": "Date", "type": "date"}, {"id": 4, "name": "Progress", "type": "progress"}],
        "rows": rows, "views": [{"id": 50 + i, "name": n, "type": t, **({"group": 2} if t == "board" else {}), **({"date": 3} if t == "calendar" else {})} for i, (n, t) in enumerate(kinds)]}}
rows = [{"id": 100 + i, "page": uid(n), "cells": {"1": n, "2": s, "3": f"2026-12-{5 + 3 * i:02d}", "4": (i * 13 + 20) % 101}} for i, (n, _, _, s) in enumerate(trips)]
for k in range(5):
    page(f"trips{k}", ["Trips", "Trips table", "Project board", "Trips list", "Calendar"][k], ["map:orange", "table:blue", "square-kanban:purple", "list:teal", "calendar:red"][k], ["sunset", "ocean", "dusk", "meadow", "ember"][k], [db("Trips", k, rows)], opened=k == 0)
for n, icon, cover, _ in trips: page(n, n, icon, cover, [b("p", "Notes for this trip.")], parent="trips0", opened=n == "Forest cabin")
page("packing", "What to pack", "backpack:brown", "forest", [b("p", "Lamp, rope, tea.")], parent="Forest cabin")
page("maths", "Maths and diagrams", "sigma:pink", "berry", [b("equation", r"\int_0^\infty e^{-x^2}\,dx = \frac{\sqrt{\pi}}{2}"), b("p", "Before it is drawn, an equation is only text."),
    b("code", "flowchart LR\n  Idea --> Draft --> Review\n  Review -->|changes| Draft\n  Review --> Done", data={"lang": "mermaid", "preview": True})])
item = lambda i, form, x, y, fill: (uid(f"i{i}")[:16], {"type": "shape", "order": f"V{i:04d}", "box": [x, y, 180, 110], "form": form, "fill": fill, "text": T(form)})
page("board", "Whiteboard", "pencil:yellow", "stone", [b("p", "Shapes on a board."), b("image", data={"board": True, "name": "Whiteboard", "w": 1600, "h": 900}), {"type": "whiteboard", "data": {"items": dict([item(1, "ellipse", 0, 0, "blue"), item(2, "rect", 260, 0, "yellow"), item(3, "diamond", 520, 0, "green"), item(4, "triangle", 260, 180, "red")])}}])
corner = [(0, 0, "blue", "Idea"), (520, 390, "green", "Done"), (520, 0, "yellow", "Draft"), (0, 390, "red", "Test")]
boxes = [(uid(f"c{i}")[:16], {"type": "shape", "order": f"V{i:04d}", "box": [x, y, 180, 110], "form": "rounded", "fill": fill, "text": T(word)}) for i, (x, y, fill, word) in enumerate(corner)]
line = lambda i, a, c: (uid(f"l{i}")[:16], {"type": "connector", "order": f"W{i:04d}", "box": [90, 110, 520, 280], "route": "straight", "end": "arrow", "stroke": "gray", "stroke-width": 2, "from": {"item": boxes[a][0], "x": 1.0 if a == 0 else 0.0, "y": 0.5}, "to": {"item": boxes[c][0], "x": 0.0 if c == 1 else 1.0, "y": 0.5}, "path": [180, 55, 520, 445] if i == 0 else [520, 55, 180, 445]})
page("lines", "Lines that cross", "pencil:blue", "stone", [{"type": "whiteboard", "data": {"items": dict(boxes + [line(0, 0, 1), line(1, 2, 3)])}}], view="whiteboard")
gears = [("price", "number", 0, 0, 76, "Price", "orange", {"value": "45"}, {}), ("sold", "number", 0, 110, 76, "Sold", "orange", {"value": "120"}, {}), ("rent", "number", 0, 220, 76, "Rent", "orange", {"value": "900"}, {}),
    ("times", "math", 255, 0, 160, "Income", "teal", {"op": "multiply"}, {"a": "45", "b": "120", "out": "5400"}), ("minus", "math", 510, 0, 160, "", "teal", {"op": "subtract"}, {"a": "5400", "b": "900", "out": "4500"}),
    ("left", "result", 510, 220, 100, "Left over", "gray", {}, {"value": "4500"}), ("seeds", "task", 0, 368, 132, "Order seeds", "purple", {"done": "yes", "who": "Ada"}, {}), ("plant", "task", 255, 368, 132, "Plant them", "purple", {"who": "Sam"}, {})]
gear = {g[0]: g for g in gears}
gid = lambda name: uid("g" + name)[:16]
nodes = [(gid(n), {"type": "node", "order": f"V{i:04d}", "box": [x, y, 190, h], "kind": k, "title": t, "color": c, "values": v, "shown": s}) for i, (n, k, x, y, h, t, c, v, s) in enumerate(gears)]
def wire(i, a, ap, ay, c, cp, cy, color):
    (ax, a0, ah), (cx, c0, ch) = [(gear[n][2], gear[n][3], gear[n][4]) for n in (a, c)]
    p = [ax + 190, a0 + ay, cx, c0 + cy]
    return (uid(f"w{i}")[:16], {"type": "connector", "order": f"U{i:04d}", "box": [min(p[0], p[2]), min(p[1], p[3]), abs(p[2] - p[0]), abs(p[3] - p[1])], "route": "curve", "start": "none", "end": "none", "stroke": color, "stroke-width": 2.5,
        "from": {"item": gid(a), "x": 1.0, "y": ay / ah, "port": ap}, "to": {"item": gid(c), "x": 0.0, "y": cy / ch, "port": cp}, "path": p})
wires = [wire(0, "price", 101, 54, "times", 1, 110, "orange"), wire(1, "sold", 101, 54, "times", 2, 138, "orange"), wire(2, "times", 101, 54, "minus", 1, 110, "orange"),
    wire(3, "rent", 101, 54, "minus", 2, 138, "orange"), wire(4, "minus", 101, 54, "left", 1, 54, "orange"), wire(5, "seeds", 101, 17, "plant", 1, 17, "purple")]
page("nodes", "Nodes", "workflow:teal", "stone", [{"type": "whiteboard", "data": {"items": dict(nodes + wires)}}], view="whiteboard")
costs = [("Rent", 21, 900, "2026-07-01"), ("Food", 22, 310, "2026-07-12"), ("Train", 23, 120, "2026-08-03"), ("Food", 22, 280, "2026-08-20"), ("Rent", 21, 900, "2026-09-01"), ("Cinema", 24, 45, "2026-09-14"), ("Food", 22, 340, "2026-11-08"), ("Rent", 21, 940, "2026-11-30"), ("Plane", 23, 410, "2026-12-05"), ("Books", 24, 85.5, "2026-12-11")]
def charts(name, shape, group, of=3):
    return {"type": "database", "data": {"name": name, "active": 0,
        "properties": [{"id": 1, "name": "Name", "type": "title"}, {"id": 2, "name": "Kind", "type": "select", "options": [{"id": 21, "name": "Home", "tint": 7}, {"id": 22, "name": "Food", "tint": 5}, {"id": 23, "name": "Travel", "tint": 3}, {"id": 24, "name": "Fun", "tint": 8}]}, {"id": 3, "name": "Cost", "type": "number"}, {"id": 4, "name": "Paid on", "type": "date"}],
        "rows": [{"id": 100 + i, "cells": {"1": n, "2": k, "3": c, "4": d}} for i, (n, k, c, d) in enumerate(costs)],
        "views": [{"id": 50, "type": "chart", "group": group, "chart": {"shape": shape, "of": of, "total": "sum"}}, {"id": 51, "type": "table"}]}}
page("charts", "Charts", "chart-column:green", "forest", [charts("Costs by kind", "columns", 2), charts("Costs by month", "line", 4)])
page("charts2", "More charts", "chart-pie:orange", "peach", [charts("Where it goes", "donut", 2), charts("By name", "bars", 1), charts("In all", "number", 2)])
page("code", "Code", "code:blue", "night", [b("code", "", data={"lang": "rust"}), b("todo", "Tick me", done=True)])
tasks = [("Launch the shop", 61, "2026-12-14", "2027-01-08", 0, True, 3.5, 40), ("Pick a name", 63, "2026-12-14", "2026-12-16", 200, True, 0, 2), ("Draw the front page", 62, "2026-12-17", "2026-12-26", 200, False, 24, 11), ("Photos of the shelves", 62, "2026-12-22", "2026-12-24", 202, False, 80, 3), ("Open the doors", 61, "2027-01-06", "2027-01-08", 200, False, 120, 1), ("Winter cleaning", 64, "2026-12-28", "2026-12-30", 0, False, 15, 4), ("Order wood", 61, "", "", 0, False, 9.9, 25)]
people = [{"id": 71, "name": "Ada", "tint": 7}, {"id": 72, "name": "Linus", "tint": 5}]
def plan(name, views, active=0, hidden=()):
    cells = lambda i, t: {k: v for k, v in {"1": t[0], "2": t[1], "3": {"date": t[2], "end": t[3]} if t[2] else None, "4": t[5], "5": t[6], "6": t[7], "8": "ada@example.com" if i % 2 else None, "9": [71 + i % 2], "10": "+44 20 7946 0000" if i == 1 else None, "11": None}.items() if v is not None}
    return {"type": "database", "data": {"name": name, "active": active, "next": 300, "properties": [{"id": 1, "name": "Task", "type": "title", "width": 250},
        {"id": 2, "name": "Status", "type": "status", "width": 130, "options": [{"id": 61, "name": "Not started", "tint": 1}, {"id": 62, "name": "In progress", "tint": 7}, {"id": 63, "name": "Done", "tint": 5}, {"id": 64, "name": "Waiting", "tint": 4}]},
        {"id": 3, "name": "When", "type": "date", "width": 210}, {"id": 4, "name": "Ready", "type": "checkbox", "width": 80}, {"id": 5, "name": "Price", "type": "number", "width": 90, "settings": {"format": "euro"}}, {"id": 6, "name": "Count", "type": "number", "width": 80},
        {"id": 7, "name": "Total", "type": "formula", "width": 100, "settings": {"formula": 'prop("Price") * prop("Count")'}}, {"id": 9, "name": "Who", "type": "person", "width": 100, "options": people}, {"id": 8, "name": "Email", "type": "email", "width": 160},
        {"id": 10, "name": "Phone", "type": "phone", "width": 150}, {"id": 12, "name": "Finish", "type": "button", "width": 110, "settings": {"label": "Finish", "property": "4"}}],
        "rows": [{"id": 200 + i, "cells": cells(i, t), **({"parent": t[4]} if t[4] else {}), **({"after": [200 + i - 1]} if i in (2, 3, 4) else {})} for i, t in enumerate(tasks)],
        "views": [{"id": 90 + i, "type": v, "paint": 2, "hidden": list(hidden), **more} for i, (v, more) in enumerate(views)]}}
page("columns", "Shop plan", "table:teal", "forest", [plan("Shop plan", [("table", {"totals": {"7": "sum"}}), ("timeline", {})]), b("p", "Sub-items, colours by status, a formula and a button.")])
page("timeline", "Timeline", "calendar:blue", "ocean", [plan("Opening the shop", [("timeline", {}), ("table", {})]), plan("By month", [("timeline", {"scale": 1, "group": 2})])])
page("form", "Form", "file-text:orange", "peach", [plan("Ask for a repair", [("form", {"intro": "Tell us what is broken. We look at it within two days."})], hidden=(3, 5, 6, 8, 10))])
page("feed", "Feed", "book-open:pink", "berry", [{**db("Trips", 0, rows), "data": {**db("Trips", 0, rows)["data"], "views": [{"id": 50, "type": "feed"}]}}])
page("blocks", "All kinds of blocks", "shapes:purple", "dawn", [b("breadcrumb"), b("contents"),
    b("h1", "Folding headings", data={"toggle": True}), b("p", "This text is folded away with its heading.", depth=1), b("h2", "A heading with colour behind it", data={"back": "blue"}),
    b("p", "A paragraph with colour behind it.", data={"back": "yellow"}), b("numbered", "First"), b("numbered", "Second"), b("numbered", "Inside the second", depth=1), b("divider"), b("toggle", "Synced block", data={"sync": uid("same")}), b("p", "This is the same in every page.", depth=1), b("h3", "Last part"), b("quote", "A short line worth keeping.")] + [x for part in ["Morning", "Noon", "Evening", "Night"] for x in (b("h2", part), b("p", "Some lines about it. " * 12))])
page("serif", "Serif and small", "book:brown", "stone", [b("p", "This page has the serif font, small text and the full width. " * 6), b("bullet", "One"), b("bullet", "Two")], font="serif", small=True, full=True, lock=True)
long = ["The quick brown fox jumps over the lazy dog, and then goes home to tell the others all about it.", "Short", "A sentence that needs two lines in this column."]
page("wrap", "Long text", "table:green", "meadow", [{"type": "database", "data": {"name": "Books", "active": 0, "properties": [{"id": 1, "name": "Name", "type": "title", "width": 200}, {"id": 2, "name": "What it says", "type": "text", "width": 260}, {"id": 3, "name": "Pages", "type": "number", "width": 90}],
    "rows": [{"id": 10 + i, "cells": {"1": f"Book {i + 1}", "2": t, "3": 100 + i}} for i, t in enumerate(long * 2)], "views": [{"id": 5, "type": "table", "wrap": True}]}}])
page("parts", "Groups inside groups", "table:purple", "dusk", [plan("Tasks", [("table", {"group": 2, "then": 4})])])
page("synced", "Synced blocks", "leaf:pink", "peach", [b("toggle", "Synced block", data={"sync": uid("same")}), b("p", "This is the same in every page.", depth=1), b("todo", "Tick it here and it is ticked there", done=True, depth=1), b("toggle", "New to-do", data={"press": True}, closed=True), b("todo", "", depth=1), b("p", "A button and a synced block.")])
order = ["welcome"] + [f"trips{k}" for k in range(5)] + ["maths", "charts", "charts2", "code", "board", "Coast walk", "columns", "timeline", "form", "feed", "blocks", "serif", "wrap", "parts", "synced", "lines", "nodes"]
json.dump({"version": 2, "current": uid("welcome"), "pages": pages, "favourites": [uid("trips0")]}, open(out + "/library.json", "w"))
stickies = [(4, True, "Dentist Tuesday 14:30\nBring the old x-ray"), (7, False, "☐ Milk\n☑ Bread\n☐ Coffee beans, the dark ones from the corner shop\n☑ Lemons"), (8, False, "Name idea for the reading club: Dog Ears"),
    (5, False, "Water the plants before Friday, the big one twice."), (0, False, "The best way to have a good idea is to have lots of ideas."), (2, False, "Rent is due on the 1st"), (3, False, "☐ Call the garage\n☐ Ask about winter tyres"), (6, False, "Wifi for guests: sunflower-42")]
json.dump({"version": 1, "notes": [{"id": uid("s" + t), "text": t, "color": c, "pinned": p, "edited": 1798300000000 - i * 9000000} for i, (c, p, t) in enumerate(stickies)]}, open(out + "/stickies.json", "w"))
json.dump({"skipped": True}, open(out + "/account.json", "w")); open(out + "/ORDER", "w").write("\n".join(map(uid, order)))

open(out + "/DARK", "w").write("\n".join(map(uid, ["welcome", "trips0", "trips2", "charts", "charts2", "maths", "columns", "timeline", "blocks", "lines", "nodes"])))
