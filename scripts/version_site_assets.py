"""Add content hashes to local asset URLs in the Pages build."""
import hashlib
import re
from pathlib import Path

ASSETS = (
    "theme.js", "style.css", "release-data.js", "zh-CN.json", "app.js",
    "assets/android-release-qr.svg", "assets/app-icon.png",
    "assets/macOS/menu-connected.svg",
    "assets/mobile/status-connected.svg",
    "assets/mobile/diagnostics.svg",
)


def version_assets(site):
    index = site / "index.html"
    html = index.read_text(encoding="utf-8")
    for path in ASSETS:
        version = hashlib.sha256((site / path).read_bytes()).hexdigest()[:12]
        pattern = rf'(?<=\s)(src|href)="{re.escape(path)}(?:\?v=[^"]*)?"'
        html, count = re.subn(pattern, rf'\1="{path}?v={version}"', html)
        if not count:
            raise ValueError(f"Missing asset reference in index.html: {path}")
    index.write_text(html, encoding="utf-8")


if __name__ == "__main__":
    version_assets(Path(__file__).resolve().parents[1] / "website")
