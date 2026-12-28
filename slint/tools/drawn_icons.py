"""Makes assets/drawn-icons.txt and .bin from the Penwobble icons (MIT, licenses/Penwobble.txt).

python3 tools/drawn_icons.py <the unpacked npm package "penwobble">

Each line of the text is: name, words to find it by, where its drawing starts in the other file and
how long it is there. A drawing is the path in a box of 24 by 24, packed with deflate, so that only
those that are seen are unpacked.
"""
import json, re, sys, zlib
from pathlib import Path

package, assets = Path(sys.argv[1]), Path(__file__).resolve().parent.parent / 'assets'


def short(v):
    text = f'{v:.2f}'.rstrip('0').rstrip('.')
    text = re.sub(r'^(-?)0\.', r'\1.', text)
    return '0' if text in ('', '-', '-0') else text


def pack(path):
    """The same path with two decimals, whose rounding does not add up."""
    out, x, y, rx, ry, sx, sy = [], 0, 0, 0, 0, 0, 0
    for name, rest in re.findall(r'([a-zA-Z])([^a-zA-Z]*)', path):
        at = [float(v) for v in re.findall(r'-?\d*\.?\d+(?:e-?\d+)?', rest)]
        if name == 'M':
            assert len(at) == 2
            x, y = at
            rx, ry = round(x, 2), round(y, 2)
            sx, sy = x, y
            out.append(f'M{short(rx)} {short(ry)}')
        elif name == 'c':
            line = []
            for i in range(0, len(at), 6):
                for k in (0, 2, 4):
                    line += [round(x + at[i + k] - rx, 2), round(y + at[i + k + 1] - ry, 2)]
                x, y = x + at[i + 4], y + at[i + 5]
                rx, ry = rx + line[-2], ry + line[-1]
            text = ''
            for v in map(short, line):
                text += v if not text or v[0] == '-' else ' ' + v
            out.append('c' + text)
        elif name in 'Zz':
            out.append('Z')
            x, y = rx, ry = sx, sy
        else:
            raise SystemExit('not known: ' + name)
    return ''.join(out)


meta = (package / 'dist/generated/meta.js').read_text()
icons, _ = json.JSONDecoder().raw_decode(re.sub(r',(\s*[\]}])', r'\1', meta[meta.index('= [') + 2:]))
lines, data = [], b''
for icon in icons:
    svg = (package / f'sets/fineliner/icons/{icon["id"]}.svg').read_text()
    packed = zlib.compress(' '.join(pack(d) for d in re.findall(r' d="([^"]*)"', svg)).encode(), 9)
    words = ' '.join([icon['name'], icon['category'], *icon['tags']]).lower().replace('|', ' ')
    lines.append(f'drawn-{icon["id"]}|{words}|{len(data)}|{len(packed)}')
    data += packed
(assets / 'drawn-icons.txt').write_text('\n'.join(lines) + '\n')
(assets / 'drawn-icons.bin').write_bytes(data)
