"""Draw web/public/avatars.png from the SVGs in web/art/avatars.

Rows 1-3 hold each character's body, rows 4-6 its head without pupils, so the app can move the head
and draw live eyes. Order must match PEOPLE in web/src/mascot.ts.
Needs: pip install playwright pillow, and Microsoft Edge. Run from the repository root.
"""
import io, re
from pathlib import Path
from PIL import Image
from playwright.sync_api import sync_playwright

ROOT = Path(__file__).resolve().parents[1]
PEOPLE = re.findall(r'"(\w+)"', re.search(r"PEOPLE = \[(.*?)\]", (ROOT / "src/mascot.ts").read_text("utf-8"), re.S)[1])
COLS, CELL = 7, 256
HEAD = '<circle cx="186" cy="140" r="14"'  # every head starts with its left ear
PUPILS = re.compile(r'<circle cx="(?:230|282|229|283)" cy="13[15]" r="(?:7\.500|8)"[^>]*/>')
BG = '<rect y="-10" width="512" height="522" fill="url(#bg)"/>'
BACK_HAIR = {"Ammachi", "Unniyarcha", "Ganga"}  # buns that must turn with the head


def layers(name):
    s = (ROOT / f"art/avatars/{name.lower()}.svg").read_text("utf-8")
    start, bg, rest = s.partition(BG)
    body, ear, head = rest.partition(HEAD)
    head, n = PUPILS.subn("", head)
    assert bg and ear and n == 2, name
    moved = ""
    if name in BACK_HAIR:
        moved, body = body.strip().split("\n", 1)
    elif name == "Chechi":  # jasmine
        flowers = re.compile(r'<circle [^>]*fill="#fffdf4"/>')
        moved, body = "".join(flowers.findall(body)), flowers.sub("", body)
    unclipped = re.sub(r'<g clip-path="url\(#\w+\)">', "<g>", start)
    end = re.search(r"(?:\s*</g>)+\s*</svg>\s*$", head)
    return start + bg + body + "</g></svg>", unclipped + moved + ear + head[: end.start()] + "</g></svg>"


def main():
    rows = -(-len(PEOPLE) // COLS)
    sheet = Image.new("RGBA", (COLS * CELL, 2 * rows * CELL))
    with sync_playwright() as p:
        browser = p.chromium.launch(channel="msedge")
        page = browser.new_page(viewport={"width": CELL, "height": CELL})
        for i, name in enumerate(PEOPLE):
            for layer, svg in enumerate(layers(name)):
                page.set_content(f'<style>body{{margin:0}}svg{{display:block;width:{CELL}px;height:{CELL}px}}</style>{svg}')
                shot = Image.open(io.BytesIO(page.screenshot(omit_background=True)))
                sheet.paste(shot, (i % COLS * CELL, (i // COLS + layer * rows) * CELL))
        browser.close()
    sheet.save(ROOT / "public/avatars.png", optimize=True)


main()
