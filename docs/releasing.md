# Releasing

## Release version and builds

The release version is `0.2.0`, with tag `v0.2.0`. Complete the
validation and publication steps below before announcing it.

The root `Cargo.toml` is the version source for Rust and packaged artifacts.
Android packaging and release CI inject `versionName`/`versionCode`; direct
Gradle builds default to `0.2.0` / `1` unless those properties are supplied.
Direct Xcode builds default to `MARKETING_VERSION=0.2.0` (the app version) and
`CURRENT_PROJECT_VERSION=1` (the build number), unless overridden. Apple
packaging replaces the app version with the Cargo version and derives the build
number from the Git commit count, appending a timestamp for tracked local
changes. Direct app builds are therefore not substitutes for the versioned
packaging entry points.

The [release workflow](../.github/workflows/release.yml) sets
`RUSTUP_TOOLCHAIN` for packaging jobs. Use that exact version for local
reproduction. Development and compatibility checks still follow stable Rust.
Cargo builds use the workspace lockfile, including Apple binding generation.

| Packaging job | Pinned tools |
|---|---|
| All | Rust 1.99.1 |
| Linux | cargo-deb 3.8.0, cargo-generate-rpm 0.21.1, cargo-zigbuild 0.23.4, Zig 0.17.0 |
| Android | Temurin 25.0.2+10.0.LTS for Gradle, NDK 30.0.16248370, cargo-ndk 4.1.2 |
| Apple | macOS 26 runner, Xcode 26.5 build 17F42 |

Update the workflow and this table together. Validate changes with a manual
artifact build before tagging. Runner images, package-manager dependencies
such as protoc and signing timestamps can still vary. Record their versions
when comparing builds.

Linux packaging regenerates manpages explicitly before `cargo deb` or
`cargo generate-rpm`; it does not rely on Cargo build-script side effects or
cached generated files. For direct package builds, first run
`scripts/package-linux.sh --manpages-only`. For edge, build an RPM with
`cargo generate-rpm -p clients/linux`; for the server, use
`cargo generate-rpm -p supernode`.

Local `scripts/package-linux.sh` cross-builds amd64 and arm64 musl binaries
with Zig and produces Debian packages, RPM packages and minimal binary tar.gz
archives. Use `--binaries-only` to skip both system package formats. Linux artifacts in
`dist/` use `<package>-v<version>-<arch>` with amd64/arm64 in the filename.
RPM packages use x86_64/aarch64 in their package metadata. Each binary
archive contains only the executable, LICENSE and NOTICE under a versioned
top-level directory; it does not include configuration, service units or
install scripts. Static linking removes libc dependencies, but runtime commands
such as ip, sysctl and iptables remain host prerequisites documented by each
component.

The release workflow builds native GNU/Linux binaries on x86_64 and ARM64
Ubuntu runners after all platform checks pass. The same Linux package matrix
builds and validates DEB and RPM packages for edge and supernode. Local musl
packages select the `musl` cargo-deb and generate-rpm variants. Debian packages
declare iproute2/procps/adduser for edge and iptables/procps/adduser for
supernode. RPM packages require iproute/procps-ng/shadow-utils for edge and
iptables/procps-ng/shadow-utils for supernode; edge also has weak dependencies
on polkit and systemd-resolved. Native CI Debian packages use cargo-deb's
`$auto` detection for shared-library dependencies in addition to those runtime
packages. RPM systemd units are installed under `/usr/lib/systemd/system`,
while Debian units use `/lib/systemd/system`. Validate each package on an
intended Debian/Ubuntu or RPM-based host; do not assume the local script
reproduces CI binaries byte for byte.

A separate release matrix builds the static musl tar.gz archives with Zig,
checks their exact three-file contents and executable permissions, verifies
static linking, and runs each binary's `--help` command on its target
architecture. Release CI writes packages into runner temporary directories
outside the Cargo cache and uploads only each matrix component's packages.
Cached packages from previous builds are not collected as release artifacts.

## App translations

Edit the five UTF-8 files under `localization/` together. Use a shared snake_case
key for the same message. Reserve `android_`, `apple_`, `ios_` and `macos_` for
platform-specific text such as Android notification channels or macOS login items.
A message used by only one client can still have a shared key. Name variants
by purpose, e.g. `switch_profile` for the action, `switch_profile_title` for
the confirmation title and `switch_profile_confirmation` for its message.
Translate whole sentences. Use zero-based arguments
such as `{0}` for text, `{0:d}` for integers and `{1:.1f}` for one decimal place.
Keep argument numbers and types when reordering a translation.

