# Vault website

Buildless bilingual website for GitHub Pages. HTML, CSS, JavaScript and local assets only; no browser dependencies, third-party fonts or trackers. Preview requires no build step. The Pages workflow refreshes release metadata and the local Android QR before uploading the site.

## Preview

From the repository root:

```sh
python3 -m http.server 8080 --directory website
```

Open http://localhost:8080 or open `index.html` directly. The pages load the Chinese catalog as a local script so language switching also works over `file://`. Language follows browser preferences on first visit; the language button saves the selection locally. Without JavaScript or if the translation file cannot load, English content and navigation remain usable.

## Deploy

In the GitHub repository, select **Settings → Pages → Build and deployment → Source → GitHub Actions**. Push these files to `main`, or run the **GitHub Pages** workflow manually. The workflow deploys only `website/`, including its local SVG previews. Relative asset URLs support both project Pages and custom domains.

Expected project URL: https://digholenet.github.io/vault/ (available after successful deployment).

Each HTML page includes a unique title, description, canonical URL, Open Graph
metadata, a Twitter card and JSON-LD. The homepage describes the application,
the prototype uses WebPage and the guides use TechArticle. Keep the static
English metadata readable without JavaScript. Point `data-description-zh` at
the Chinese description in `zh-CN.js`. Each page has one URL for both languages.
Keep `robots.txt` and `sitemap.xml` in sync with the published pages. Their absolute URLs use the production address https://www.dighole.net/ so the project Pages URL consolidates onto the custom domain; update all of them together if the domain changes. The JSON-LD `operatingSystem` versions follow the app requirements listed under Content sources.

Keep English fallback text in sync with `data-en` in `index.html`. The `data-zh` attributes hold keys into `zh-CN.js`, which also supplies dynamic labels for `app.js`. Product claims reflect the repository README. The homepage reads `window.vaultRelease` to show the latest stable version and publication date; without a stable release it shows DEV / development status. This status updates with the download links and needs no manual release-time text change.

## Documentation

Open [the docs overview](docs.html) or [First connection](docs/quick-start.html) locally. Edit each English article directly
in `docs/*.html`. Add its slug, title and search keywords to the ordered groups
in `docs/docs.js` and its canonical URL to `sitemap.xml`. The slug must match
the file name and `data-docs`. The overview at `docs.html` uses the reserved slug `index`. Keep heading IDs stable for incoming links.

Use `data-zh` for plain text. For paragraphs containing links or code, use
`data-rich-zh`. In `zh-CN.js`, `{0}` reuses the first inline element and
`{1:label}` replaces the second element's text while preserving its link.
Number only direct child elements, starting at zero. Keep policy files,
the license and changelog in the repository root.

## Interface previews

The overview shows the macOS menu bar, mobile status and mobile diagnostics.
Android and iOS share the mobile design. The SVGs contain example data.
Each preview links to its SVG and opens in a native dialog when JavaScript is available.

