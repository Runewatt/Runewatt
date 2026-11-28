"""Screenshots of dashboards, dashboard themes and theme packs (demo mode).

Usage: python3 scripts/dash_screenshots.py [base_url]   (expects `vite preview` running)
Writes screenshots/v03-dash-*.png. Fails loudly on page errors.
"""
import json
import sys
from playwright.sync_api import sync_playwright

BASE = sys.argv[1] if len(sys.argv) > 1 else "http://127.0.0.1:4173"
OUT = "screenshots"
errors = []


def ctx_for(browser, w, h, mode="dark"):
    ctx = browser.new_context(viewport={"width": w, "height": h}, device_scale_factor=1, reduced_motion="reduce")
    page = ctx.new_page()
    page.on("pageerror", lambda e: errors.append(str(e)))
    page.on("console", lambda m: errors.append(m.text) if m.type == "error" else None)
    state = {"mode": mode, "light": "porcelain", "dark": "dusk", "accent": None, "custom": []}
    page.add_init_script(f"localStorage.setItem('runewatt.theme.v1', {json.dumps(json.dumps(state))});")
    return ctx, page


def shot(page, name, full=False):
    page.wait_for_timeout(700)
    page.screenshot(path=f"{OUT}/v03-dash-{name}.png", full_page=full)
    print("wrote", name)


def new_from_template(page, title):
    page.get_by_role("button", name="New dashboard").click()
    page.wait_for_timeout(500)
    page.get_by_role("button", name=title).first.click()
    page.wait_for_timeout(1500)


with sync_playwright() as p:
    browser = p.chromium.launch(executable_path="/usr/bin/google-chrome", args=["--no-sandbox"])

    # 1. Linen (pre-installed in the demo): Morning glance template + Home in Linen.
    ctx, page = ctx_for(browser, 1440, 1100, "light")
    page.goto(BASE + "/?demo")
    page.wait_for_timeout(1600)
    page.get_by_role("button", name="Theme").first.click()
    page.wait_for_timeout(500)
    shot(page, "theme-picker")
    page.get_by_role("button", name="Linen Warm paper").click()
    page.wait_for_timeout(1200)
    shot(page, "home-linen")
    new_from_template(page, "Morning glance")
    shot(page, "linen")

    # 2. Editor mode on Home (Linen), with a card sheet.
    page.get_by_role("tab", name="Home").click()
    page.wait_for_timeout(900)
    page.get_by_role("button", name="Edit").click()
    page.wait_for_timeout(800)
    shot(page, "editor")
    page.get_by_role("button", name="Add card").first.click()
    page.wait_for_timeout(500)
    shot(page, "add-card")
    page.get_by_role("button", name="Text A sentence").click()
    page.wait_for_timeout(500)
    shot(page, "card-sheet")
    page.keyboard.press("Escape")
    page.wait_for_timeout(300)
    page.get_by_role("button", name="Cancel").last.click()
    ctx.close()

    # 3. Neon Arcade: consent sheet from the catalog, install, Game night template.
    ctx, page = ctx_for(browser, 1440, 1100, "dark")
    page.goto(BASE + "/plugins?demo&browse=theme")
    page.wait_for_timeout(1600)
    shot(page, "browse-theme-packs")
    page.get_by_role("button", name="Review and install").first.click()
    page.wait_for_timeout(700)
    shot(page, "pack-consent")
    page.get_by_role("button", name="Install theme pack").click()
    page.wait_for_timeout(1000)
    page.get_by_role("link", name="Home").first.click()
    page.wait_for_timeout(1200)
    new_from_template(page, "Game night")
    page.wait_for_timeout(1500)
    shot(page, "neon-arcade")

    # 4. Mobile: Game night in Neon Arcade (same session: the demo keeps state in memory).
    page.set_viewport_size({"width": 390, "height": 1400})
    page.wait_for_timeout(800)
    shot(page, "mobile")
    page.set_viewport_size({"width": 1440, "height": 1100})
    page.wait_for_timeout(500)

    # 5. Theme editor (with both packs installed), reached in-app.
    page.get_by_role("button", name="Theme").first.click()
    page.wait_for_timeout(500)
    page.get_by_role("link", name="Make or edit a theme").click()
    page.wait_for_timeout(1800)
    shot(page, "theme-editor")
    page.get_by_role("button", name="New from app theme").click()
    page.wait_for_timeout(800)
    shot(page, "theme-editor-new")
    ctx.close()
    browser.close()

if errors:
    print("PAGE ERRORS:", errors)
    sys.exit(1)
