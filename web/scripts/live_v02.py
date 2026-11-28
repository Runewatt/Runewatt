"""v0.2 screenshots against a REAL Runewatt server: honest provenance, consent details,
sensitive entity domains, and the schema-generated settings form.

Usage: python3 scripts/live_v02.py http://127.0.0.1:9288 <token>
"""
import sys
from playwright.sync_api import sync_playwright, expect

BASE, TOKEN = sys.argv[1], sys.argv[2]
OUT = "screenshots"
errors = []

with sync_playwright() as p:
    b = p.chromium.launch(executable_path="/usr/bin/google-chrome", args=["--no-sandbox"])
    ctx = b.new_context(viewport={"width": 1440, "height": 1000}, reduced_motion="reduce")
    page = ctx.new_page()
    page.on("pageerror", lambda e: errors.append(str(e)))
    page.on("console", lambda m: errors.append(m.text) if m.type == "error" else None)

    page.goto(BASE + "/")
    page.wait_for_timeout(800)
    page.get_by_label("Server address").fill(BASE)
    page.get_by_label("Access token").fill(TOKEN)
    page.get_by_role("button", name="Connect").click()
    page.wait_for_timeout(2500)
    expect(page.get_by_text("Thermostat").first).to_be_visible(timeout=5000)

    page.get_by_role("link", name="Plugins").click()
    page.wait_for_timeout(2500)
    page.screenshot(path=f"{OUT}/v02-plugins.png", full_page=False)

    # Settings sheet with the form generated from the thermostat's config schema.
    page.get_by_role("button", name="Settings").first.click()
    page.wait_for_timeout(800)
    page.screenshot(path=f"{OUT}/v02-settings-sheet.png", full_page=False)
    page.get_by_role("button", name="Close").first.click()
    page.wait_for_timeout(500)

    # Install sheet for the attack fixture: claims are labelled, a lock is "sensitive".
    page.get_by_role("tab", name="Browse").click()
    page.wait_for_timeout(1500)
    page.screenshot(path=f"{OUT}/v02-browse.png", full_page=False)
    card = page.locator("li, article").filter(has_text="Attack Fixture").first
    card.get_by_role("button", name="Review and install").click()
    page.wait_for_timeout(1200)
    page.screenshot(path=f"{OUT}/v02-install-sheet.png", full_page=False)
    sheet = page.get_by_role("dialog")
    sheet.evaluate("el => { const s = el.querySelector('.cap')?.parentElement; if (s) s.scrollTop = s.scrollHeight }")
    page.wait_for_timeout(400)
    page.screenshot(path=f"{OUT}/v02-install-sheet-bottom.png", full_page=False)

print("errors:", errors)
