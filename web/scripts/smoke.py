"""Interaction smoke test against `vite preview` in demo mode. Exits non-zero on failure."""
import sys
from playwright.sync_api import sync_playwright, expect

BASE = sys.argv[1] if len(sys.argv) > 1 else "http://127.0.0.1:4173"
fails = []
def check(name, fn):
    try:
        fn(); print("ok  ", name)
    except Exception as e:  # noqa: BLE001
        fails.append(name); print("FAIL", name, str(e).splitlines()[0])

with sync_playwright() as p:
    b = p.chromium.launch(executable_path="/usr/bin/google-chrome", args=["--no-sandbox"])
    page = b.new_page(viewport={"width": 1280, "height": 900})
    errors = []
    page.on("pageerror", lambda e: errors.append(str(e)))
    page.goto(BASE + "/")
    check("login shows demo button", lambda: page.get_by_role("button", name="Explore the demo house").click())
    page.wait_for_timeout(1200)

    pend = page.get_by_role("button", name="Pendants, off. Toggle.")
    check("toggle a light on (optimistic + confirmed)", lambda: (pend.click(), expect(page.get_by_role("button", name="Pendants, on. Toggle.")).to_be_visible(timeout=3000)))
    check("light tile glows when on", lambda: expect(page.locator("article.light.lit").filter(has_text="Pendants")).to_have_count(1))

    sw = page.get_by_role("switch", name="Coffee machine")
    check("switch toggles", lambda: (sw.click(), expect(sw).to_have_attribute("aria-checked", "true", timeout=3000)))

    lock = page.get_by_role("button", name="Front door: Locked. Unlock.")
    check("lock asks for a second tap", lambda: (lock.click(), expect(page.get_by_text("Tap again to unlock")).to_be_visible()))

    check("thermostat + raises target", lambda: (page.get_by_role("button", name="Raise target").click(), expect(page.locator(".target")).to_have_text("22.0°")))

    page.keyboard.press("Control+k")
    check("palette opens and filters by domain keyword", lambda: (page.keyboard.type("light porch"), expect(page.get_by_role("option").first).to_contain_text("Porch")))
    page.keyboard.press("Enter")
    check("palette command runs", lambda: expect(page.get_by_role("button", name="Porch, on. Toggle.")).to_be_visible(timeout=3000))

    page.get_by_role("link", name="Settings").click()
    page.wait_for_timeout(400)
    page.get_by_role("radio", name="Sodium").click()
    check("theme applies to <html>", lambda: expect(page.locator("html")).to_have_attribute("data-theme", "sodium"))
    page.get_by_role("radio", name="Light").click()
    check("mode switch pins light mode", lambda: expect(page.locator("html")).to_have_attribute("data-scheme", "light"))
    page.get_by_role("radio", name="Meadow").click()
    check("light slot choice applies", lambda: expect(page.locator("html")).to_have_attribute("data-theme", "meadow"))
    page.get_by_role("radio", name="Dark").click()
    check("dark mode shows the dark slot", lambda: expect(page.locator("html")).to_have_attribute("data-theme", "sodium"))
    page.get_by_role("button", name="Import a theme").click()
    page.get_by_role("textbox", name="Theme JSON").fill('{"id":"bad","name":"x","scheme":"dark","tokens":{}}')
    page.get_by_role("button", name="Import theme").click()
    check("invalid theme shows errors", lambda: expect(page.get_by_role("alert").first).to_contain_text("tokens.bg is missing"))
    page.get_by_role("button", name="Use the sample").click()
    page.get_by_role("button", name="Import theme").click()
    check("sample theme imports and applies", lambda: expect(page.locator("html")).to_have_attribute("data-theme", "midnight-garden"))

    page.get_by_role("link", name="Access tokens").click()
    page.wait_for_timeout(500)
    check("tokens list loads", lambda: expect(page.get_by_role("heading", name="Hallway tablet")).to_be_visible(timeout=3000))
    page.get_by_role("button", name="Create token").first.click()
    dlg = page.get_by_role("dialog")
    dlg.get_by_role("radio", name="Full admin").click()
    dlg.get_by_label("Name").fill("Smoke admin")
    check("high-risk token needs confirmation", lambda: expect(dlg.get_by_role("button", name="Create token")).to_be_disabled())
    dlg.locator("label.ack input").check()
    dlg.get_by_role("button", name="Create token").click()
    check("token is revealed once with the runewatt_ prefix", lambda: expect(dlg.get_by_test_id("token-secret")).to_have_text(__import__("re").compile(r"^runewatt_[A-Za-z0-9_-]{43}$"), timeout=3000))
    dlg.get_by_role("button", name="Done").click()
    check("new token is listed", lambda: expect(page.get_by_role("heading", name="Smoke admin")).to_be_visible())
    page.get_by_role("button", name="Revoke Smoke admin").click()
    page.get_by_role("button", name="Revoke Smoke admin").click()
    check("revoke removes it", lambda: expect(page.get_by_role("heading", name="Smoke admin")).to_have_count(0, timeout=3000))

    page.get_by_role("link", name="API and MCP").click()
    page.wait_for_timeout(400)
    page.get_by_role("searchbox", name="Search operations").fill("tokens post")
    check("API search filters operations", lambda: expect(page.locator("button.op-row")).to_have_count(1))
    page.get_by_role("tab", name="MCP for agents").click()
    page.get_by_role("button", name="Create an MCP token").click()
    check("MCP button opens the builder on the MCP preset", lambda: expect(page.get_by_role("dialog").get_by_role("radio", name="MCP agent (read + call lights)")).to_have_attribute("aria-checked", "true", timeout=3000))
    page.keyboard.press("Escape")
    page.wait_for_timeout(300)

    page.get_by_role("link", name="Plugins").click()
    page.wait_for_timeout(600)
    page.get_by_role("tab", name="Browse").click()
    page.get_by_role("button", name="Review and install").first.click()
    check("install sheet opens", lambda: expect(page.get_by_role("dialog")).to_contain_text("It's asking to"))
    # Energy tariffs is a Community listing (not signed by a trusted key): the sheet requires
    # an explicit acknowledgment before the install button enables.
    ack = page.get_by_role("dialog").locator("label.ack input")
    check("untrusted install needs acknowledgment", lambda: expect(page.get_by_role("dialog").get_by_role("button", name="Install with")).to_be_disabled())
    if ack.count():
        ack.check()
    page.get_by_role("dialog").get_by_role("button", name="Install with").click()
    page.wait_for_timeout(800)
    check("plugin installs", lambda: expect(page.locator(".toast").filter(has_text="Installed Energy tariffs")).to_be_visible(timeout=3000))
    check("installed list shows it", lambda: expect(page.locator("#panel-installed").get_by_role("heading", name="Energy tariffs")).to_be_visible(timeout=3000))

    page.get_by_role("link", name="Entities").click()
    page.wait_for_timeout(300)
    page.keyboard.press("/")
    page.keyboard.type("co2")
    page.keyboard.press("Enter")
    check("entity search + Enter opens drawer", lambda: expect(page.get_by_role("dialog")).to_contain_text("Last 24 hours"))
    check("drawer fits its sheet (nothing clipped on the right)", lambda: (lambda w: (_ for _ in ()).throw(AssertionError(w)) if w else None)(
        page.get_by_role("dialog").evaluate("d => { const r = d.getBoundingClientRect().right; return [...d.querySelectorAll('*')].filter(e => e.getBoundingClientRect().right > r + 1).map(e => e.className).slice(0, 3).join(' | ') }")))
    page.keyboard.press("Escape")
    check("Escape closes drawer", lambda: expect(page.get_by_role("dialog")).to_have_count(0))

    # Dashboards: edit Home, add a text card, save; theme editor; install a theme pack.
    page.get_by_role("link", name="Home").first.click()
    page.wait_for_timeout(600)
    page.get_by_role("button", name="Edit").click()
    check("dashboard editor opens", lambda: expect(page.get_by_text("Editing")).to_be_visible(timeout=3000))
    page.get_by_role("button", name="Add card").first.click()
    page.get_by_role("button", name="Text A sentence").click()
    page.get_by_role("dialog").locator("textarea").first.fill("Smoke says {{ state(sensor.outdoor_temperature) | round(0) }} degrees.")
    page.get_by_role("dialog").get_by_role("button", name="Add card").click()
    check("new card is drawn while editing", lambda: expect(page.locator("[data-card-id]").filter(has_text="Smoke says")).to_have_count(1, timeout=3000))
    page.get_by_role("button", name="Save").click()
    page.wait_for_timeout(600)
    check("saved dashboard keeps the card", lambda: (expect(page.get_by_text("Editing")).to_have_count(0, timeout=3000), expect(page.locator("[data-card-id]").filter(has_text="Smoke says")).to_be_visible()))

    page.get_by_role("button", name="Theme").first.click()
    page.get_by_role("link", name="Make or edit a theme").click()
    check("theme editor opens with a live preview", lambda: expect(page.get_by_text("Live preview")).to_be_visible(timeout=3000))

    page.get_by_role("link", name="Plugins").click()
    page.wait_for_timeout(400)
    page.get_by_role("tab", name="Browse").click()
    page.get_by_role("button", name="Theme packs").click()
    page.get_by_role("button", name="Review and install").first.click()
    check("theme pack consent asks for no permissions", lambda: expect(page.get_by_role("dialog")).to_contain_text("Changes appearance only"))
    page.get_by_role("dialog").get_by_role("button", name="Install theme pack").click()
    check("theme pack installs", lambda: expect(page.locator(".toast").filter(has_text="Neon Arcade")).to_be_visible(timeout=3000))

    check("no page errors", lambda: (_ for _ in ()).throw(Exception("; ".join(errors))) if errors else None)
    b.close()
print("FAILED:", fails if fails else "none")
sys.exit(1 if fails else 0)
