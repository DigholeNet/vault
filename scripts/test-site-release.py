#!/usr/bin/env python3
"""Website build tests; no network or QR dependencies required."""
import hashlib
import importlib.util
import json
import re
import shutil
import tempfile
import unittest
from html.parser import HTMLParser
from pathlib import Path
from urllib.error import HTTPError
from unittest.mock import patch

from version_site_assets import ASSETS, version_assets

spec = importlib.util.spec_from_file_location("site_release", Path(__file__).with_name("update-site-release.py"))
site_release = importlib.util.module_from_spec(spec)
spec.loader.exec_module(site_release)
BASE = site_release.BASE


def release(names=()):
    return {
        "tag_name": "v0.2.0",
        "html_url": f"{BASE}/releases/tag/v0.2.0",
        "published_at": "2026-11-01T00:00:00Z",
        "assets": [{"name": name, "browser_download_url": f"{BASE}/releases/download/v0.2.0/{name}"} for name in names],
    }


class PageParser(HTMLParser):
    """Catch misplaced closing tags before browser error recovery changes the layout."""

    def __init__(self):
        super().__init__()
        self.stack = []
        self.ids = set()
        self.targets = set()
        self.assets = set()
        self.local_links = set()
        self.links = set()

    def handle_starttag(self, tag, attrs):
        attributes = dict(attrs)
        if tag == "a":
            self.links.add(attributes.get("href"))
        if "id" in attributes:
            identifier = attributes["id"]
            if identifier in self.ids:
                raise ValueError(f"Duplicate id: {identifier}")
            self.ids.add(identifier)
        for key in ("href", "src"):
            url = attributes.get(key, "")
            if url.startswith("#") and len(url) > 1:
                self.targets.add(url[1:])
            if url and not url.startswith(("#", "https:", "http:", "mailto:")):
                self.local_links.add(url.split("#")[0])
            if url.startswith("assets/") or url.endswith(".svg"):
                self.assets.add(url)
        if tag not in {"area", "base", "br", "col", "embed", "hr", "img", "input",
                       "link", "meta", "param", "source", "track", "wbr"}:
            self.stack.append(tag)

    def handle_endtag(self, tag):
        if not self.stack or self.stack.pop() != tag:
            raise ValueError(f"Unexpected </{tag}> at {self.getpos()}")


class PageTests(unittest.TestCase):
    def test_chinese_catalog(self):
        site = site_release.SITE
        source = (site / "zh-CN.js").read_text().strip()
        catalog = json.loads(source.removeprefix("window.vaultChinese = ").removesuffix(";"))
        for path in ("index.html", "site.js", "ui/index.html", "ui/spec.html"):
            text = (site / path).read_text()
            keys = set(re.findall(r'data-(?:label-|available-)?zh="([^"]+)"', text))
            self.assertFalse(keys - catalog.keys(), path)
            if path.startswith("ui/"):
                self.assertNotRegex(text, r"[一-鿿]", path)
        self.assertTrue(catalog["prototype"])
        self.assertTrue(catalog["prototype_help"])

    def test_structure_and_navigation(self):
        site = site_release.SITE
        for path in ("index.html", "ui/index.html", "ui/spec.html"):
            with self.subTest(path=path):
                source = site / path
                page = PageParser()
                page.feed(source.read_text())
                page.close()
                self.assertEqual(page.stack, [])
                self.assertEqual(page.targets - page.ids, set())
                for link in page.local_links:
                    target = (source.parent / link).resolve()
                    self.assertTrue(target.is_relative_to(site) and target.is_file(), link)
                if path == "index.html":
                    self.assertEqual(page.assets - set(ASSETS), set())
                    self.assertTrue({"ui/index.html", "ui/spec.html"} <= page.links)
                else:
                    self.assertIn("../index.html", page.links)


class AssetVersionTests(unittest.TestCase):
    def test_only_changed_assets_get_new_urls(self):
        with tempfile.TemporaryDirectory() as directory:
            site = Path(directory)
            shutil.copytree(site_release.SITE / "ui", site / "ui")
            index = site / "index.html"
            source = (site_release.SITE / "index.html").read_text()
            index.write_text(source)
            urls = {}
            expected = source
            for path in ASSETS:
                asset = site / path
                asset.parent.mkdir(parents=True, exist_ok=True)
                data = (site_release.SITE / path).read_bytes()
                asset.write_bytes(data)
                digest = hashlib.sha256(data).hexdigest()[:12]
                self.assertIn(f'"{path}"', source)
                urls[path] = f"{path}?v={digest}"
                expected = expected.replace(f'"{path}"', f'"{urls[path]}"')

            version_assets(site)
            self.assertEqual(index.read_text(), expected)
            version_assets(site)
            self.assertEqual(index.read_text(), expected)
            (site / "theme.js").write_bytes(b"abc")
            version_assets(site)
            updated = expected.replace(urls["theme.js"], "theme.js?v=ba7816bf8f01")
            self.assertEqual(index.read_text(), updated)
            for page in ("index.html", "spec.html"):
                ui = (site / "ui" / page).read_text()
                self.assertIn('../theme.js?v=ba7816bf8f01"', ui)
                self.assertIn('../' + urls['site.js'], ui)
                self.assertIn('href="ui.css?v=', ui)

    def test_missing_reference_leaves_html_untouched(self):
        with tempfile.TemporaryDirectory() as directory:
            site = Path(directory)
            (site / "theme.js").write_bytes(b"")
            index = site / "index.html"
            index.write_text("<head></head>")
            with self.assertRaisesRegex(ValueError, "theme.js"):
                version_assets(site)
            self.assertEqual(index.read_text(), "<head></head>")


