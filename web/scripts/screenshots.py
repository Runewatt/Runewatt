"""Capture UI screenshots of the demo house in several themes.

Usage: python3 scripts/screenshots.py [base_url]   (expects `vite preview` running)
"""
import json
import sys
from playwright.sync_api import sync_playwright

BASE = sys.argv[1] if len(sys.argv) > 1 else "http://127.0.0.1:4173"
OUT = "screenshots"

SHOTS = [
    # (file, theme, path, viewport, action)
    ("dashboard-dusk", "dusk", "/", (1440, 1500), None),
    ("dashboard-porcelain", "porcelain", "/", (1440, 1500), None),
    ("dashboard-risograph", "risograph", "/", (1440, 1500), None),
    ("dashboard-sodium", "sodium", "/", (1440, 1000), None),
    ("dashboard-terrarium", "terrarium", "/", (1440, 1000), None),
    ("dashboard-mobile-dusk", "dusk", "/", (390, 1600), None),
    ("entities-porcelain", "porcelain", "/entities", (1440, 1000), None),
    ("plugins-dusk", "dusk", "/plugins", (1440, 1000), None),
    ("plugins-install-sheet-dusk", "dusk", "/plugins", (1440, 1000), "install"),
    ("plugins-install-unsigned-porcelain", "porcelain", "/plugins", (1440, 1000), "install2"),
    ("settings-terrarium", "terrarium", "/settings", (1440, 1300), None),
    ("drawer-sensor-porcelain", "porcelain", "/", (1440, 1000), "drawer"),
    ("palette-dusk", "dusk", "/", (1440, 1000), "palette"),
    ("login-dusk", "dusk", "/login", (1440, 900), "login"),
]

with sync_playwright() as p:
    browser = p.chromium.launch(executable_path="/usr/bin/google-chrome", args=["--no-sandbox"])
    for name, theme, path, (w, h), action in SHOTS:
        ctx = browser.new_context(viewport={"width": w, "height": h}, device_scale_factor=1, reduced_motion="reduce")
        page = ctx.new_page()
        errors = []
        page.on("pageerror", lambda e: errors.append(str(e)))
        page.on("console", lambda m: errors.append(m.text) if m.type == "error" else None)
        state = {"mode": theme, "light": "porcelain", "dark": "dusk", "accent": None, "custom": []}
        page.add_init_script(f"localStorage.setItem('runewatt.theme.v1', {json.dumps(json.dumps(state))});")
        if action == "login":
            page.goto(BASE + "/")
        else:
            page.goto(BASE + path + "?demo")
        page.wait_for_timeout(1400)
        if action in ("install", "install2"):
            page.get_by_role("tab", name="Browse").click()
            page.wait_for_timeout(300)
            page.get_by_role("button", name="Review and install").nth(1 if action == "install" else 2).click()
            page.wait_for_timeout(600)
        elif action == "drawer":
            page.get_by_role("button", name="Home power draw").first.click()
            page.wait_for_timeout(700)
        elif action == "palette":
            page.keyboard.press("Control+k")
            page.wait_for_timeout(200)
            page.keyboard.type("light")
            page.wait_for_timeout(300)
        page.screenshot(path=f"{OUT}/{name}.png", full_page=False)
        if errors:
            print(name, "ERRORS:", errors)
        ctx.close()
        print("saved", name)
    browser.close()