Plural messages use the first integer argument `{0:d}` as the count. Supply
`one` and `other` for English, `one`, `many` and `other` for Spanish, and only
`other` for Japanese and both Chinese scripts. See `diagnostic_summary_success` for an example.

Commit the JSON files and run `python3 scripts/localize.py check` (Python 3.9+)
to validate all translations and render the native resources in memory. CI and
packaging run the same check without requiring a previous build.

Gradle generates XML under the app build directory for strings referenced
directly in Kotlin, Java or XML under `clients/android/app/src`. Xcode generates
target-specific catalogs in Derived Data and compiles them into each bundle.
Keep generated XML and string catalogs out of source control.

## Protocol v2 rollout

Upgrade the Supernode and every client in the same maintenance window.
Protocol v1 and v2 cannot establish a session with one another, including
relay-only clients. Roll back both sides together if needed. Remove
`[[p2p_pairs]]` from earlier Supernode test configurations and remove
`peer_discovery` and `peer_lan` from earlier Linux Edge test configurations
before startup.

Validate Supernode relay, encrypted direct peer traffic, and fallback to
relay on the release build. To test relay-only operation, use a path where
peer UDP is blocked and the Supernode remains reachable.

## Android version-code policy

Local packaging and release CI share the encoder in `scripts/package-android.sh`.
Use `scripts/package-android.sh --version-code [VERSION]` to print the code
without building; omitting VERSION reads the workspace manifest.
For Android-only packaging, supported versions are `major.minor.patch`, optionally followed by
`-alpha.N`, `-beta.N` or `-rc.N`. Each numeric release component is 0–99;
`N` is 1–499. Leading zeroes, other suffixes and build metadata are rejected.

The code is `(major*10000 + minor*100 + patch)*2000 + rank`, where alpha uses
`N`, beta `500+N`, rc `1000+N`, and a final release `1999`. Thus alpha, beta,
rc and final versions sort in order, including consecutive prereleases; the
maximum code is 1,999,999,999. `0.2.0` encodes to `401999`, above the `0.1.0`
release code `201999`. Direct Gradle builds still default to code `1` and are
not versioned release artifacts.

Android release APKs strip native debug information and retain support for
arm64-v8a, armeabi-v7a and x86_64. Packaging exports only the APK, without a
separate symbols archive. The unstripped libraries remain in the local
`clients/android/vaultcore/src/main/jniLibs/` build outputs. Debug builds are
useful for reproducing problems; symbolizing an existing release crash needs
the unstripped libraries from that same release build.

Apple packaging and the all-platform release gate accept only numeric
`major.minor.patch` versions. Pre-release suffixes are rejected before packaging;
they are not passed into Apple's marketing-version field.

## Release process

1. Merge all release fixes and the `0.2.0` changelog, README and release-document
   updates into `main`. Verify that `Cargo.toml` specifies `0.2.0` and that
   [CHANGELOG.md](../CHANGELOG.md) lists the release date and links to the
   comparison with `v0.2.0`. Start from a clean checkout:

   ```bash
   git switch main
   git pull --ff-only origin main
   git rev-parse HEAD
   ```

2. Verify Rust, Android and Apple checks for that exact commit, including Linux
   namespace tests and affected device/network checks. In **Actions → Release →
   Run workflow**, select `main` for a full packaging rehearsal. Confirm its
   commit matches the SHA above and it succeeds; this manual run builds signed
   artifacts without publishing. Resolve failures before tagging.
3. From the same validated `main` commit, create and push the version tag:

   ```bash
   git tag -a v0.2.0 -m "Release v0.2.0"
   git push origin v0.2.0
   ```

   The tag-triggered Release reruns all platform checks before packaging;
   failed checks block publication. If the commit changes, validate it again.
4. After Release succeeds, verify its fourteen public assets:
   `vault-android-v0.2.0.apk`, `Vault-macOS-v0.2.0.zip`, and both `amd64` and
   `arm64` packages named `edge-v0.2.0-<arch>.deb`,
   `edge-v0.2.0-<arch>.rpm`, `edge-v0.2.0-<arch>.tar.gz`,
   `supernode-v0.2.0-<arch>.deb`, `supernode-v0.2.0-<arch>.rpm` and
   `supernode-v0.2.0-<arch>.tar.gz`. The Ad Hoc iOS IPA is built for validation
   but is never uploaded as an artifact or Release asset.
