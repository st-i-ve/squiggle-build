"""Draws assets/doodles.svg: the faint drawings behind a note, things to write with and loose strokes. One tile that repeats without a seam.

python3 tools/doodles.py assets/doodles.svg      (all shapes are our own)
"""
import math, random, re, sys

SIZE = 480
# Each is drawn around 0,0 and about 40 across. Lines only.
D = dict(
    pencil='M-16 16l3-10L10-17a4 4 0 0 1 6 0l1 1a4 4 0 0 1 0 6L-6 13z M-13 6l7 7 M6-13l7 7 M-16 16l4-1',
    notebook='M-12-17h22a3 3 0 0 1 3 3v28a3 3 0 0 1-3 3h-22z M-12-17v34 M-16-11h7 M-16-4h7 M-16 3h7 M-16 10h7 M-5-9c4-2 7 1 13-1 M-5-2c5 1 8-1 13 0 M-5 5c3 1 5-1 8 0',
    sticky='M-14-14h28v18l-10 10h-18z M14 4h-10v10 M-8-7c5-1 9 1 15 0 M-8-1c4 1 7-1 11 0',
    aa='M-17 13l9-26 9 26 M-14 5h12 M6 8a5 5 0 1 0 10 0 5 5 0 1 0-10 0 M16 2v11',
    list='M-16-13h7v7h-7z M-15-10l2 3 5-7 M-4-9c6-2 11 1 18-1 M-16-2h7v7h-7z M-4 2c5 1 9-1 14 0 M-16 9h7v7h-7z M-4 13c6-1 11 1 17 0',
    bulb='M-7 7c-1-5-6-7-6-13a13 13 0 0 1 26 0c0 6-5 8-6 13z M-6 11h12 M-4 15h8 M-4-3l4 4 4-4 M0 1v6',
    clip='M9-6L-3 7a4 4 0 0 0 6 6L15-1a8 8 0 0 0-11-12L-9 1a11 11 0 0 0 16 16l8-9',
    quote='M-13 7c5 0 8-4 8-13h-8v8h5 M3 7c5 0 8-4 8-13h-8v8h5',
    bookmark='M-9-16h18v32l-9-8-9 8z M-4-8h8',
    cup='M-14-4h22v9a9 9 0 0 1-9 9h-4a9 9 0 0 1-9-9z M8-1h4a4 4 0 0 1 0 9h-5 M-8-9c-3-3 3-4 0-8 M0-9c-3-3 3-4 0-8',
    plane='M-17 0L17-15 8 15-2 4z M17-15L-2 4v10l5-6',
    chat='M-16-12h32v20h-20l-8 8v-8h-4z M-9-5c6-1 11 1 18 0 M-9 1c4 1 8-1 11 0',
    arrow='M-17 9c4-16 18-20 31-15 M7-13l8 7-9 6',
    page='M-12-16h15l9 9v23h-24z M3-16v9h9 M-6-3c4-1 8 1 12 0 M-6 3c4 1 8-1 12 0 M-6 9c3-1 4 1 7 0',
    pin='M-6-14h12 M-4-14v10l-5 6h18l-5-6v-10 M0 2v13',
    camera='M-16-8h7l3-5h12l3 5h7v20h-32z M-6 2a6 6 0 1 0 12 0 6 6 0 1 0-12 0',
)

def flow(points):
    """A smooth line through all of the points."""
    p = [points[0], *points, points[-1]]
    out = f'M{p[1][0]:.2f} {p[1][1]:.2f}'
    for a, b, c, d in zip(p, p[1:], p[2:], p[3:]):
        out += (f'C{b[0] + (c[0] - a[0]) / 6:.2f} {b[1] + (c[1] - a[1]) / 6:.2f} '
                f'{c[0] - (d[0] - b[0]) / 6:.2f} {c[1] - (d[1] - b[1]) / 6:.2f} {c[0]:.2f} {c[1]:.2f}')
    return out


def round_and_round(turns, start, end, first=0.0, cx=0.0, cy=0.0):
    n = int(abs(turns) * 10)
    return [(cx + (start + (end - start) * i / n) * math.cos(first + math.tau * turns * i / n),
             cy + (start + (end - start) * i / n) * math.sin(first + math.tau * turns * i / n)) for i in range(n + 1)]


def rays(count, near, far, first=0.0, part=1.0):
    out = ''
    for i in range(count):
        a, long = first + math.tau * part * i / count, far * (1 if i % 2 else 0.82)
        out += f'M{near * math.cos(a):.1f} {near * math.sin(a):.1f}L{long * math.cos(a):.1f} {long * math.sin(a):.1f} '
    return out


