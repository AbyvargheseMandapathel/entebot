"""Draw web/public/avatars.png from the SVGs in web/art/avatars.

Each character is cut into five layers that the app moves separately, three rows per layer:
background, back hair, body, hands (with what they hold), and head without pupils (the eyes are live).
Order must match PEOPLE in web/src/mascot.ts.
Needs: pip install playwright pillow, and Microsoft Edge. Run from the repository root.
"""
import io, re
from pathlib import Path
from PIL import Image
from playwright.sync_api import sync_playwright

ROOT = Path(__file__).resolve().parents[1]
PEOPLE = re.findall(r'"(\w+)"', re.search(r"PEOPLE = \[(.*?)\]", (ROOT / "src/mascot.ts").read_text("utf-8"), re.S)[1])
COLS, CELL, LAYERS = 7, 208, 5
HEAD = '<circle cx="186" cy="140" r="14"'  # every head starts with its left ear
PUPILS = re.compile(r'<circle cx="(?:230|282|229|283)" cy="13[15]" r="(?:7\.500|8)"[^>]*/>')
BG = '<rect y="-10" width="512" height="522" fill="url(#bg)"/>'
BODY = '<path d="M174 396H338'
HANDS = re.compile(r'<!-- joined palms -->|(?<=stroke-width="13" stroke-linecap="round"/>\n)')
BACK_HAIR = {"Chechi", "Molu", "Clara", "Ammachi", "Unniyarcha", "Ganga"}  # turns with the head


def layers(name):
    s = (ROOT / f"art/avatars/{name.lower()}.svg").read_text("utf-8")
    start, bg, rest = s.partition(BG)
    back, body_start, rest = rest.partition(BODY)
    front, ear, head = rest.partition(HEAD)
    cut = list(HANDS.finditer(front))[-1].start()
    head, n = PUPILS.subn("", head)
    assert bg and body_start and ear and n == 2, name
    start = re.sub(r'<g clip-path="url\(#\w+\)">', "<g>", start)  # the app clips to the circle
    head = head[: re.search(r"(?:\s*</g>)+\s*</svg>\s*$", head).start()]
    hair, scenery = (back, "") if name in BACK_HAIR else ("", back)
    return [start + x + "</g></svg>" for x in (bg + scenery, hair, body_start + front[:cut], front[cut:], ear + head)]


def main():
    rows = -(-len(PEOPLE) // COLS)
    sheet = Image.new("RGBA", (COLS * CELL, LAYERS * rows * CELL))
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
