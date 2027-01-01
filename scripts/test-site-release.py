#!/usr/bin/env python3
"""Website build tests; no network or QR dependencies required."""
import hashlib
import importlib.util
import json
import re
import shutil
import tempfile
import unittest
import xml.etree.ElementTree as ET
from html.parser import HTMLParser
from pathlib import Path
from urllib.error import HTTPError
from unittest.mock import patch

from version_site_assets import ASSETS, version_assets

spec = importlib.util.spec_from_file_location("site_release", Path(__file__).with_name("update-site-release.py"))
site_release = importlib.util.module_from_spec(spec)
spec.loader.exec_module(site_release)
BASE = site_release.BASE
DOCS = ["docs.html"] + sorted("docs/" + file.name for file in (site_release.SITE / "docs").glob("*.html"))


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
            if url.startswith("assets/") or url.endswith((".svg", ".png")):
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
        for path in ("index.html", "site.js", "preview.html", "ui/spec.html", *DOCS):
            text = (site / path).read_text()
            keys = set(re.findall(r'data-(?:label-|available-|rich-|description-)?zh="([^"]+)"', text))
            self.assertFalse(keys - catalog.keys(), path)
            if path.endswith(".html") and path != "index.html":
                self.assertNotRegex(text, r"[一-鿿]", path)
        self.assertTrue(catalog["prototype"])
        self.assertTrue(catalog["prototype_help"])

    def test_documentation_navigation(self):
        site = site_release.SITE
        navigation = (site / "docs/docs.js").read_text()
        pages = re.findall(r'^\s*\["([a-z0-9-]+)",', navigation, re.MULTILINE)
        self.assertCountEqual(DOCS, ["docs.html" if slug == "index" else f"docs/{slug}.html" for slug in pages])
        for path in DOCS:
            source = (site / path).read_text()
            slug = "index" if path == "docs.html" else Path(path).stem
            self.assertIn(f'data-docs="{slug}"', source)
            title = re.search(r'<h1[^>]*>([^<]+)</h1>', source)[1]
            self.assertIn(f'["{slug}", "{title}",', navigation)

    def test_search_metadata(self):
        site = site_release.SITE
        base = "https://www.dighole.net/"
        sitemap = ET.parse(site / "sitemap.xml")
        urls, titles, descriptions = [], set(), set()
        for page in site.rglob("*.html"):
            with self.subTest(page=page):
                path = page.relative_to(site).as_posix()
                url = base if path == "index.html" else base + path
                urls.append(url)
                source = page.read_text()
                self.assertEqual(re.findall(r'<link rel="canonical" href="([^"]+)"', source), [url])
                title, = re.findall(r'<title[^>]*>([^<]+)</title>', source)
                description, = re.findall(r'<meta name="description"[^>]*content="([^"]+)"', source)
                self.assertNotIn(title, titles)
                self.assertNotIn(description, descriptions)
                titles.add(title)
                descriptions.add(description)
                self.assertIn(f'property="og:url" content="{url}"', source)
                self.assertIn(f'property="og:title" content="{title}"', source)
                self.assertIn('property="og:description"', source)
                self.assertIn('property="og:image"', source)
                self.assertIn('name="twitter:card"', source)
                metadata, = re.findall(r'<script type="application/ld\+json">(.*?)</script>', source, re.S)
                self.assertEqual(json.loads(metadata)["url"], url)
        self.assertCountEqual(urls, [loc.text for loc in sitemap.findall(".//{*}loc")])

    def test_client_icons_and_windows_preview(self):
        home = (site_release.SITE / "index.html").read_text()
        self.assertNotIn("assets/platforms/", home)
        cards = re.findall(r'<article class="download-card[^"]*">(.*?)</article>', home, re.S)
        for name in ("Android", "iOS", "macOS", "Linux", "Windows"):
            with self.subTest(platform=name):
                card, = [item for item in cards if f'data-platform="{name}"' in item]
                icon = f"platform-{name.lower()}"
                self.assertIn(f'<symbol id="{icon}"', home)
                self.assertIn(f'<use href="#{icon}"', card)
                if name == "Windows":
                    self.assertIn('href="preview.html#Windows/status/0"', card)
                    self.assertIn('href="docs/windows.html"', card)
                    self.assertNotIn("data-release-asset", card)

        showcase = home.split('<section id="ui"', 1)[1].split("</section>", 1)[0]
        self.assertIn('href="preview.html#Windows/status/0"', showcase)
        self.assertIn('class="client-shot-surface" href="ui/windows/status-connected.svg"', showcase)

        self.assertIn('src="ui/windows/status-connected.svg"', showcase)
        artwork = ET.parse(site_release.SITE / "ui/windows/status-connected.svg").getroot()
        self.assertEqual(artwork.get("viewBox"), "0 0 984 704")
        self.assertIsNone(artwork.find(".//{*}image"))

    def test_windows_preview_languages(self):
        site = site_release.SITE
        html = (site / "preview.html").read_text()
        self.assertIn('src="ui/languages.js"', html)
        self.assertIn("data-win-language", html)
        script = (site / "ui/languages.js").read_text()
        labels = json.loads(script.split("window.vaultPreviewLanguages = ", 1)[1].strip().rstrip(";"))
        resources = site.parent / "clients/windows/ui/Strings"
        tags = ("en", "zh-Hans", "zh-Hant", "ja", "es")
        names = [ET.parse(resources / tag / "Resources.resw").findtext(
            ".//data[@name='language_native']/value") for tag in tags]
        self.assertEqual(labels.pop("native"), names)
        preview = html.split("const windowsPreview =", 1)[1].split("function renderFrame", 1)[0]
        for key in re.findall(r"translate\('([^']+)'", preview):
            self.assertIn(key, labels)
        for key, values in labels.items():
            self.assertEqual(len(values), 3, key)
            self.assertTrue(all(values), key)

    def test_windows_check_states(self):
        site = site_release.SITE
        html = (site / "preview.html").read_text()
        windows = html.split("const windowsPreview =", 1)[1]
        for state in ("passed", "failed", "incomplete", "skipped", "waiting"):
            self.assertIn(f"{state}:", windows)
        self.assertIn(".win .w-results details.w-failed", html)
        self.assertIn("Additional checks", windows)

    def test_windows_profile_label(self):
        site = site_release.SITE
        strings = ET.parse(site.parent / "clients/windows/ui/Strings/zh-Hans/Resources.resw")
        label = strings.findtext(".//data[@name='add_profile']/value")
        catalog = json.loads((site.parent / "localization/zh-Hans.json").read_text())
        self.assertEqual(label, catalog["add_profile"])
        self.assertIn(f'"Add Profile": "{label}"', (site / "zh-CN.js").read_text())

    def test_structure_and_navigation(self):
        site = site_release.SITE
        for path in ("index.html", "preview.html", "ui/spec.html", *DOCS):
            with self.subTest(path=path):
                source = site / path
                page = PageParser()
                html = source.read_text()
                self.assertLess(html.index('name="theme-color"'), html.index('theme.js'))
                page.feed(html)
                page.close()
                self.assertEqual(page.stack, [])
                self.assertEqual(page.targets - page.ids, set())
                for link in page.local_links:
                    target = (source.parent / link).resolve()
                    self.assertTrue(target.is_relative_to(site) and target.is_file(), link)
                for link in page.links:
                    if (path == "index.html" and link.startswith("preview.html#")) or (
                        path.startswith("ui/") and link.startswith("../preview.html#")
                    ):
                        # The prototype uses screen routes, not fragment IDs.
                        self.assertRegex(link, r"^(?:\.\./)?preview\.html#(Android|iOS|macOS|Windows)/[a-z-]+(?:/\d+)?$")
                    elif ".html#" in link and not link.startswith("http"):
                        file, fragment = link.split("#", 1)
                        target_page = PageParser()
                        target_page.feed((source.parent / file).read_text())
                        self.assertIn(fragment, target_page.ids, link)
                if path == "index.html":
                    self.assertEqual(page.assets - set(ASSETS), set())
                    self.assertTrue({"preview.html", "docs.html", "ui/spec.html"} <= page.links)
                else:
                    self.assertIn("../index.html" if "/" in path else "index.html", page.links)


class AssetVersionTests(unittest.TestCase):
    def test_only_changed_assets_get_new_urls(self):
        with tempfile.TemporaryDirectory() as directory:
            site = Path(directory)
            shutil.copytree(site_release.SITE / "ui", site / "ui")
            shutil.copytree(site_release.SITE / "docs", site / "docs")
            for page in ("preview.html", "docs.html"):
                shutil.copy(site_release.SITE / page, site / page)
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
            for path in (*DOCS, "preview.html", "ui/spec.html"):
                html = (site / path).read_text()
                root = "../" if "/" in path else ""
                self.assertIn(root + 'theme.js?v=ba7816bf8f01"', html)
                self.assertIn(root + urls["site.js"], html)
                if path in DOCS:
                    prefix = "docs/" if path == "docs.html" else ""
                    self.assertIn(f'href="{prefix}docs.css?v=', html)
                    self.assertIn(f'src="{prefix}docs.js?v=', html)
                else:
                    prefix = "ui/" if path == "preview.html" else ""
                    self.assertIn(f'href="{prefix}ui.css?v=', html)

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
