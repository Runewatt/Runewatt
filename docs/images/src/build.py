"""Rebuilds the README's images: the hero banners, the social preview and the screenshots.

    python docs/images/src/build.py [chrome_path]

Needs Python with Playwright (`pip install playwright`; no browser download needed, it drives the
installed Chrome or Edge) and the web UI's dependencies (`cd web && npm ci`). It builds the UI if
web/dist is missing, serves it with `vite preview`, and captures the demo house in the app's
default light and dark themes (Porcelain and Dusk). Then it lays the hero and social pages
(hero.html) over those captures, in English and French, and writes everything to docs/images/.
oxipng shrinks the PNGs when it's on PATH.
"""
import json
import os
import shutil
import subprocess
import sys
import time
import urllib.request
from datetime import datetime
from pathlib import Path

from playwright.sync_api import sync_playwright

SRC = Path(__file__).resolve().parent
OUT = SRC.parent
ROOT = OUT.parent.parent
WEB = ROOT / "web"
UI = SRC / "ui"  # captures the pages are laid over (not committed)
PORT = 4179
BASE = f"http://127.0.0.1:{PORT}"

CHROME_PATHS = [
    r"C:\Program Files\Google\Chrome\Application\chrome.exe",
    r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe",
    "/usr/bin/google-chrome",
    "/usr/bin/chromium",
    "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
]

errors = []

# The demo site's "Demo house" strip is for visitors, not for pictures of the app.
HIDE_STRIP = (
    "document.addEventListener('DOMContentLoaded', () => {"
    " const s = document.createElement('style');"
    " s.textContent = '[data-testid=demo-strip] { display: none !important }';"
    " document.head.append(s) });"
)


def find_chrome():
    if len(sys.argv) > 1:
        return sys.argv[1]
    for p in CHROME_PATHS:
        if os.path.exists(p):
            return p
    return None  # Playwright's own Chromium, if installed


def npm(*args, **kw):
    return subprocess.Popen(["npm", *args], cwd=WEB, shell=os.name == "nt", **kw)


def wait_for_server():
    direct = urllib.request.build_opener(urllib.request.ProxyHandler({}))  # not through a system proxy
    for _ in range(300):
        try:
            direct.open(BASE, timeout=1)
            return
        except OSError:
            time.sleep(0.2)
    raise SystemExit(f"vite preview didn't come up on {BASE}")


def page_for(browser, w, h, mode, scale=2):
    ctx = browser.new_context(viewport={"width": w, "height": h}, device_scale_factor=scale, reduced_motion="reduce")
    page = ctx.new_page()
    page.on("pageerror", lambda e: errors.append(str(e)))
    page.clock.set_fixed_time(datetime(2026, 11, 26, 10, 0))  # the same picture every run
    state = {"mode": mode, "light": "porcelain", "dark": "dusk", "accent": None, "custom": []}
    page.add_init_script(f"localStorage.setItem('runewatt.theme.v1', {json.dumps(json.dumps(state))});")
    page.add_init_script(HIDE_STRIP)
    return ctx, page


def capture(browser):
    """The UI in both themes: what the hero is laid over, and the README's screenshots."""
    UI.mkdir(exist_ok=True)
    for mode in ("light", "dark"):
        # Overview dashboard: hero and README.
        ctx, page = page_for(browser, 1440, 1000, mode)
        page.goto(f"{BASE}/d/showcase-overview?demo")
        page.wait_for_timeout(2600)
        page.screenshot(path=UI / f"overview-{mode}.png")
        ctx.close()

        # Plugins page: one plugin crashed, the others carry on.
        ctx, page = page_for(browser, 1440, 1220, mode)
        page.goto(f"{BASE}/plugins?demo")
        page.wait_for_timeout(1800)
        page.screenshot(path=UI / f"plugins-{mode}.png")
        # The README shows just the list, so it stays readable at half width.
        page.screenshot(path=UI / f"plugins-list-{mode}.png", clip={"x": 124, "y": 24, "width": 1150, "height": 910})
        # The permission review a plugin gets before it's installed.
        page.set_viewport_size({"width": 1440, "height": 1000})
        page.get_by_role("tab", name="Browse").click()
        page.wait_for_timeout(400)
        page.get_by_role("button", name="Review and install").nth(1).click()
        page.wait_for_timeout(900)
        page.screenshot(path=UI / f"install-{mode}.png", clip={"x": 860, "y": 0, "width": 580, "height": 1000})  # the sheet
        ctx.close()

        # An automation in the editor: plain sentences, with its last run.
        ctx, page = page_for(browser, 1440, 1000, mode)
        page.goto(f"{BASE}/automations?demo")
        page.wait_for_timeout(1800)
        page.get_by_text("Porch light at sunset").first.click()
        page.wait_for_timeout(1500)
        page.screenshot(path=UI / f"automation-{mode}.png", clip={"x": 140, "y": 30, "width": 1290, "height": 880})
        ctx.close()

        # The Energy page.
        ctx, page = page_for(browser, 1440, 1000, mode)
        page.goto(f"{BASE}/energy?demo")
        page.wait_for_timeout(2600)
        # Yesterday: a whole day, sun included, where today stops at 10 AM.
        page.get_by_test_id("energy-prev").click()
        page.wait_for_timeout(1200)
        page.screenshot(path=UI / f"energy-{mode}.png", clip={"x": 140, "y": 20, "width": 1290, "height": 900})
        ctx.close()

        # Phone.
        ctx, page = page_for(browser, 390, 844, mode, scale=3)
        page.goto(f"{BASE}/d/showcase-overview?demo")
        page.wait_for_timeout(2600)
        page.screenshot(path=UI / f"phone-{mode}.png")
        ctx.close()
        print("captured", mode)


