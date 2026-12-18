"""Smoke-test an already running local dashboard, gateway and management API."""
import os

from playwright.sync_api import expect, sync_playwright


def assert_no_horizontal_overflow(page, *, check_theme_position=False):
    # Resizing during snapshot capture invalidates the browser's view transition.
    page.wait_for_function(
        "!CSS.supports('selector(:active-view-transition)') || !document.documentElement.matches(':active-view-transition')"
    )
    for width in (320, 390, 768, 1024, 1440):
        page.set_viewport_size({"width": width, "height": 840})
        assert page.evaluate("document.documentElement.scrollWidth <= innerWidth"), width
        if check_theme_position:
            box = page.locator(".theme-toggle").bounding_box()
            assert box and 0 <= box["y"] <= 64, (width, box)
            assert 0 <= width - (box["x"] + box["width"]) <= 64, (width, box)


def assert_theme(page, theme):
    target = "light" if theme == "dark" else "dark"
    color = "#06080f" if theme == "dark" else "#eef1f8"
    expect(page.locator("html")).to_have_attribute("data-theme", theme)
    expect(page.locator('meta[name="theme-color"]')).to_have_attribute("content", color)
    expect(page.locator(".theme-toggle")).to_have_count(1)
    expect(page.get_by_role("button", name=f"Switch to {target} mode")).to_be_visible()
    assert page.evaluate('localStorage.getItem("apiman-theme")') == theme


def assert_no_browser_token_storage(page):
    # Only the UI theme preference may persist; auth material must never be stored.
    stored = page.evaluate("[Object.keys(localStorage), Object.keys(sessionStorage)]")
    assert stored[1] == [], stored
    assert set(stored[0]) <= {"apiman-theme"}, stored


