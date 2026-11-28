"""Screenshots the v0.3 review asked for, in demo mode: token lineage (and what revoking a
parent also revokes), the provenance notice on an unverified plugin, and a secret field.

Usage: python3 scripts/screenshots_review3.py [base_url]   (expects `vite preview` running)
Writes screenshots/review3-*.png. Fails on page errors, or when an expected text is missing.
Set CHROME to a browser binary to use it instead of Playwright's own Chromium.
"""
import json
import os
import sys
from playwright.sync_api import sync_playwright

BASE = sys.argv[1] if len(sys.argv) > 1 else "http://127.0.0.1:4173"
OUT = "screenshots"
os.makedirs(OUT, exist_ok=True)


def lineage(page):
    page.get_by_test_id("token-parent").first.wait_for()
    page.get_by_text("Made by").first.scroll_into_view_if_needed()


def revoke_parent(page):
    page.get_by_role("button", name="Revoke Assistant on my laptop").click()
    page.get_by_text("So does Porch light helper, which it made.").wait_for()


def provenance(page):
    page.get_by_role("tab", name="Browse").click()
    page.wait_for_timeout(400)
    card = page.locator("li.entry").filter(has_text="Energy tariffs").first
    card.get_by_role("button", name="Review and install").click()
    page.get_by_role("dialog").wait_for()
    page.wait_for_timeout(400)


def secret(page):
    page.get_by_label("Access token").first.wait_for()
    page.get_by_label("Access token").first.scroll_into_view_if_needed()


# (file, path, viewport, mode, action, text that must be on the page)
SHOTS = [
    ("review3-token-lineage", "/settings/tokens", (1440, 1250), "dark", lineage, "Made by"),
    ("review3-token-revoke-cascade", "/settings/tokens", (1440, 1250), "light", revoke_parent, "which it made"),
    ("review3-provenance-community", "/plugins", (1440, 1200), "light", provenance, "Community listing, not verified"),
    ("review3-secret-field", "/settings/homeassistant", (1440, 1100), "dark", secret, "Access token"),
    ("review3-token-lineage-mobile", "/settings/tokens", (390, 1600), "light", lineage, "Made by"),
]

with sync_playwright() as p:
    chrome = os.environ.get("CHROME")
    browser = p.chromium.launch(executable_path=chrome, args=["--no-sandbox"]) if chrome else p.chromium.launch()
    bad = 0
    for name, path, (w, h), mode, action, must in SHOTS:
        ctx = browser.new_context(viewport={"width": w, "height": h}, device_scale_factor=2, reduced_motion="reduce")
        page = ctx.new_page()
        errors = []
        page.on("pageerror", lambda e, errors=errors: errors.append(str(e)))
        page.on("console", lambda m, errors=errors: errors.append(m.text) if m.type == "error" else None)
        state = {"mode": mode, "light": "porcelain", "dark": "dusk", "accent": None, "custom": []}
        page.add_init_script(f"localStorage.setItem('runewatt.theme.v1', {json.dumps(json.dumps(state))});")
        page.goto(BASE + path + "?demo")
        page.wait_for_timeout(1400)
        try:
            action(page)
            page.wait_for_timeout(500)
            if must not in page.content():
                errors.append(f"expected text missing: {must!r}")
        except Exception as e:  # noqa: BLE001 - report every shot, then fail
            errors.append(f"{type(e).__name__}: {e}")
        page.screenshot(path=f"{OUT}/{name}.png", full_page=False)
        if errors:
            bad += 1
            print(name, "ERRORS:", errors)
        else:
            print("wrote", name)
        ctx.close()
    browser.close()
    sys.exit(1 if bad else 0)
