"""Add content hashes to local asset URLs in the Pages build."""
import hashlib
import re
from pathlib import Path

ASSETS = (
    "theme.js", "theme.css", "site.css", "site.js", "style.css",
    "release-data.js", "zh-CN.js", "app.js",
    "assets/android-release-qr.svg", "assets/app-icon.png",
    "ui/macOS/menu-connected.svg",
    "ui/mobile/status-connected.svg",
    "ui/mobile/diagnostics.svg",
)


UI_ASSETS = (
    "../theme.js", "../theme.css", "../site.css", "../site.js",
    "../zh-CN.js", "../assets/app-icon.png", "ui.css",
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
    for page in ("index.html", "spec.html"):
        version_page(site / "ui" / page, UI_ASSETS)


if __name__ == "__main__":
    version_assets(Path(__file__).resolve().parents[1] / "website")
