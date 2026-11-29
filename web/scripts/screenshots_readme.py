"""The README's newer screenshots (the Energy page and the phone), framed as docs/images/src/build.py
frames the others: the demo house in Porcelain (light) and Dusk (dark), the clock at 10:00 AM.

Usage: python scripts/screenshots_readme.py [base_url] [chrome_path]
Expects `vite preview` of the demo-site build running. Writes screenshots/readme-*.png; copy them
to docs/images/ without the `readme-` prefix.
"""
import json
import sys
from datetime import datetime

from playwright.sync_api import sync_playwright

BASE = sys.argv[1] if len(sys.argv) > 1 else "http://127.0.0.1:4173"
CHROME = sys.argv[2] if len(sys.argv) > 2 else None
OUT = "screenshots"
errors = []

# The demo site's "Demo house" strip is for visitors, not for pictures of the app.
HIDE_STRIP = (
    "document.addEventListener('DOMContentLoaded', () => {"
    " const s = document.createElement('style');"
    " s.textContent = '[data-testid=demo-strip] { display: none !important }';"
    " document.head.append(s) });"
)


def page_for(browser, w, h, mode, scale=2):
    ctx = browser.new_context(viewport={"width": w, "height": h}, device_scale_factor=scale, reduced_motion="reduce")
    page = ctx.new_page()
    page.on("pageerror", lambda e: errors.append(str(e)))
    page.clock.set_fixed_time(datetime(2026, 11, 26, 10, 0))
    state = {"mode": mode, "light": "porcelain", "dark": "dusk", "accent": None, "custom": []}
    page.add_init_script(f"localStorage.setItem('runewatt.theme.v1', {json.dumps(json.dumps(state))});")
    page.add_init_script(HIDE_STRIP)
    return ctx, page


with sync_playwright() as p:
    browser = p.chromium.launch(**({"executable_path": CHROME} if CHROME else {}))
    for mode in ("light", "dark"):
        ctx, page = page_for(browser, 1440, 1000, mode)
        page.goto(f"{BASE}/energy?demo")
        page.wait_for_timeout(2600)
        # Yesterday: a whole day, sun included, where today stops at 10 AM.
        page.get_by_test_id("energy-prev").click()
        page.wait_for_timeout(1200)
        page.screenshot(path=f"{OUT}/readme-energy-{mode}.png", clip={"x": 140, "y": 20, "width": 1290, "height": 900})
        ctx.close()

        ctx, page = page_for(browser, 390, 844, mode, scale=3)
        page.goto(f"{BASE}/d/showcase-overview?demo")
        page.wait_for_timeout(2600)
        page.screenshot(path=f"{OUT}/readme-phone-{mode}.png")
        ctx.close()
        print("captured", mode)
    browser.close()

if errors:
    print("page errors:", *errors, sep="\n  ")
    sys.exit(1)