class ReleaseSnapshotTests(unittest.TestCase):
    def test_empty_or_unstable_releases_do_not_offer_downloads(self):
        for data in [None, {"draft": True}, {"prerelease": True}]:
            state = site_release.release_snapshot(data)
            self.assertIsNone(state["version"])
            self.assertEqual(state["assets"], {})
            self.assertEqual(state["url"], f"{BASE}/releases")

    def test_actual_release_asset_names_match_publishing_workflow(self):
        names = [
            "vault-android-v0.2.0.apk",
            "Vault-macOS-v0.2.0.zip",
            "Vault-iOS.ipa",
        ]
        for package in ["edge", "supernode"]:
            for arch in ["amd64", "arm64"]:
                names.extend(
                    f"{package}-v0.2.0-{arch}.{extension}"
                    for extension in ["deb", "rpm", "tar.gz"]
                )
        state = site_release.release_snapshot(release(names))
        expected = {"android", "macos"}
        for package in ["edge", "supernode"]:
            for arch in ["amd64", "arm64"]:
                expected.update(
                    {
                        f"{package}-{arch}",
                        f"{package}-rpm-{arch}",
                        f"{package}-binary-{arch}",
                    }
                )
        self.assertEqual(set(state["assets"]), expected)
        self.assertEqual(len(state["assets"]), 14)
        self.assertEqual(state["version"], "v0.2.0")
        self.assertEqual(state["published"], "2026-11-01")

    def test_missing_platform_is_not_given_an_invented_url(self):
        state = site_release.release_snapshot(release(["vault-android-v0.2.0.apk"]))
        self.assertEqual(set(state["assets"]), {"android"})

    def test_unexpected_download_host_is_rejected(self):
        data = release(["vault-android-v0.2.0.apk"])
        data["assets"][0]["browser_download_url"] = "https://example.invalid/package.apk"
        with self.assertRaises(ValueError):
            site_release.release_snapshot(data)

    def test_duplicate_platform_assets_are_not_silently_selected(self):
        with self.assertRaises(ValueError):
            site_release.release_snapshot(release(["vault-android-v0.2.0.apk"] * 2))

    def test_unrelated_builds_are_ignored(self):
        names = [
            "edge-v0.1.0-amd64.deb",
            "supernode-v0.2.0-debug-arm64.rpm",
            "edge-v0.2.0-amd64-symbols.tar.gz",
            "vault-android-v0.2.0-debug.apk",
            "Vault-macOS-v0.2.0-symbols.zip",
        ]
        self.assertEqual(site_release.release_snapshot(release(names))["assets"], {})
        names.append("vault-android-v0.2.0.apk")
        self.assertEqual(set(site_release.release_snapshot(release(names))["assets"]), {"android"})

    def test_tag_controls_exact_asset_names(self):
        data = release(["edge-v2.10.3-arm64.deb"])
        data["tag_name"] = "v2.10.3"
        data["html_url"] = f"{BASE}/releases/tag/v2.10.3"
        asset = data["assets"][0]
        asset["browser_download_url"] = f"{BASE}/releases/download/v2.10.3/{asset['name']}"
        state = site_release.release_snapshot(data)
        self.assertEqual(state["assets"], {"edge-arm64": asset["browser_download_url"]})

    def test_mismatched_release_or_download_url_is_rejected(self):
        for field in ("html_url", "browser_download_url"):
            with self.subTest(field=field):
                data = release(["vault-android-v0.2.0.apk"])
                item = data if field == "html_url" else data["assets"][0]
                item[field] = item[field].replace("/v0.2.0", "/v0.2.1")
                with self.assertRaises(ValueError):
                    site_release.release_snapshot(data)

    def test_missing_latest_verifies_repository_access_before_empty_state(self):
        missing = HTTPError("https://api.github.com", 404, "not found", {}, None)
        with patch.object(site_release, "request_json", side_effect=[missing, []]) as request, patch.object(site_release, "write_snapshot") as write:
            site_release.main()
            self.assertEqual(request.call_args_list[1].args[0], "releases?per_page=1")
            self.assertIsNone(write.call_args.args[0]["version"])

    def test_api_failures_preserve_existing_snapshot(self):
        failure = HTTPError("https://api.github.com", 403, "rate limit", {}, None)
        with patch.object(site_release, "request_json", side_effect=failure), patch.object(site_release, "write_snapshot") as write:
            with self.assertRaises(HTTPError):
                site_release.main()
            write.assert_not_called()


if __name__ == "__main__":
    unittest.main()