# The loose strokes: lines as a pen makes them while its owner thinks.
SQUIGGLE = '-25.1,7.0 -24.1,5.6 -23.2,4.2 -22.3,2.7 -21.5,1.3 -20.5,-0.1 -19.6,-1.4 -18.6,-2.8 -17.5,-4.1 -16.3,-5.2 -14.8,-5.7 -14.0,-4.3 -13.9,-2.6 -14.1,-1.0 -14.3,0.7 -14.3,2.4 -14.0,4.0 -13.0,5.3 -11.5,4.9 -10.4,3.7 -9.4,2.3 -8.6,0.8 -7.8,-0.6 -6.9,-2.1 -6.0,-3.5 -4.9,-4.7 -3.6,-5.8 -2.0,-6.0 -1.1,-4.7 -0.7,-3.1 -0.4,-1.4 0.1,0.2 1.1,1.5 2.7,1.6 4.0,0.6 5.1,-0.7 6.1,-2.1 7.0,-3.5 8.0,-4.8 9.1,-6.1 10.4,-5.6 11.0,-4.1 11.5,-2.5 12.2,-1.0 13.6,-0.1 14.8,-1.2 15.7,-2.6 16.8,-3.7 18.4,-3.2 19.9,-2.4 21.4,-1.7 23.1,-1.7 24.7,-2.1'
TWIN = round_and_round(-1.6, 1.5, 9.5, math.pi / 2 + 1.6 * math.tau, -6, -11)
D |= dict(
    squiggle=flow([tuple(map(float, p.split(','))) for p in SQUIGGLE.split()]),
    name='M-23-4c-2-2-6-1-5 1 1 2 6 1 5 4-1 2-5 2-6 0 M-13-3c-3-2-6 0-6 3s4 4 6 1v-5 0 12l2-2 M-9-4c-1 7 0 8 2 8s4-3 4-8v8 '
         'M1-4v8 M1-8v.4 M10-3c-3-2-6 0-6 3s4 4 6 1v-5c0 9 1 13-3 13-2 0-3-1-3-2 M19-3c-3-2-6 0-6 3s4 4 6 1v-5c0 9 1 13-3 13-2 0-3-1-3-2 '
         'M23-11c-1 8-1 14 1 15 M27 0c3 0 6-1 5-3-1-2-6-2-6 2 0 5 5 5 7 2',
    spiral=flow(round_and_round(3.1, 1.5, 17, 0.6)),
    twin=flow(TWIN + [(0, 0)] + [(-x, -y) for x, y in reversed(TWIN)]),
    coil=flow([(-19 + 38 * i / 46 + 6 * math.sin(math.tau * i / 11.5), 9 - 16 * i / 46 + 7 * math.cos(math.tau * i / 11.5)) for i in range(47)]),
    burst=rays(9, 7, 18, 0.2),
    pinwheel=' '.join(f'M{17 * math.cos(a):.1f} {17 * math.sin(a):.1f}L{6 * math.cos(a + .55):.1f} {6 * math.sin(a + .55):.1f}L{17 * math.cos(a + .6):.1f} {17 * math.sin(a + .6):.1f}'
                      for a in (math.tau * i / 6 for i in range(6))),
    shine=rays(5, 8, 19, math.pi, 0.62),
    star='M-9 16L1-17 10 15-17-4 17-6z',
    comet='M-18-14C-6-12 8-8 18 2 12 0 9 1 7 3 9 7 9 10 9 12 5 9 3 9 1 9 2 13 1 16-1 18-4 6-10-4-19-10',
    endless='M16-5C10-11 4-3 0 0-4 4-10 9-15 4-20-2-13-10-7-6-3-4 1 3 6 6 11 9 17 5 16 0',
    ribbon='M-18 13C-4 12 14 3 13-8 12-15 3-15 1-7-2-15-13-15-13-6-13 3 4 8 17 15',
    zigzag='M-15 14L-10-6-1 11 0-13 9 5 14-14',
    bolt='M-15 11H3L-3-3 13-12',
    lines='M-18-4C-8 0 6 0 17-7 M-14 6C-6 8 4 8 13 2',
    swoosh='M-18 13C-12-4 2-13 18-15 M-13 15C-8 4 0-3 12-6 M-7 16C-4 11 1 7 7 5',
    curl='M13-6C10-15-5-15-9-6-12 3-4 7 3 7 9 7 13 9 17 13',
    pigtail='M-15-10C-15 6 2 11 9 3 14-4 7-12 1-8-6-3 0 13 14 14',
    loop='M-16 11C2 4 14-8 9-15 4-20-2-10-1 1 0 9 2 14 6 18',
    fence='M-4-18C3-6 3 6-6 18 M-10-8L9-11 M-10 1H11 M-12 9L8 12',
    waves='M-19 11C-10 13-8 5-9-3-4 5 5 4 7-9 10-1 16 0 19-6',
    tune='M-9 13C-9 8-1 6-1 10-1 15-9 17-9 13 M-1 10L1-16C7-16 11-13 14-8',
)
SMALL = dict(dot='M-1 0a1 1 0 1 0 2 0 1 1 0 1 0-2 0', cross='M-4 0h8 M0-4v8', ring='M-3 0a3 3 0 1 0 6 0 3 3 0 1 0-6 0',
             wave='M-7 0c2-4 4-4 7 0s5 4 7 0', tick='M-4 0l3 4 6-8')