Open the [interactive prototype](preview.html) or [UI guidelines](ui/spec.html)
from the [UI section](index.html#ui). The global Preview link opens the prototype directly.
All pages share navigation, footer and language controls through `site.js` and
`site.css`. Keep English text in the UI pages and all Chinese translations in
`zh-CN.js`. Use `data-zh` on text elements in `ui/spec.html`. The site saves their
original English text before switching languages. Keep links and emphasis outside
translated text segments. The prototype uses `prototype` for screen labels and
example content and `prototype_help` for screen and state descriptions.
The static SVG screenshots retain their original English text.
The prototype covers iOS, Android and macOS. Edit the shared SVGs in `ui/mobile/`
and `ui/macOS/`. All pages use `theme.css` and `theme.js` for the site
palette and theme preference. The prototype’s Dark preview control only changes the preview.

The header and footer pair the original app icon with the Vault name. Adjust their spacing and sizes in `site.css`.
Keep the app and browser icon at `assets/app-icon.png` in sync with
`clients/apple/Vault/Assets.xcassets/AppIcon.appiconset/ios-1024.png`.

## Architecture and traffic paths

The diagram follows the Apple and Android UniFFI bridge and the Linux Edge
adapter into the Rust client session. The three selectable examples show
relay, direct peer traffic and internet egress. These examples use native
radio controls and CSS, so they also work with JavaScript disabled.
Check both languages when changing the path labels or captions.

## Light and dark themes

Use the header’s sun/moon control to switch themes. First visits follow the OS setting; a manual choice is saved under `vault-theme`. System changes continue to apply until a manual choice is made. `theme.js` applies the theme before CSS loads to avoid a light flash. Preview a specific style at `/?theme=light` or `/?theme=dark` (also supported under the project Pages path). The previews keep their original light palette in both themes.

## Content sources

Keep the site aligned with these repository sources:

- `README.md`, `CHANGELOG.md`: development status and release availability.
- `clients/apple/Vault.xcodeproj/project.pbxproj`, `clients/android/gradle/libs.versions.toml`: actual app OS requirements, distinct from shared-package requirements.
- `Cargo.toml`, `website/docs/building.html`: build toolchain and deployment prerequisites.
- `core/src/client/connection.rs`, `core/src/discovery/`, `core/src/peer_path.rs`, `supernode/src/p2p.rs`, `website/docs/protocol.html`, `SECURITY.md`: wire compatibility, direct paths and relay, heartbeat/retry behavior and trust.
- `supernode/src/network.rs`, `website/docs/networking.html`: host-wide forwarding and RA changes persist after shutdown.
- `PRIVACY.md`, `website/docs/diagnostics.html`: handshake metadata, server operator visibility and diagnostic probe scopes.
- `clients/bridge/src/lib.rs`, `clients/linux/src/edge.rs`: client integration and session ownership.
- `core/benches/packet.rs`, `website/docs/performance.html`: packet processing costs and recovery timers.
- `website/docs/troubleshooting.html`: connection and diagnostic failure guidance.

The FAQ uses native HTML `details` elements, works without JavaScript, and is available in both languages and themes. Security reports link to the private-reporting policy; ordinary bugs link to GitHub Issues.

## Downloads and onboarding

The navigation and homepage follow the same order from Downloads through Get started, UI, Architecture, Developers and FAQ. Scrolling highlights the corresponding link. The UI link opens the prototype directly. The Linux server setup guide starts expanded and can be collapsed.

When a package is missing, its card hides the format badge and points to Releases or a source build. A single available Linux architecture is identified explicitly.

- Android: the button and QR resolve to the same APK when a stable release contains one; otherwise both point to the release page, with an explicit fallback label.
- iOS: source builds only; no public Ad Hoc IPA is linked.
- macOS: the app ZIP from the latest stable release.
- Linux Edge and Supernode support DEB, RPM and static musl tar.gz for amd64 and arm64. Edge opens a format picker for the selected architecture. Supernode lists direct downloads. Each card shows the available architectures in its subtitle and the available formats in its badge. With no matching packages, each card links once to Releases. Configuration guides follow the release tag or default to main without a release.
- Get started: prepare a trusted server or self-host, configure a client, then connect and verify. Self-hosting prerequisites and the example configuration are in an optional native HTML disclosure.

`scripts/update-site-release.py` reads GitHub’s latest stable release, matches exact package filenames for that tag from `.github/workflows/release.yml`, verifies the release and download URLs, writes `website/release-data.js`, and generates `website/assets/android-release-qr.svg`. It requires `qrcode==8.2` (SVG only; no Pillow). No GitHub API or external QR service is called by visitors’ browsers. No release is a supported empty state; API/network errors fail the update rather than silently claiming no release. Android and macOS fall back individually to the release page.

The Pages workflow refreshes the snapshot on website, preview SVG or script pushes, manual runs, release events, successful tag-push runs of the `Release` workflow, and daily. The `workflow_run` trigger covers automatic releases created with `GITHUB_TOKEN`, whose release events do not trigger another workflow. It accepts only successful `push` runs from this repository and skips failed or manual artifact-only release builds. Deployment checks out `main`, fetches the latest stable release from GitHub, and does not consume artifacts from the triggering run. Daily refresh remains a fallback for later release or asset changes. Regenerate the checked-in snapshot locally when needed:

```sh
python3 -m venv /tmp/vault-site-tools
/tmp/vault-site-tools/bin/pip install qrcode==8.2
/tmp/vault-site-tools/bin/python scripts/update-site-release.py
```

Keep asset URLs in the source HTML unversioned. After generating the release snapshot and QR code, Pages runs `python scripts/version_site_assets.py` to append `?v=` and the first 12 hexadecimal digits of each file’s SHA-256 digest to the scripts, stylesheet, translation catalog, app icon, Android QR code and both links and images for the interface previews in the deployed HTML. Only changed files receive new URLs.

For a release-driven deployment, the upload uses a freshly generated snapshot; the workflow does not commit generated files back to the repository. If release asset names change, update the expected filenames and test fixtures at the same time.

The download layout uses two consistent platform cards per row on desktop and one per row on mobile. Android scanning has its own strip below the cards so the QR does not distort card alignment. Run `python3 -B scripts/test-site-release.py` to validate release/asset selection and error handling without network access or third-party packages.
