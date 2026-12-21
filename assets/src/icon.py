# /// script
# requires-python = ">=3.11"
# dependencies = ["playwright>=1.48", "pillow>=10"]
# ///
"""Makes vicerpf's icons from one square picture (PNG, or SVG drawn by the installed Google Chrome):

    uv run assets/src/icon.py <art.png or art.svg>

writes assets/icon.ico (16, 24, 32, 48, 64, 128 and 256 px: build.rs puts it in vicerpf.exe) and
assets/icon-256.png (the window and taskbar icon of the WebView window and of vicerpf-app).
"""
import sys
import tempfile
from pathlib import Path

from PIL import Image

ASSETS = Path(__file__).resolve().parent.parent
SIZES = [16, 24, 32, 48, 64, 128, 256]
BIG = 1024


def load(src: Path) -> Image.Image:
    if src.suffix.lower() != ".svg":
        return Image.open(src).convert("RGBA")
    from playwright.sync_api import sync_playwright

    page = f'<html><body style="margin:0;background:transparent"><img src="{src.resolve().as_uri()}" width="{BIG}" height="{BIG}"></body></html>'
    with tempfile.TemporaryDirectory() as tmp, sync_playwright() as p:
        html, png = Path(tmp, "icon.html"), Path(tmp, "icon.png")
        html.write_text(page, encoding="utf-8")
        browser = p.chromium.launch(channel="chrome")
        view = browser.new_page(viewport={"width": BIG, "height": BIG})
        view.goto(html.as_uri())
        view.screenshot(path=str(png), omit_background=True)
        browser.close()
        return Image.open(png).convert("RGBA")


src = Path(sys.argv[1]) if len(sys.argv) == 2 else sys.exit(__doc__)
art = load(src)
if art.width != art.height:
    sys.exit(f"{src} is {art.width}x{art.height}: the picture must be square")
if art.width < 256:
    sys.exit(f"{src} is {art.width} px: give at least 256 px")
art.resize((256, 256), Image.Resampling.LANCZOS).save(ASSETS / "icon-256.png", optimize=True)
art.save(ASSETS / "icon.ico", sizes=[(s, s) for s in SIZES])
check = Image.open(ASSETS / "icon.ico")
assert sorted(check.info["sizes"]) == [(s, s) for s in SIZES], check.info["sizes"]
print(f"wrote {ASSETS / 'icon.ico'} ({', '.join(map(str, SIZES))} px) and {ASSETS / 'icon-256.png'}")
