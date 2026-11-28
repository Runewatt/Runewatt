"""Screenshots against a REAL Runewatt server (not demo mode).

Usage: python3 scripts/live.py http://127.0.0.1:8123 <token>
Logs in through the login form, then captures the dashboard and plugins page.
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
    page.screenshot(path=f"{OUT}/live-dashboard.png", full_page=True)

    # Drive the plugin's entity from the UI: raise the target temperature.
    page.get_by_role("button", name="Raise target").first.click()
    page.wait_for_timeout(1500)
    page.screenshot(path=f"{OUT}/live-dashboard-after.png", full_page=False)

    page.get_by_role("link", name="Plugins").click()
    page.wait_for_timeout(3000)
    page.screenshot(path=f"{OUT}/live-plugins.png", full_page=False)

    page.get_by_role("tab", name="Browse").click()
    page.wait_for_timeout(800)
    page.screenshot(path=f"{OUT}/live-plugins-browse.png", full_page=False)
    page.get_by_role("button", name="Review and install").first.click()
    page.wait_for_timeout(800)
    page.screenshot(path=f"{OUT}/live-install-sheet.png", full_page=False)

print("errors:", errors)
