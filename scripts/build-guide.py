"""Build the portable operator handbook from the same Markdown as GitHub."""
import base64
import html
import os
import re
import tomllib
from pathlib import Path
from urllib.parse import quote, unquote, urlsplit

from markdown_it import MarkdownIt


ROOT = Path(__file__).resolve().parents[1]
GUIDE = ROOT / "docs" / "guide"
VERSION = tomllib.loads((ROOT / "Cargo.toml").read_text(encoding="utf-8"))["workspace"]["package"]["version"]
RELEASE_TAG = os.environ.get("CHAMPTKD_RELEASE_TAG", "").strip() or "main"
CHAPTERS = {
    GUIDE / "README.md": ("home", "С чего начать"),
    GUIDE / "01-quick-start.md": ("start", "Первый запуск"),
    GUIDE / "02-secretary.md": ("secretary", "Секретариат"),
    GUIDE / "03-mat-and-hardware.md": ("mat", "Оператор ковра"),
    GUIDE / "04-phone-judges.md": ("judges", "Телефоны судей"),
    GUIDE / "05-network-and-troubleshooting.md": ("network", "Сеть и восстановление"),
    GUIDE / "06-at-the-mat.md": ("desk", "Памятка для печати"),
    ROOT / "docs" / "live-power-vk.md": ("power", "Силомер и ВК"),
}


def resolve(match, chapter):
    attr, value = match.groups()
    parsed = urlsplit(html.unescape(value))
    if parsed.scheme == "https" and attr == "href":
        return match.group(0)
    target = (chapter.parent / unquote(parsed.path)).resolve()
    relative = target.relative_to(ROOT).as_posix()
    if not target.is_file() or parsed.scheme or parsed.netloc or parsed.fragment:
        raise ValueError(f"{chapter.name}: unexpected link {value}")
    if attr == "src":
        if target.parent != GUIDE / "images" or target.suffix != ".png":
            raise ValueError(f"Unexpected guide image: {relative}")
        return 'src="data:image/png;base64,' + base64.b64encode(target.read_bytes()).decode() + '"'
    if target in CHAPTERS:
        return f'href="#{CHAPTERS[target][0]}"'
    return f'href="https://github.com/JellyfishKa/ChampTKD/blob/{quote(RELEASE_TAG)}/{quote(relative)}"'


def main():
    parser = MarkdownIt("commonmark", {"html": True}).enable("table")
    articles, links = [], []
    for path, (key, name) in CHAPTERS.items():
        text = path.read_text(encoding="utf-8")
        # Replace the GitHub breadcrumb with the always available local chapter list.
        text = re.sub(r"^\[(?:Все инструкции|Документация)\]\(README.md\) · ChampTKD [\d.]+\s*$", "", text, flags=re.M)
        body = re.sub(r'(src|href)="([^"]+)"', lambda m: resolve(m, path), parser.render(text))
        body = body.replace("<table>", '<div class="table"><table>').replace("</table>", "</table></div>")
        if body.count("<h1>") != 1:
            raise ValueError(f"{path.name}: expected a single title")
        articles.append(f'<article id="{key}" tabindex="-1">\n{body}</article>')
        links.append(f'<a href="#{key}">{name}</a>')
    template = Path(__file__).with_name("guide-template.html").read_text(encoding="utf-8")
    page = template.replace("@VERSION@", VERSION).replace("@NAV@", "\n".join(links)).replace("@BODY@", "\n".join(articles))
    dest = ROOT / "target" / "release-assets" / f"ChampTKD-{VERSION}-guide.html"
    dest.parent.mkdir(parents=True, exist_ok=True)
    dest.write_text(page, encoding="utf-8")
    print(dest)


if __name__ == "__main__":
    main()
