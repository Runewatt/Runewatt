"""Screenshots of the showcase dashboards (demo mode): every card type, tap/hold, visibility,
section layout and themes.

Usage: python scripts/showcase_screenshots.py [base_url] [chrome_path]
Expects `vite preview` running (npm run build && npx vite preview). Writes
screenshots/showcase-*.png and fails loudly on page errors.
"""
import json
import re
import sys
from playwright.sync_api import sync_playwright

BASE = sys.argv[1] if len(sys.argv) > 1 else "http://127.0.0.1:4173"
CHROME = sys.argv[2] if len(sys.argv) > 2 else None
OUT = "screenshots"
errors = []
skipped = []


def ctx_for(browser, w, h, mode="dark", scale=1):
    ctx = browser.new_context(viewport={"width": w, "height": h}, device_scale_factor=scale, reduced_motion="reduce")
    page = ctx.new_page()
    page.on("pageerror", lambda e: errors.append(str(e)))
    page.on("console", lambda m: errors.append(m.text) if m.type == "error" else None)
    state = {"mode": mode, "light": "porcelain", "dark": "dusk", "accent": None, "custom": []}
    page.add_init_script(f"localStorage.setItem('runewatt.theme.v1', {json.dumps(json.dumps(state))});")
    return ctx, page


def go(page, dash):
    page.goto(f"{BASE}/{'' if dash == 'home' else 'd/' + dash}?demo")
    page.wait_for_timeout(2200)


def shot(page, name, full=True):
    page.wait_for_timeout(600)
    if full:
        # Grow the viewport to the page instead of full_page, so fixed backgrounds, the nav
        # rail and the editing dock cover the whole picture.
        vp = page.viewport_size
        h = page.evaluate("document.documentElement.scrollHeight")
        page.set_viewport_size({"width": vp["width"], "height": max(h, vp["height"])})
        page.wait_for_timeout(500)
        page.screenshot(path=f"{OUT}/showcase-{name}.png")
        page.set_viewport_size(vp)
    else:
        page.screenshot(path=f"{OUT}/showcase-{name}.png")
    print("wrote", name)


def attempt(name, fn):
    try:
        fn()
    except Exception as e:  # interactive shots are best effort; report them
        skipped.append(f"{name}: {e}")


with sync_playwright() as p:
    launch = {"executable_path": CHROME} if CHROME else {}
    browser = p.chromium.launch(**launch)

    # Overview in the app's own dark and light themes (no dashboard theme set).
    for mode in ("dark", "light"):
        ctx, page = ctx_for(browser, 1440, 1000, mode)
        go(page, "showcase-overview")
        shot(page, f"overview-{mode}")
        ctx.close()

    # Rooms: three sections across on a wide screen, then the same at tablet width.
    ctx, page = ctx_for(browser, 1680, 1000, "light")
    go(page, "showcase-rooms")
    shot(page, "rooms-wide")
    page.set_viewport_size({"width": 900, "height": 1000})
    page.wait_for_timeout(700)
    shot(page, "rooms-tablet")
    ctx.close()

    for dash, mode in (("showcase-wall", "dark"), ("showcase-rules", "light"), ("showcase-history", "dark"), ("showcase-style", "light")):
        ctx, page = ctx_for(browser, 1440, 1000, mode)
        go(page, dash)
        shot(page, dash.removeprefix("showcase-"))
        if dash == "showcase-rules":
            # Editors see every card, with hidden ones dimmed and labelled.
            page.get_by_role("button", name="Edit").first.click()
            page.wait_for_timeout(900)
            shot(page, "rules-editing")
        if dash == "showcase-wall":
            def hold_lock():
                el = page.get_by_role("button", name=re.compile("Lock up")).first
                el.scroll_into_view_if_needed()
                box = el.bounding_box()
                page.mouse.move(box["x"] + box["width"] / 2, box["y"] + box["height"] / 2)
                page.mouse.down()
                page.wait_for_timeout(800)
                page.mouse.up()
                page.wait_for_timeout(600)
                shot(page, "wall-hold-confirm", full=False)
                page.keyboard.press("Escape")
                page.wait_for_timeout(400)

            attempt("wall-hold-confirm", hold_lock)

            def card_sheet():
                page.get_by_role("button", name="Edit").first.click()
                page.wait_for_timeout(900)
                page.get_by_role("button", name=re.compile("^Edit Lock up")).first.click()
                page.wait_for_timeout(700)
                sheet = page.get_by_role("dialog")
                sheet.get_by_text("When tapped or held").evaluate("e => e.scrollIntoView({ block: 'start' })")
                page.wait_for_timeout(400)
                shot(page, "editor-tap-hold", full=False)
                page.keyboard.press("Escape")
                page.wait_for_timeout(400)
                page.get_by_role("button", name="Add card").first.click()
                page.wait_for_timeout(600)
                shot(page, "editor-card-types", full=False)
                page.keyboard.press("Escape")

            attempt("editor", card_sheet)
        ctx.close()

    # Overview: arming asks first, in the app's own sheet.
    ctx, page = ctx_for(browser, 1440, 1000, "dark")
    go(page, "showcase-overview")

    def arm():
        page.get_by_role("button", name=re.compile("Arm away")).first.click()
        page.wait_for_timeout(700)
        shot(page, "alarm-confirm", full=False)

    attempt("alarm-confirm", arm)
    ctx.close()

    # Phones: one column, screen conditions switch cards.
    for dash, mode in (("showcase-overview", "dark"), ("showcase-rules", "light")):
        ctx, page = ctx_for(browser, 390, 844, mode, scale=2)
        go(page, dash)
        shot(page, "phone-" + dash.removeprefix("showcase-"))
        ctx.close()
    browser.close()

if skipped:
    print("SKIPPED:", *skipped, sep="\n  ")
if errors:
    print("PAGE ERRORS:", errors)
    sys.exit(1)