5. Wait for **GitHub Pages** to deploy from `main`. Check the
   [website](https://digholenet.github.io/vault/) shows `v0.2.0` and its publication
   date, all fourteen download links resolve, and the Android QR opens the same
   APK as the Android button. Announce the release after these checks pass.

Pages reads the latest stable release after a successful tag-triggered Release;
manual artifact-only runs do not trigger deployment. Release events, manual
Pages runs and the daily refresh also update the snapshot. Without a stable
release, the homepage retains its DEV status. Signing requirements are below.

## Apple packaging and signing

The release workflow packages Apple artifacts on a macOS runner; the same
packaging can be run locally (no automated TestFlight distribution yet):

```bash
TEAM_ID=ABCDE12345 scripts/package-apple.sh   # iOS IPA + macOS app, into dist/
TEAM_ID=ABCDE12345 scripts/package-all.sh      # all platforms
```

An Apple Developer team is required: pass your team ID via `TEAM_ID` (also
injected into the export options), or set `TEAM_ID` in
`clients/apple/Config/Local.xcconfig` (git-ignored) for local development.
The script fails fast with a clear error when neither is set.

### macOS signing specifics

- Debug builds use development-signed entitlements
  (`Vault-macOS.entitlements`, plain `packet-tunnel-provider` value);
  Release builds sign directly with the Developer ID identity and use the
  `-systemextension` entitlement values
  (`Vault-macOS-Distribution.entitlements`,
  `VaultSystemExtension-Distribution.entitlements`), because development
  and Developer ID provisioning profiles grant different value sets.
- Release macOS targets use manual signing (`CODE_SIGN_STYLE=Manual`,
  identity `Developer ID Application`), so the two Developer ID
  provisioning profiles must exist on the Apple Developer portal and be
  installed under `~/Library/MobileDevice/Provisioning Profiles/` with
  exactly these names:
  - `Vault macOS Developer ID` (App ID `net.dighole.Vault`)
  - `VaultSystemExtension macOS Developer ID` (App ID
    `net.dighole.Vault.VaultSystemExtension`)

  The names are referenced by `PROVISIONING_PROFILE_SPECIFIER` in the
  project and by the `provisioningProfiles` mapping in
  `scripts/apple/ExportOptions-developerid.plist`.

  Forks must update both project profile specifiers and the export plist's
  Bundle ID/profile-name mapping to match their own identifiers and installed
  profiles. A custom export plist can be selected with `MACOS_EXPORT_OPTIONS`.
  Setting that variable to empty only skips export; the archive still uses
  Developer ID signing. Use Xcode's Debug configuration for development signing.

### Apple signing in CI

The `apple-packages` job in `.github/workflows/release.yml` signs and
notarizes on a GitHub-hosted macOS runner. Set up these secrets under
Settings > Secrets and variables > Actions:

| Secret name | Content |
|---|---|
| `APPLE_CERTIFICATE_P12_BASE64` | Base64 of a `.p12` exporting the signing certificates with private keys. Needs *Apple Distribution* (iOS) and *Developer ID Application* (macOS); a single `.p12` may carry both |
| `APPLE_CERTIFICATE_PASSWORD` | Password of the `.p12` |
| `APPLE_TEAM_ID` | 10-character Apple Developer team ID |
| `APP_STORE_CONNECT_KEY_ID` / `APP_STORE_CONNECT_ISSUER_ID` / `APP_STORE_CONNECT_PRIVATE_KEY` | App Store Connect API key. Authenticates xcodebuild's `-allowProvisioningUpdates` (no Xcode account on the runner) and the notarytool credentials |
| `APPLE_PROVISIONING_PROFILE_MACOS_APP_BASE64` / `APPLE_PROVISIONING_PROFILE_MACOS_SYSEX_BASE64` | Base64 of the two macOS Developer ID provisioning profiles named above. Required: Release macOS targets sign manually, so the profiles must be installed on the runner |
| `APPLE_PROVISIONING_PROFILE_IOS_APP_BASE64` / `APPLE_PROVISIONING_PROFILE_IOS_NE_BASE64` | Base64 of the iOS provisioning profiles (App and Network Extension targets; the latter needs the `packet-tunnel-provider` entitlement, which requires a paid developer account). Optional: iOS targets sign automatically and fetch profiles via `-allowProvisioningUpdates` |

**Privacy: the exported iOS IPA embeds its provisioning profile.** Anyone who
gets hold of `Vault-iOS.ipa` can extract `embedded.mobileprovision` and read
the team name (your legal name on a personal developer account) and, because
the export is Ad Hoc (`release-testing`), the UDIDs of every device
registered in the profile; automatic signing generates an "iOS Team Ad Hoc
Provisioning Profile" containing **all** devices registered to the team.
The release workflow therefore uploads only the macOS zip; the IPA remains
on the ephemeral runner and is discarded when the job ends. A GitHub login
is not a privacy boundary: ordinary signed-in users can download artifacts
from public repositories. Delete historical artifacts containing an IPA
before making a repository public (or immediately if it is already public);
this workflow change does not remove previously uploaded files. For local
IPA distribution, further limit exposure by creating
dedicated Ad Hoc profiles for `net.dighole.Vault` and
`net.dighole.Vault.VaultNetworkExtension` containing only a dedicated device
(or the minimum set you need), and supply them via the optional
`APPLE_PROVISIONING_PROFILE_IOS_*` secrets above so automatic signing does
not generate an all-devices profile. The team name itself ships in every
distribution profile and cannot be hidden — use an organization account if
that is a concern. Do not hand an IPA exported this way to anyone you would
not give the device list to.

The job imports the `.p12` into an ephemeral keychain (deleted in a cleanup
step, also on failure), installs the provisioning profiles under their UUID
file names, and registers the App Store Connect key as the `vault-notary`
notarytool keychain profile that `scripts/package-apple.sh` uses.

### Setting up a new packaging machine

The CI signing step is a scripted version of this checklist; on a fresh Mac,
do by hand what the workflow does automatically:

1. **Build environment**: full Xcode (not just the Command Line Tools), the
   Rust Apple targets (`rustup target add
   aarch64-apple-ios aarch64-apple-ios-sim x86_64-apple-ios
   aarch64-apple-darwin x86_64-apple-darwin`), and `brew install protobuf`.
2. **Signing material**: import `vault-dist.p12` (the certificates with
   private keys) into the login keychain — double-click it or use
   `security import` — and install the two macOS Developer ID provisioning
   profiles under `~/Library/MobileDevice/Provisioning Profiles/`. iOS
   profiles are fetched automatically; no manual install needed.
3. **Provisioning authentication** (either one):
   - sign in with the Apple ID under Xcode > Settings > Accounts, or
   - pass the App Store Connect API key when running the script:
     `ASC_KEY_PATH=~/keys/AuthKey_XXXX.p8 ASC_KEY_ID=XXXX ASC_KEY_ISSUER=YYYY`
     (the script forwards them to xcodebuild).
4. **Notarization credentials** (once per machine):
   `xcrun notarytool store-credentials vault-notary --key AuthKey_XXXX.p8
   --key-id <KEY_ID> --issuer <ISSUER_ID>`. Without this profile the script
   fails at the notarization step; set `NOTARY_PROFILE=` (empty) to skip
   notarization for local test builds.
5. **Run**: `TEAM_ID=<team-id> scripts/package-apple.sh`.

## Android signing keys

Generate a keystore (if you don't have one yet):

```bash
keytool -genkey -v -keystore vault-release.keystore -alias vault -keyalg RSA -keysize 2048 -validity 10000
```

When keytool prompts for a key password, press Enter to reuse the store
password — PKCS12 keystores (the default format) do not support a key
password different from the store password, and the Gradle signing config
uses the store password for both.

**Back up the keystore somewhere safe.** Android requires every version of
an app to be signed with the same certificate; if the keystore is lost,
you can no longer publish upgrades — the only way out is a new
`applicationId`, which means existing users cannot update in place.

Convert to Base64:

```bash
# macOS
base64 -i vault-release.keystore | pbcopy

# Linux
base64 -w 0 vault-release.keystore | xclip -selection clipboard
```

Set up secrets in GitHub: go to Settings > Secrets and variables > Actions,
and add:

| Secret name | Content |
|---|---|
| `ANDROID_SIGNING_KEY_STORE_BASE64` | Base64-encoded keystore |
| `ANDROID_SIGNING_KEY_STORE_PASSWORD` | Keystore password (also used as the key password) |
| `ANDROID_SIGNING_KEY_ALIAS` | Key alias (e.g., `vault`) |

Local release config example (the same base64 value as the GitHub secret,
on a single line — `local.properties` is a Java properties file):

```properties
# clients/android/local.properties
sdk.dir=/xxx/xxx/Android/sdk
signing.keyStoreBase64=<single-line base64 of vault-release.keystore>
signing.keyStorePassword=xxx
signing.keyAlias=vault
```
