"""Add content hashes to local asset URLs in the Pages build."""
import hashlib
import re
from pathlib import Path

ASSETS = (
    "theme.js", "theme.css", "site.css", "site.js", "style.css",
    "release-data.js", "zh-CN.js", "app.js",
    "assets/android-release-qr.svg", "assets/app-icon.png",
    "ui/windows/status-connected.svg",
    "ui/macOS/menu-connected.svg",
    "ui/mobile/status-connected.svg",
    "ui/mobile/diagnostics.svg",
)


SHARED_ASSETS = (
    "theme.js", "theme.css", "site.css", "site.js", "zh-CN.js", "assets/app-icon.png",
)


def version_page(index, assets):
    html = index.read_text(encoding="utf-8")
    for path in assets:
        version = hashlib.sha256((index.parent / path).read_bytes()).hexdigest()[:12]
        pattern = rf'(?<=\s)(src|href)="{re.escape(path)}(?:\?v=[^"]*)?"'
        html, count = re.subn(pattern, rf'\1="{path}?v={version}"', html)
        if not count:
            raise ValueError(f"Missing asset reference in {index}: {path}")
    index.write_text(html, encoding="utf-8")


def version_assets(site):
    version_page(site / "index.html", ASSETS)
    version_page(site / "preview.html", (*SHARED_ASSETS, "ui/ui.css", "ui/languages.js"))
    version_page(site / "docs.html", (*SHARED_ASSETS, "docs/docs.css", "docs/docs.js"))
    nested = tuple("../" + path for path in SHARED_ASSETS)
    version_page(site / "ui" / "spec.html", (*nested, "ui.css"))
    for page in (site / "docs").glob("*.html"):
        version_page(page, (*nested, "docs.css", "docs.js"))


if __name__ == "__main__":
    version_assets(Path(__file__).resolve().parents[1] / "website")
