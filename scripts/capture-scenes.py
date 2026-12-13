"""Capture the synthetic guide scenes served by capture-guide-screenshots.mjs."""
import json
from pathlib import Path
import sys

from playwright.sync_api import sync_playwright


def main(base, executable, output, scenes):
    with sync_playwright() as pw:
        browser = pw.chromium.launch(executable_path=executable, headless=True)
        for scene in json.loads(scenes):
            viewport = {key: scene[key] for key in ("width", "height")}
            page = browser.new_page(viewport=viewport, device_scale_factor=1)
            page.goto(base + scene["url"])
            page.locator("#root > *").first.wait_for()
            page.evaluate("document.fonts.ready")
            page.wait_for_timeout(450)
            if scene["url"].startswith("/judge"):
                assert page.evaluate("document.documentElement.scrollWidth <= innerWidth"), scene
            target = Path(output) / scene["file"]
            staging = target.with_suffix(".tmp")
            staging.write_bytes(page.screenshot(animations="disabled"))
            staging.replace(target)
            page.close()
            print(scene["file"])
        browser.close()


if __name__ == "__main__":
    main(*sys.argv[1:])