r = random.Random(11)
names = list(D)
r.shuffle(names)
cols, rows = 6, 6
cw, ch = SIZE / cols, SIZE / rows
out, k = [], 0


def put(path, x, y, turn, scale):
    # What crosses an edge comes in again on the other side.
    for dx in (-SIZE, 0, SIZE):
        for dy in (-SIZE, 0, SIZE):
            if -34 < x + dx < SIZE + 34 and -34 < y + dy < SIZE + 34:
                out.append(f'<path transform="translate({x + dx:.1f} {y + dy:.1f}) rotate({turn:.0f}) scale({scale:.2f})" d="{path}"/>')


for row in range(rows):
    for col in range(cols):
        shift = cw / 2 if row % 2 else 0
        x = (col + 0.5) * cw + shift + r.uniform(-7, 7)
        y = (row + 0.5) * ch + r.uniform(-9, 9)
        put(D[names[k % len(names)]], x % SIZE, y % SIZE, r.uniform(-24, 24), r.uniform(0.88, 1.06))
        k += 1
        small = r.choice(list(SMALL.values()))
        put(small, (x + cw / 2 + r.uniform(-4, 4)) % SIZE, (y + ch / 2 + r.uniform(-5, 5)) % SIZE, r.uniform(-30, 30), 1)


def plain(path):
    """The same path with only M, L and C, from absolute places: notes-model/src/tiles.rs turns and
    moves these for the login page."""
    words = re.findall(r'[a-zA-Z]|-?\d*\.?\d+', path)
    out, i, x, y, sx, sy, last, op = [], 0, 0, 0, 0, 0, None, None

    def nums(n):
        nonlocal i
        got = [float(w) for w in words[i:i + n]]
        i += n
        return got

    def go(name, *at):
        out.append(name + ' ' + ' '.join(f'{v:.1f}' for v in at))

    while i < len(words):
        if words[i].isalpha():
            op = words[i]
            i += 1
        rel, kind = op.islower(), op.upper()
        ox, oy = (x, y) if rel else (0, 0)
        keep = None
        if kind == 'Z':
            go('L', sx, sy)
            x, y = sx, sy
        elif kind in 'ML':
            a, b = nums(2)
            x, y = a + ox, b + oy
            go(kind, x, y)
            if kind == 'M':
                sx, sy = x, y
                op = 'l' if rel else 'L'
        elif kind == 'H':
            x = nums(1)[0] + ox
            go('L', x, y)
        elif kind == 'V':
            y = nums(1)[0] + oy
            go('L', x, y)
        elif kind in 'CS':
            if kind == 'C':
                a, b = nums(2)
                one = (a + ox, b + oy)
            else:
                one = (2 * x - last[0], 2 * y - last[1]) if last else (x, y)
            a, b, c, d = nums(4)
            keep = (a + ox, b + oy)
            go('C', *one, *keep, c + ox, d + oy)
            x, y = c + ox, d + oy
        elif kind == 'A':
            r, _, _, large, sweep, a, b = nums(7)
            ex, ey = a + ox, b + oy
            half = math.dist((x, y), (ex, ey)) / 2
            r = max(r, half)
            up = math.sqrt(max(0, r * r - half * half)) / (2 * half) * (-1 if large == sweep else 1)
            cx, cy = (x + ex) / 2 - up * (ey - y), (y + ey) / 2 + up * (ex - x)
            start, end = math.atan2(y - cy, x - cx), math.atan2(ey - cy, ex - cx)
            turn = (end - start) % math.tau if sweep else -((start - end) % math.tau)
            steps = max(1, math.ceil(abs(turn) / (math.pi / 2) - 1e-6))
            part = turn / steps
            k = 4 / 3 * math.tan(part / 4) * r
            for s in range(steps):
                f, t = start + s * part, start + (s + 1) * part
                go('C', cx + r * math.cos(f) - k * math.sin(f), cy + r * math.sin(f) + k * math.cos(f),
                   cx + r * math.cos(t) + k * math.sin(t), cy + r * math.sin(t) - k * math.cos(t),
                   cx + r * math.cos(t), cy + r * math.sin(t))
            x, y = ex, ey
        last = keep
    return ' '.join(out)


open(sys.argv[1].replace('.svg', '.txt'), 'w').write('\n'.join(plain(d) for d in D.values()) + '\n')
open(sys.argv[1], 'w').write(
    f'<svg xmlns="http://www.w3.org/2000/svg" width="{SIZE}" height="{SIZE}" viewBox="0 0 {SIZE} {SIZE}" fill="none" '
    'stroke="#000" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round">\n' + '\n'.join(out) + '\n</svg>\n')