def check_dashboard(page):
    dashboard_url = os.getenv("DASHBOARD_URL", "http://127.0.0.1:1008").rstrip("/") + "/"
    email = os.environ["APIMAN_TEST_EMAIL"]
    password = os.environ["APIMAN_TEST_PASSWORD"]

    errors = []
    page.on("pageerror", lambda error: errors.append(str(error)))
    page.emulate_media(color_scheme="light", reduced_motion="no-preference")
    page.goto(dashboard_url)
    page.wait_for_load_state("networkidle")

    # 1. Unauthenticated gate + responsive check + validation + failed login.
    expect(page.get_by_role("heading", name="Sign in")).to_be_visible()
    assert_no_horizontal_overflow(page, check_theme_position=True)
    page.set_viewport_size({"width": 1280, "height": 840})
    supports_reveal = page.evaluate("""() => {
        if (!document.startViewTransition || !CSS.supports("selector(:active-view-transition-type(theme))"))
            return false;
        document.addEventListener("animationstart", function check(event) {
            if (event.animationName === "reveal-in" && event.pseudoElement === "::view-transition-new(root)") {
                window.themeRevealed = true;
                document.removeEventListener("animationstart", check);
            }
        });
        return true;
    }""")
    page.get_by_role("button", name="Switch to dark mode").click()
    assert_theme(page, "dark")
    if supports_reveal:
        page.wait_for_function("window.themeRevealed === true", timeout=5000)

    page.get_by_role("button", name="Sign in").click()
    expect(page.get_by_role("alert")).to_contain_text("valid administrator email")

    page.get_by_label("Email").fill(email)
    page.get_by_label("Password", exact=True).fill("wrong-password-123")
    toggle = page.get_by_role("button", name="Show password")
    toggle.click()
    expect(page.get_by_label("Password", exact=True)).to_have_attribute("type", "text")
    page.get_by_role("button", name="Hide password").click()
    expect(page.get_by_label("Password", exact=True)).to_have_attribute("type", "password")

    page.get_by_role("button", name="Sign in").click()
    expect(page.get_by_role("alert")).to_contain_text("Invalid email or password.")

    # 2. Successful sign-in + consolidated header + Overview traffic (no Service health section).
    page.get_by_label("Password", exact=True).fill(password)
    page.get_by_role("button", name="Sign in").click()

    expect(page.locator("header.session-bar .session-logo img.brand-logo")).to_be_visible()
    expect(page.locator("header.session-bar nav.workspace-nav")).to_be_visible()
    expect(page.locator("header.session-bar").get_by_role("button", name="Sign out")).to_be_visible()
    expect(page.locator(".role-pill")).to_have_count(0)
    expect(page.locator("header.session-bar .theme-toggle")).to_have_count(1)
    expect(page.get_by_role("button", name="WATI Apps")).to_have_count(0)
    expect(page.get_by_role("button", name="Members")).to_have_count(0)
    expect(page.get_by_role("heading", name="Service health")).to_have_count(0)
    expect(page.get_by_role("heading", name="Application traffic")).to_be_visible()
    assert_no_browser_token_storage(page)

    assert_theme(page, "dark")
    assert_no_horizontal_overflow(page)
    page.set_viewport_size({"width": 1280, "height": 840})
    # Wait two animation frames so Chromium commits the post-resize compositor frame before Space starts a ViewTransition.
    page.evaluate("() => new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r)))")
    page.get_by_role("button", name="Switch to light mode").press("Space")
    assert_theme(page, "light")
    if supports_reveal:
        page.wait_for_function("!document.documentElement.matches(':active-view-transition')")
        page.evaluate("""() => {
            window.navigationAnimations = [];
            document.addEventListener("animationstart", ({ pseudoElement }) => {
                if (pseudoElement.startsWith("::view-transition-group") || pseudoElement.endsWith("(root)"))
                    window.navigationAnimations.push(pseudoElement);
            });
        }""")

    # 3. Control Plane: Applications (Name + Password, Search, Multi-select Services, Rate limits).
    page.get_by_role("button", name="Applications", exact=True).click()
    expect(page.get_by_role("heading", name="Applications", level=1)).to_be_visible()
    page.get_by_label("Application name").fill("Gateway Consumer")
    page.get_by_label("Password", exact=True).fill("consumer-pass-123")
    page.get_by_role("button", name="Create application").click()
    expect(page.get_by_role("button", name="Gateway Consumer")).to_be_visible()

    # Search applications filters list cleanly.
    page.get_by_label("Search applications").fill("nonexistent")
    expect(page.get_by_text('No applications matching "nonexistent".')).to_be_visible()
    page.get_by_label("Search applications").fill("Gateway")
    expect(page.get_by_role("button", name="Gateway Consumer")).to_be_visible()
    page.get_by_label("Search applications").fill("")

    # Change Bearer password inline.
    page.get_by_role("button", name="Change password").click()
    page.get_by_label("New Bearer password").fill("consumer-pass-456")
    page.get_by_role("button", name="Save password").click()
    expect(page.get_by_text('Updated Bearer password for "Gateway Consumer".')).to_be_visible()

    # Multi-select services (WATI + Sarvam AI), configure rate limit, then test clearing to 0.
    page.get_by_role("button", name="Select application services").click()
    menu = page.get_by_role("group", name="Available services")
    menu.get_by_label("WATI").check()
    menu.get_by_label("Sarvam AI").check()
    page.get_by_role("button", name="Select application services").click()

    svc_table = page.get_by_role("region", name="Application details and services").locator(".cp-services-table")
    expect(svc_table).to_be_visible()
    expect(svc_table.get_by_role("columnheader", name="Service Name")).to_be_visible()
    expect(svc_table.get_by_role("columnheader", name="Total API Calls")).to_be_visible()
    expect(svc_table.get_by_role("columnheader", name="Success")).to_be_visible()
    expect(svc_table.get_by_role("columnheader", name="Failed")).to_be_visible()
    expect(svc_table.locator("tbody tr")).to_have_count(2)

    page.get_by_role("button", name="Edit rate limit for WATI").click()
    modal = page.get_by_role("dialog", name="Rate Limit · WATI")
    expect(modal).to_be_visible()
    modal.get_by_label("Per second (req/s)").fill("10")
    modal.get_by_label("Per minute (req/min)").fill("1000")
    modal.get_by_label("Per hour (req/hr)").fill("10000")
    modal.get_by_role("button", name="Save limit").click()
    expect(svc_table).to_contain_text("10/sec · 1,000/min · 10,000/hr")

    page.get_by_role("button", name="Edit rate limit for WATI").click()
    modal = page.get_by_role("dialog", name="Rate Limit · WATI")
    modal.get_by_role("button", name="Remove limit").click()
    expect(svc_table.locator("tbody tr").filter(has_text="WATI")).to_contain_text("Unlimited")

    page.get_by_role("button", name="Select application services").click()
    menu = page.get_by_role("group", name="Available services")
    menu.get_by_role("button", name="Clear selection").click()
    expect(page.get_by_text("No services selected for Gateway Consumer.")).to_be_visible()
    page.get_by_role("button", name="Select application services").click()

    # Single-credential model: Advanced Environments & Scoped API Keys is hidden,
    # and a separate app variant (e.g. suffix "2") can be created with its own password.
    expect(page.get_by_text("Advanced: Environments")).to_have_count(0)
    page.get_by_label("Application name").fill("Gateway Consumer 2")
    page.get_by_label("Password", exact=True).fill("consumer2-pass-789")
    page.get_by_role("button", name="Create application").click()
    expect(page.get_by_role("button", name="Gateway Consumer 2")).to_be_visible()
    page.get_by_role("button", name="Select application services").click()
    page.get_by_role("group", name="Available services").get_by_label("WATI").check()
    page.get_by_role("button", name="Select application services").click()
    expect(svc_table).to_contain_text("WATI")
    assert_no_horizontal_overflow(page)
    page.set_viewport_size({"width": 1280, "height": 840})

    # 3b. Services view: left services list, right applications analytics + rate-limit settings, no connection form.
    page.get_by_role("button", name="Services", exact=True).click()
    expect(page.get_by_role("heading", name="Services", level=1)).to_be_visible()
    expect(page.get_by_text("Create connection")).to_have_count(0)
    expect(page.get_by_text("Application assignments")).to_have_count(0)
    services_aside = page.get_by_role("complementary", name="Services")
    for svc_name in ("WATI", "Groq", "Sarvam AI", "OpenRouter", "Google Gemini"):
        expect(services_aside).to_contain_text(svc_name)

    page.get_by_label("Search services").fill("Sarvam")
    expect(services_aside).to_contain_text("Sarvam AI")
    expect(services_aside).not_to_contain_text("OpenRouter")
    page.get_by_label("Search services").fill("")

    if supports_reveal:
        # Switching top-level sections must leave the page and menu icons stationary.
        assert page.evaluate("window.navigationAnimations") == []
    services_aside.locator(".cp-list-item").filter(has_text="WATI").click()
    usage_table = page.get_by_role("region", name="Service details and application usage").locator(".cp-services-table")
    expect(usage_table).to_be_visible()
    expect(usage_table.get_by_role("columnheader", name="Application Name")).to_be_visible()
    expect(usage_table.get_by_role("columnheader", name="Total API Calls")).to_be_visible()
    expect(usage_table.get_by_role("columnheader", name="Success")).to_be_visible()
    expect(usage_table.get_by_role("columnheader", name="Failed")).to_be_visible()
    expect(usage_table).to_contain_text("Gateway Consumer 2")

    page.get_by_role("button", name="Edit rate limit for Gateway Consumer 2").click()
    svc_modal = page.get_by_role("dialog", name="Rate Limit · Gateway Consumer 2")
    expect(svc_modal).to_be_visible()
    svc_modal.get_by_label("Per minute (req/min)").fill("1000")
    svc_modal.get_by_role("button", name="Save limit").click()
    expect(usage_table).to_contain_text("1,000/min")

    page.get_by_role("button", name="Edit rate limit for Gateway Consumer 2").click()
    svc_modal = page.get_by_role("dialog", name="Rate Limit · Gateway Consumer 2")
    svc_modal.get_by_role("button", name="Remove limit").click()
    expect(usage_table).to_contain_text("Unlimited")

    # Only the clicked application name and WATI travel to the heading and back.
    if supports_reveal:
        page.evaluate("window.navigationAnimations.length = 0")
    open_app = usage_table.locator("button.cp-app-open-btn").filter(has_text="Gateway Consumer 2")
    assignment = open_app.get_attribute("id").removeprefix("open-app-")
    title_group = f"::view-transition-group(app-title-{assignment})"
    open_app.click()
    expect(page.get_by_role("heading", name="Gateway Consumer 2 · WATI", level=1)).to_be_visible()
    expect(page.get_by_role("button", name="Back to WATI")).to_be_visible()
    if supports_reveal:
        page.wait_for_function("group => window.navigationAnimations.includes(group)", arg=title_group)
        page.wait_for_function("!document.documentElement.matches(':active-view-transition')")
    page.get_by_role("button", name="Back to WATI").click()
    expect(usage_table).to_be_visible()
    expect(open_app).to_be_focused()
    if supports_reveal:
        page.wait_for_function(
            "group => window.navigationAnimations.filter(name => name === group).length === 2", arg=title_group
        )
        page.wait_for_function("!document.documentElement.matches(':active-view-transition')")
        animations = page.evaluate("window.navigationAnimations")
        services = [name for name in animations if name.startswith("::view-transition-group(service-title-")]
        assert len(services) == 2 and services[0] == services[1], animations
        assert len(animations) == 4, animations

    assert_no_horizontal_overflow(page)
    page.set_viewport_size({"width": 1280, "height": 840})

    # 4. Audit & Activity Monitor view with category/menu/service/application filters.
    page.get_by_role("button", name="Audit", exact=True).click()
    expect(page.get_by_role("heading", name="Audit log & Activity monitor")).to_be_visible()
    expect(page.get_by_label("Super Admin live activity monitor")).to_be_visible()
    expect(page.get_by_text("application.created").first).to_be_visible()
    expect(page.get_by_text("application.password_updated").first).to_be_visible()
    expect(page.get_by_text("application.services_updated").first).to_be_visible()
    expect(page.get_by_text("usage_policy.upserted").first).to_be_visible()

    page.get_by_role("group", name="Filter audit logs by category").get_by_role("button", name="Menus").click()
    expect(page.get_by_text("ui.menu_entered").first).to_be_visible()
    page.get_by_role("group", name="Filter audit logs by category").get_by_role("button", name="All categories").click()
    page.get_by_label("Filter by service").select_option("wati")
    page.get_by_label("Filter by menu").select_option("services")
    expect(page.get_by_text("ui.application_opened").first).to_be_visible()
    page.get_by_role("button", name="Clear filters").click()

    audit_text = page.get_by_label("Audit events").inner_text()
    assert (
        "consumer-pass-123" not in audit_text
        and "consumer-pass-456" not in audit_text
        and "consumer2-pass-789" not in audit_text
    )

    # 5. Reload retains the session cookie and the explicit theme over a new system preference.
    page.emulate_media(color_scheme="dark")
    page.reload()
    page.wait_for_load_state("networkidle")
    expect(page.get_by_role("heading", name="Application traffic")).to_be_visible()
    expect(page.locator("header.session-bar .session-logo img.brand-logo")).to_be_visible()
    assert_no_browser_token_storage(page)
    assert_theme(page, "light")

    # 6. Sign out revokes session and keeps user signed out across reload.
    page.get_by_role("button", name="Sign out").click()
    expect(page.get_by_role("heading", name="Sign in")).to_be_visible()
    expect(page.get_by_text("You have signed out.")).to_be_visible()
    assert_theme(page, "light")
    page.reload()
    page.wait_for_load_state("networkidle")
    expect(page.get_by_role("heading", name="Sign in")).to_be_visible()
    assert_theme(page, "light")

    assert not errors, errors


if __name__ == "__main__":
    with sync_playwright() as playwright:
        browser = playwright.chromium.launch(
            headless=True, channel=os.getenv("PLAYWRIGHT_CHROMIUM_CHANNEL")
        )
        try:
            check_dashboard(browser.new_page(permissions=["clipboard-write", "clipboard-read"]))
            print("Dashboard smoke checks passed")
        finally:
            browser.close()
