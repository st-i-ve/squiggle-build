"""Writes the test page both versions open: 2,000 blocks, the same every time."""
import json, random
r = random.Random(7)
W = "note garden light paper quiet river table window market stone signal morning letter thread copper harbour simple plan draft figure season record".split()
def line(a, b): return " ".join(r.choice(W) for _ in range(r.randint(a, b))).capitalize()
def rich(a, b):
    t = line(a, b).split(" "); i = r.randrange(len(t))
    return [{"t": " ".join(t[:i]) + (" " if i else "")}, {"t": t[i], r.choice(["b", "i", "code"]): True}, {"t": " " + " ".join(t[i + 1:])}]
B = []
for n in range(2000):
    k = n % 20
    if k == 0: B.append({"type": "h1" if n % 200 == 0 else "h2", "text": [{"t": line(2, 5)}]})
    elif k in (4, 5, 6): B.append({"type": "bullet", "text": rich(4, 12)})
    elif k in (9, 10): B.append({"type": "todo", "done": r.random() < .5, "text": rich(3, 9)})
    elif k == 13: B.append({"type": "quote", "text": rich(8, 20)})
    elif k == 16: B.append({"type": "code", "text": [{"t": "fn main() {\n    println!(\"%d\");\n}" % n}]})
    elif k == 19: B.append({"type": "divider"})
    else: B.append({"type": "p", "text": rich(12, 45)})
json.dump({"title": "Speed test page", "blocks": B}, open(__file__.replace("make_doc.py", "doc.json"), "w"), separators=(",", ":"))
