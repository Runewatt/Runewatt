"""Capture v0.3 screenshots (themes, tokens, developer page) of the demo house.

Usage: python3 scripts/screenshots_v03.py [base_url]   (expects `vite preview` running)
"""
import json
import sys
from playwright.sync_api import sync_playwright

BASE = sys.argv[1] if len(sys.argv) > 1 else "http://127.0.0.1:4173"
OUT = "screenshots"

# (file, mode, light, dark, path, viewport, action)
SHOTS = [
    ("v03-settings-themes-light", "light", "porcelain", "dusk", "/settings", (1440, 1500), None),
    ("v03-settings-themes-dark", "dark", "porcelain", "arcade", "/settings", (1440, 1500), None),
    ("v03-dashboard-meadow", "light", "meadow", "dusk", "/", (1440, 1100), None),
    ("v03-dashboard-lido", "light", "lido", "dusk", "/", (1440, 1100), None),
    ("v03-dashboard-nocturne", "dark", "porcelain", "nocturne", "/", (1440, 1100), None),
    ("v03-dashboard-arcade", "dark", "porcelain", "arcade", "/", (1440, 1100), None),
    ("v03-tokens-list", "dark", "porcelain", "dusk", "/settings/tokens", (1440, 1100), None),
    ("v03-token-builder", "light", "porcelain", "dusk", "/settings/tokens", (1440, 1200), "builder"),
    ("v03-token-builder-custom", "dark", "porcelain", "terrarium", "/settings/tokens", (1440, 1300), "custom"),
    ("v03-token-reveal", "dark", "porcelain", "dusk", "/settings/tokens", (1440, 1000), "reveal"),
    ("v03-developer-api", "light", "porcelain", "dusk", "/settings/developer", (1440, 1300), "api"),
    ("v03-developer-ws", "dark", "porcelain", "nocturne", "/settings/developer", (1440, 1100), "ws"),
    ("v03-developer-mcp", "dark", "porcelain", "dusk", "/settings/developer", (1440, 1400), "mcp"),
    ("v03-dashboard-mobile", "dark", "porcelain", "arcade", "/", (390, 1500), None),
    ("v03-settings-mobile", "light", "lido", "dusk", "/settings", (390, 1500), None),
]

with sync_playwright() as p:
    browser = p.chromium.launch(executable_path="/usr/bin/google-chrome", args=["--no-sandbox"])
    bad = 0
    for name, mode, light, dark, path, (w, h), action in SHOTS:
        ctx = browser.new_context(viewport={"width": w, "height": h}, device_scale_factor=1, reduced_motion="reduce")
        page = ctx.new_page()
        errors = []
        page.on("pageerror", lambda e: errors.append(str(e)))
        page.on("console", lambda m: errors.append(m.text) if m.type == "error" else None)
        state = {"mode": mode, "light": light, "dark": dark, "accent": None, "custom": []}
        page.add_init_script(f"localStorage.setItem('runewatt.theme.v1', {json.dumps(json.dumps(state))});")
        page.goto(BASE + path + "?demo")
        page.wait_for_timeout(1400)
        if action == "builder":
            page.get_by_role("button", name="Create token").first.click()
            page.wait_for_timeout(500)
            page.get_by_role("radio", name="MCP agent (read + call lights)").click()
            page.wait_for_timeout(300)
        elif action == "custom":
            page.get_by_role("button", name="Create token").first.click()
            page.wait_for_timeout(500)
            page.get_by_role("dialog").get_by_label("Name").fill("Garage helper")
            page.get_by_role("radio", name="Lights & switches control").click()
            page.get_by_role("radio", name="Custom").click()
            page.get_by_label("Control devices: add a pattern").fill("cover")
            page.get_by_label("Control devices: add a pattern").press("Enter")
            page.wait_for_timeout(300)
        elif action == "reveal":
            page.get_by_role("button", name="Create token").first.click()
            page.wait_for_timeout(500)
            page.get_by_role("dialog").get_by_label("Name").fill("Living room tablet")
            page.get_by_role("dialog").get_by_role("button", name="Create token").click()
            page.wait_for_timeout(900)
        elif action == "api":
            page.get_by_role("button", name="tokens").first.click()
            page.wait_for_timeout(200)
            page.get_by_role("button", name="POST /api/runewatt/tokens").click()
            page.wait_for_timeout(300)
        elif action == "ws":
            page.get_by_role("tab", name="WebSocket").click()
            page.wait_for_timeout(200)
            page.locator("button.op-row", has_text="call_service").click()
            page.wait_for_timeout(300)
        elif action == "mcp":
            page.get_by_role("tab", name="MCP for agents").click()
            page.wait_for_timeout(300)
        page.screenshot(path=f"{OUT}/{name}.png", full_page=False)
        if errors:
            bad += 1
            print(name, "ERRORS:", errors)
        ctx.close()
    browser.close()
    print("done", "with errors" if bad else "clean")
