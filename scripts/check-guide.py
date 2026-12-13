"""Exercise the local handbook in Edge without network access and print the desk card."""
import re
import tomllib
from pathlib import Path

from playwright.sync_api import sync_playwright


ROOT = Path(__file__).resolve().parents[1]
VERSION = tomllib.loads((ROOT / "Cargo.toml").read_text(encoding="utf-8"))["workspace"]["package"]["version"]
OUTPUT = ROOT / "target" / "release-assets"
GUIDE = OUTPUT / f"ChampTKD-{VERSION}-guide.html"
DESK = OUTPUT / f"ChampTKD-{VERSION}-desk.pdf"


def main():
    errors = []
    with sync_playwright() as pw:
        browser = pw.chromium.launch(channel="msedge", headless=True)
        page = browser.new_page(offline=True)
        page.on("pageerror", lambda e: errors.append(str(e)))
        page.on("request", lambda r: errors.append(r.url) if r.url.startswith("http") else None)
        page.goto(GUIDE.as_uri())
        assert page.evaluate("Array.from(document.images).every(img => img.naturalWidth && img.alt)")
        assert page.locator("img").count() > 0
        assert page.evaluate("""() => [...document.links].every(link =>
            link.getAttribute('href').startsWith('https://') ||
            (link.hash && document.getElementById(link.hash.slice(1))))""")
        for width, height in [(360, 640), (800, 540), (1366, 768)]:
            page.set_viewport_size({"width": width, "height": height})
            for name in ("home", "start", "secretary", "mat", "judges", "network", "power", "desk"):
                page.locator(f'nav a[href="#{name}"]').click()
                page.locator(f"article#{name}").wait_for()
                assert page.locator("article:visible").count() == 1
                assert page.evaluate("document.documentElement.scrollWidth <= innerWidth"), (name, width)
            page.locator("footer a").click()
            assert page.locator("#desk").is_visible()
            print(f"{width} x {height}: all chapters OK")
        assert not errors, errors
        pdf = page.pdf(prefer_css_page_size=True, print_background=True)
        # Chromium emits a separate /Page dictionary for each printed sheet.
        assert len(re.findall(rb"/Type\s*/Page\b", pdf)) == 1, "The desk card must fit one page"
        DESK.write_bytes(pdf)
        print(DESK)
        browser.close()


if __name__ == "__main__":
    main()
