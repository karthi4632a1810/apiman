"""Smoke-test an already running local dashboard, gateway and management API."""
import os

from playwright.sync_api import expect, sync_playwright


def assert_no_horizontal_overflow(page):
    for width in (320, 390, 768, 1024, 1440):
        page.set_viewport_size({"width": width, "height": 840})
        assert page.evaluate("document.documentElement.scrollWidth <= innerWidth"), width


def assert_no_browser_token_storage(page):
    counts = page.evaluate("[localStorage.length, sessionStorage.length]")
    assert counts == [0, 0], counts


def check_dashboard(page):
    dashboard_url = os.getenv("DASHBOARD_URL", "http://127.0.0.1:1008").rstrip("/") + "/"
    email = os.environ["APIMAN_TEST_EMAIL"]
    password = os.environ["APIMAN_TEST_PASSWORD"]

    errors = []
    page.on("pageerror", lambda error: errors.append(str(error)))
    page.clock.install()
    page.goto(dashboard_url)
    page.wait_for_load_state("networkidle")

    # 1. Unauthenticated gate + responsive check + validation + failed login.
    expect(page.get_by_role("heading", name="Sign in")).to_be_visible()
    assert_no_horizontal_overflow(page)
    page.set_viewport_size({"width": 1280, "height": 840})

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

    # 2. Successful sign-in + current user & role display + readiness panels.
    page.get_by_label("Password", exact=True).fill(password)
    page.get_by_role("button", name="Sign in").click()

    expect(page.get_by_text("Both services ready")).to_be_visible()
    expect(page.get_by_text(email)).to_be_visible()
    expect(page.get_by_text("Super Admin")).to_be_visible()
    expect(page.get_by_text("Organization Owner")).to_be_visible()
    assert_no_browser_token_storage(page)

    switch = page.get_by_role("switch")
    switch.click()
    expect(switch).to_have_attribute("aria-checked", "false")
    page.clock.fast_forward(31_000)
    rows = page.locator("summary")
    expect(rows).to_have_count(2)

    rows.first.click()
    page.get_by_role("button", name="Copy request ID").first.click()
    expect(page.get_by_text("Copied", exact=True)).to_be_visible()
    rows.nth(1).click()
    ids = page.locator(".identifier code").all_text_contents()
    assert page.evaluate("navigator.clipboard.readText()") == ids[0]
    assert ids[0] != ids[2] and ids[1] == ids[3] and "Unavailable" not in ids

    assert_no_horizontal_overflow(page)
    page.set_viewport_size({"width": 1280, "height": 840})

    # Simulate one lost response in this tab without interrupting a shared service.
    page.route("**/status/management-api", lambda route: route.abort(), times=1)
    switch.click()
    page.clock.fast_forward(31_000)
    expect(page.get_by_text("1 service needs attention")).to_be_visible()
    page.get_by_role("button", name="Check now").click()
    expect(page.get_by_text("Both services ready")).to_be_visible()
    page.get_by_label("Issues only").check()
    expect(rows).to_have_count(1)
    page.get_by_label("Filter by service").select_option("gateway")
    expect(page.get_by_text("No issues in the selected checks.")).to_be_visible()

    # 3. Phase 2B Control Plane: Applications, Environments, One-Time Key, Rotate, Revoke.
    page.get_by_role("button", name="Applications & Keys").click()
    expect(page.get_by_role("heading", name="Applications & Keys")).to_be_visible()
    page.get_by_label("Application name").fill("Gateway Consumer")
    page.get_by_label("Slug").fill("gateway-consumer")
    page.get_by_role("button", name="Create application").click()
    expect(page.get_by_role("button", name="Gateway Consumer")).to_be_visible()

    page.get_by_label("Environment name").select_option("production")
    page.get_by_role("button", name="Add environment").click()
    expect(page.locator(".env-chip")).to_contain_text("production")

    page.get_by_label("Key name").fill("Primary Runtime Key")
    page.get_by_role("button", name="Issue key").click()
    secret_banner = page.get_by_label("Generated API key")
    expect(secret_banner).to_be_visible()
    secret_value = secret_banner.locator("code").text_content()
    assert secret_value and secret_value.startswith("apm_prd_")
    secret_banner.get_by_role("button", name="Copy key").click()
    expect(secret_banner.get_by_text("Copied", exact=True)).to_be_visible()
    assert page.evaluate("navigator.clipboard.readText()") == secret_value
    assert_no_browser_token_storage(page)
    secret_banner.get_by_role("button", name="Dismiss").click()
    expect(secret_banner).to_be_hidden()

    page.get_by_role("button", name="Rotate").first.click()
    expect(secret_banner).to_be_visible()
    rotated_secret = secret_banner.locator("code").text_content()
    assert rotated_secret and rotated_secret != secret_value
    secret_banner.get_by_role("button", name="Dismiss").click()
    expect(page.locator(".key-row")).to_have_count(2)

    page.get_by_role("button", name="Revoke").first.click()
    expect(page.get_by_role("button", name="Revoke")).to_have_count(0)
    assert_no_horizontal_overflow(page)
    page.set_viewport_size({"width": 1280, "height": 840})

    # 3b. Phase 3 Providers: 6-provider catalog, create connection, rotate, assign/unassign.
    page.get_by_role("button", name="Providers").click()
    expect(page.get_by_role("heading", name="Providers & Encrypted Vault")).to_be_visible()
    expect(page.locator(".catalog-card")).to_have_count(6)
    provider_secret_1 = "sk-browser-provider-secret-1"
    provider_secret_2 = "sk-browser-provider-secret-2"
    page.get_by_label("Connection name").fill("OpenRouter Primary")
    page.get_by_label("Upstream credential").fill(provider_secret_1)
    page.get_by_role("button", name="Create connection").click()
    conn_row = page.locator(".audit-row").filter(has_text="OpenRouter Primary")
    expect(conn_row).to_be_visible()
    expect(conn_row).to_contain_text("(v1, v1)")

    page.get_by_role("button", name="Rotate credential").first.click()
    page.get_by_label("New credential for OpenRouter Primary").fill(provider_secret_2)
    page.get_by_role("button", name="Save rotation").click()
    expect(conn_row).to_contain_text("(v2, v1)")

    page.get_by_role("button", name="Assign connection").click()
    expect(page.get_by_role("button", name="Unassign")).to_be_visible()
    assert_no_horizontal_overflow(page)
    page.set_viewport_size({"width": 1280, "height": 840})

    # 4. Members & Audit views.
    page.get_by_role("button", name="Members").click()
    expect(page.get_by_role("heading", name="Members & Organizations")).to_be_visible()
    page.locator("#member-email").fill("developer@apiman.test")
    page.locator("#member-name").fill("Console Developer")
    page.get_by_role("button", name="Add member").click()
    expect(page.get_by_text("developer@apiman.test")).to_be_visible()

    page.get_by_role("button", name="Audit").click()
    expect(page.get_by_role("heading", name="Audit log")).to_be_visible()
    expect(page.get_by_text("api_key.issued").first).to_be_visible()
    expect(page.get_by_text("api_key.rotated").first).to_be_visible()
    expect(page.get_by_text("api_key.revoked").first).to_be_visible()
    expect(page.get_by_text("provider_connection.created").first).to_be_visible()
    expect(page.get_by_text("provider_connection.rotated").first).to_be_visible()
    audit_text = page.get_by_label("Audit events").inner_text()
    assert (
        secret_value not in audit_text
        and rotated_secret not in audit_text
        and provider_secret_1 not in audit_text
        and provider_secret_2 not in audit_text
    )

    # 5. Reload stays signed in via HttpOnly session cookie (nothing in browser storage).
    page.reload()
    page.wait_for_load_state("networkidle")
    expect(page.get_by_text("Both services ready")).to_be_visible()
    expect(page.get_by_text(email)).to_be_visible()
    assert_no_browser_token_storage(page)

    # 6. Sign out revokes session and keeps user signed out across reload.
    page.get_by_role("button", name="Sign out").click()
    expect(page.get_by_role("heading", name="Sign in")).to_be_visible()
    expect(page.get_by_text("You have signed out.")).to_be_visible()
    page.reload()
    page.wait_for_load_state("networkidle")
    expect(page.get_by_role("heading", name="Sign in")).to_be_visible()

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