def render(browser):
    url = (SRC / "hero.html").as_uri()
    jobs = []
    for lang in ("en", "fr"):
        suffix = "" if lang == "en" else f"-{lang}"
        for theme in ("light", "dark"):
            jobs.append((f"kind=hero&lang={lang}&theme={theme}", 1280, 480, 2, f"hero{suffix}-{theme}.png"))
    # GitHub takes one social preview, so it's English, in the dark theme.
    jobs.append(("kind=social&lang=en&theme=dark", 1280, 640, 1, "social.png"))
    for query, w, h, scale, name in jobs:
        ctx = browser.new_context(viewport={"width": w, "height": h}, device_scale_factor=scale)
        page = ctx.new_page()
        page.on("pageerror", lambda e: errors.append(str(e)))
        page.goto(f"{url}?{query}")
        page.evaluate("document.fonts.ready")
        page.wait_for_timeout(500)
        page.screenshot(path=OUT / name)
        ctx.close()
        print("wrote", name)

    # README screenshots, framed the same way, one per theme.
    for shot, src in (("overview", "overview"), ("plugins", "plugins-list"), ("install", "install"), ("automation", "automation"), ("energy", "energy"), ("phone", "phone")):
        for theme in ("light", "dark"):
            shutil.copyfile(UI / f"{src}-{theme}.png", OUT / f"{shot}-{theme}.png")


def icons(browser):
    """PNG exports of src/icon.svg. Full-bleed squares go where the host rounds the corners itself."""
    svg = (SRC / "icon.svg").read_text(encoding="utf-8")
    jobs = (
        (512, False, OUT / "icon.png"),  # rounded tile, transparent corners
        (1024, True, OUT / "avatar.png"),  # GitHub org and repo avatars
        (180, True, WEB / "public" / "apple-touch-icon.png"),  # iOS home screen
    )
    for size, bleed, path in jobs:
        ctx = browser.new_context(viewport={"width": size, "height": size})
        page = ctx.new_page()
        style = "#tile{rx:0}" if bleed else ""
        page.set_content(f"<style>html,body{{margin:0;background:transparent}}svg{{display:block;width:100vw;height:100vh}}{style}</style>{svg}")
        page.screenshot(path=path, omit_background=True)
        ctx.close()
        print("wrote", path.name)


def main():
    # Always rebuild, so the captures match the source.
    if npm("run", "build").wait() != 0:
        raise SystemExit("web build failed")
    vite = WEB / "node_modules" / "vite" / "bin" / "vite.js"
    server = subprocess.Popen(["node", str(vite), "preview", "--host", "127.0.0.1", "--port", str(PORT), "--strictPort"],
                              cwd=WEB, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    try:
        wait_for_server()
        with sync_playwright() as p:
            chrome = find_chrome()
            browser = p.chromium.launch(args=["--allow-file-access-from-files"], **({"executable_path": chrome} if chrome else {}))
            capture(browser)
            render(browser)
            icons(browser)
            browser.close()
    finally:
        server.terminate()
    if errors:
        raise SystemExit("page errors:\n" + "\n".join(errors))
    if shutil.which("oxipng"):
        subprocess.run(["oxipng", "-q", "-o", "4", "--strip", "safe", *map(str, OUT.glob("*.png")), str(WEB / "public" / "apple-touch-icon.png")], check=True)


if __name__ == "__main__":
    main()
