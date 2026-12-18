# Vault

[![Rust checks](https://github.com/DigholeNet/vault/actions/workflows/rust.yml/badge.svg)](https://github.com/DigholeNet/vault/actions/workflows/rust.yml)
[![Release](https://github.com/DigholeNet/vault/actions/workflows/release.yml/badge.svg)](https://github.com/DigholeNet/vault/actions/workflows/release.yml)
[![License: MIT](https://img.shields.io/badge/License-MIT-yellow.svg)](LICENSE)

Vault is a cross-platform VPN system with a **single Rust protocol core**, **three client platforms** (Apple / Android / Linux), and a **Linux server** (Supernode). The Supernode authenticates clients, assigns VPN addresses, and relays traffic. Eligible VPN peers can send encrypted UDP traffic directly once they verify a path, with automatic fallback to relay.

## Screenshots

English interfaces on Android, iOS and macOS. Expand each gallery to see all pages.

| Android | iOS | macOS |
|:---:|:---:|:---:|
| <img src="docs/screenshots/android-status.png" alt="Android status" width="240"> | <img src="docs/screenshots/ios-status.png" alt="iOS status" width="240"> | <img src="docs/screenshots/macos-menu.png" alt="macOS menu bar panel" width="300"> |

<details>
<summary><strong>Android — all pages</strong></summary>

| Status | Configure | Diagnostics |
|:---:|:---:|:---:|
| <img src="docs/screenshots/android-status.png" alt="Android status" width="240"> | <img src="docs/screenshots/android-configure.png" alt="Android complete configuration page" width="240"> | <img src="docs/screenshots/android-diagnostics.png" alt="Android diagnostics" width="240"> |

| Runtime logs | About |
|:---:|:---:|
| <img src="docs/screenshots/android-logs.png" alt="Android runtime logs" width="240"> | <img src="docs/screenshots/android-about.png" alt="Android about page" width="240"> |

</details>

<details>
<summary><strong>iOS — all pages</strong></summary>

| Status | Configure |
|:---:|:---:|
| <img src="docs/screenshots/ios-status.png" alt="iOS status" width="240"> | <img src="docs/screenshots/ios-configure.png" alt="iOS complete configuration page" width="240"> |

| Diagnostics | Runtime logs | About |
|:---:|:---:|:---:|
| <img src="docs/screenshots/ios-diagnostics.png" alt="iOS diagnostics" width="240"> | <img src="docs/screenshots/ios-logs.png" alt="iOS runtime logs" width="240"> | <img src="docs/screenshots/ios-about.png" alt="iOS about page" width="240"> |

</details>

<details>
<summary><strong>macOS — all pages</strong></summary>

| Menu bar panel | General |
|:---:|:---:|
| <img src="docs/screenshots/macos-menu.png" alt="macOS menu bar panel" width="340"> | <img src="docs/screenshots/macos-general.png" alt="macOS general settings" width="480"> |

| Connection | Network |
|:---:|:---:|
| <img src="docs/screenshots/macos-connection.png" alt="macOS connection settings" width="480"> | <img src="docs/screenshots/macos-network.png" alt="macOS network settings" width="480"> |

| Advanced | About |
|:---:|:---:|
| <img src="docs/screenshots/macos-advanced.png" alt="macOS advanced settings" width="480"> | <img src="docs/screenshots/macos-about.png" alt="macOS about page" width="360"> |

| Diagnostics | Runtime logs |
|:---:|:---:|
| <img src="docs/screenshots/macos-diagnostics.png" alt="macOS diagnostics" width="480"> | <img src="docs/screenshots/macos-logs.png" alt="macOS runtime logs" width="480"> |

</details>

## Architecture

```
                        ┌────────────────────────────┐
                        │         supernode          │
                        │        (supernode/)        │
                        │ handshake · IP assignment  │
                        │ peer discovery · relay     │
                        └─────────────┬──────────────┘
                                      │  encrypted UDP tunnels
            ┌─────────────────────────┼─────────────────────────┐
            │                         │                         │
   ┌────────┴────────┐      ┌────────┴────────┐       ┌────────┴────────┐
   │   iOS / macOS   │      │     Android     │       │      Linux      │
   │ (clients/apple) │      │(clients/android)│       │ (clients/linux) │
   └─────────────────┘      └─────────────────┘       └─────────────────┘
```

Each client keeps an encrypted session with the Supernode. For traffic to another
assigned VPN address, eligible peers start with relay and switch to direct UDP
after a full-size probe succeeds. Internet traffic continues through the
Supernode. Path selection and fallback are implemented in [discovery](core/src/discovery/mod.rs)
and [peer paths](core/src/peer_path.rs).

### Design principles

**1. One implementation of the protocol and security logic.**
`core/` (vault-core) owns all protocol behavior: packet encoding (protobuf), SPAKE2 password-authenticated key exchange (PAKE — no password-derived verifier crosses the wire, so captured handshakes do not enable offline dictionary attacks), X25519 ECDH key agreement with HKDF-derived session keys bound to the PAKE exchange, AEAD encryption (AES-128/256-GCM, ChaCha20-Poly1305 — negotiated by measured speed) with counter nonces and a sliding replay window, heartbeat keepalive (10s interval / 30s timeout), exponential-backoff reconnect (1s→60s), and traffic statistics. The entire client session state machine lives in `ClientSession`, so all platforms share the protocol and core recovery policy. OS lifecycle, routing and network discovery remain platform-specific; see the component READMEs.

The [session](core/src/client/mod.rs) owns one connection loop. Its lifecycle is
paused, running, pausing or closed. Running includes handshake and retries.
The shared status reports connected only after platform setup completes and
the uplink queue is installed. Each attempt has a generation, even when the
assigned IP stays the same. Shutdown is terminal.

**2. Clients are thin platform adapters.**
The core also owns settings validation, peer-ID encoding, server-candidate resolution, typed tunnel assignments, DNS/MTU policy and shared file-log operations. Each client handles: TUN fd I/O, applying routes/DNS through OS APIs, OS VPN lifecycle, config persistence, and UI. Mobile platforms bridge to the core through UniFFI:

| Client | Bridge | Artifact | Platform work |
|---|---|---|---|
| Apple | `vault-bridge` (staticlib, UniFFI) | XCFramework + Swift bindings | NetworkExtension / PacketTunnelProvider |
| Android | `vault-bridge` (cdylib, UniFFI) | jniLibs + Kotlin bindings | VpnService / network-change listening |
| Linux | none (links core directly) | binary + deb/rpm + systemd | TUN / route / DNS setup and rollback |

Both mobile platforms share a single bridge crate (`clients/bridge/`): one UniFFI interface definition generates both the Kotlin and Swift bindings.

**3. The server is Linux-only by design.**
The Supernode reuses the core's epoll, TUN, peer management and protocol implementation. It manages address leases, introduces eligible peers, configures NAT and forwarding, and runs the relay loop.

### Module map

| Directory | Package | Role |
|---|---|---|
| `core/` | vault-core | Protocol, crypto, client session, TUN/epoll/peer primitives |
| `supernode/` | supernode | Linux server for authentication, IP assignment, peer introductions and relay |
| `clients/apple/` | — | iOS/macOS app (SwiftUI + NetworkExtension) |
| `clients/bridge/` | vault-bridge | Mobile UniFFI bridge (shared by Android + Apple) |
| `clients/android/` | — | Android app (Kotlin + VpnService) |
| `clients/linux/` | edge | Linux client (TUN/route/DNS adapter + systemd) |

## Traffic routing and protection scope

Clients install VPN default routes for address families assigned by the server.
This does not promise that every device connection uses the tunnel: server
candidate addresses are excluded to keep the transport reachable, and routing
and failure behavior depend on the platform. Apple and Linux leave unassigned
address families without a VPN default route; traffic in those families may
use the host network. Android configures only the assigned families; verify
its effective blocking/routing behavior on the target device.

Vault does not install a cross-platform, persistent kill switch. Keeping a TUN
while recovering is not a guarantee against traffic bypass after service exit
or OS teardown. Configure both server pools when both families must use the
VPN, and verify actual routes and DNS. The shared diagnostic route check can
report possible bypass, but is not an enforcement mechanism. Application-scope
diagnostic probes use the app process's default routing; see
[diagnostic scopes](docs/diagnostics-engine.md#execution-scopes).

Direct peer traffic bypasses the Supernode's forwarding rules and traffic
monitoring. See the [Linux P2P routing requirements](clients/linux/README.md#peer-to-peer-traffic)
and the [security model](SECURITY.md#security-model).

## Quick start

### For users — prebuilt artifacts

Download packages from [GitHub Releases](https://github.com/DigholeNet/vault/releases).
The planned `0.1.1` release artifacts are:

- Linux client (`edge`) and server (`supernode`): Debian and RPM packages plus minimal static musl binary tar.gz archives for amd64 and arm64.
- Android: signed APK for API 36 or newer.
- macOS: notarized app ZIP for Intel and Apple Silicon, requiring macOS 15.5 or newer.

See [CHANGELOG.md](CHANGELOG.md) for the release notes. The iOS app requires
iOS 18.5 or newer and a local build signed with your own Apple Developer team.
Its Ad Hoc IPA is built in CI for validation but is not publicly distributed.

The setup below applies to release packages and locally packaged builds.
Minimal setup: one Linux server as the supernode, one client.

Protocol v2 requires a v2 Supernode and v2 clients, including relay-only
clients. Upgrade or roll back both sides together. If you used a Supernode
test build with `[[p2p_pairs]]` entries, remove those blocks from the
configuration before starting this version. Remove `peer_discovery` and
`peer_lan` from any Linux Edge test configuration that includes them.

**1. Server (Linux)** — install the supernode DEB or RPM package and write
`/etc/vault/supernode.toml`:

```toml
password = "a-long-random-password"  # SPAKE2 security depends on its entropy
port = 9527
iface = "vpn"
ipv4 = "192.168.10.0/24"
# ipv6 = "fd00::/96"  # optional IPv6 pool
```

The daemon configures forwarding and VPN networking automatically. Some host-wide
settings remain changed after shutdown or a later startup failure; see
[automatic host forwarding](supernode/README.md#automatic-host-forwarding)
for details and custom sysctl configuration.

```bash
sudo systemctl enable --now supernode
```

Open UDP port 9527 on the firewall. The server takes the first pool address
(`192.168.10.1`) for its own TUN device.

**2. Linux client** — install the edge DEB or RPM package and write `/etc/vault/edge.toml`:

```toml
iface = "vpn0"
storage = "/var/lib/vault/storage.dat"
default_profile = "main"

[profiles.main]
password = "a-long-random-password"  # must match the server
host = "your.server.ip"
port = 9527
dns_ipv4 = ["1.1.1.1", "8.8.8.8"]
dns_ipv6 = ["2001:4860:4860::8888", "2001:4860:4860::8844"]
```

Add more `[profiles.<name>]` sections for other Supernodes. Select one for a
standalone run with `edge --profile <name>`; systemd uses `default_profile`.
The old flat single-profile format is not migrated and must be rewritten.

```bash
sudo systemctl enable --now edge
```

The client is assigned an address from the pool (e.g. `192.168.10.2`);
`ping 192.168.10.1` verifies the tunnel.

Automatic DNS supports systemd-resolved's local stub and NetworkManager-managed
`/etc/resolv.conf`, with Polkit authorization. NetworkManager restores DNS from
its current connections on exit; other resolver setups require manual DNS
configuration. See the
[Linux client setup](clients/linux/README.md#configuration-options).

**3. Android** — install the APK, add a profile with the same host, port and
password, then connect. Mobile clients support multiple profiles; old connection
settings are not migrated.

### For developers — build from source

```bash
git clone https://github.com/DigholeNet/vault.git && cd vault
```

Prerequisites: Rust 1.98 or newer (`rust-toolchain.toml` selects the rolling
`stable` channel, not a fixed compiler version)
and `protoc` (the protobuf build script in `core/`). The repository
root is a Cargo workspace (edition 2024). On every host, plain `cargo build`
builds only the default members (core + bridge). Use `--workspace` or select
`-p supernode` / `-p edge` for the server and Linux client; on non-Linux hosts
their binaries are stubs.

**Linux server / client:**

```bash
cargo build --workspace                    # Linux: everything (macOS: plain `cargo build`)
cargo test -p vault-core --features test   # protocol integration test (mock server)
# System packaging additionally requires cargo-deb, cargo-generate-rpm and asciidoctor:
# Debian/Ubuntu: sudo apt-get install asciidoctor
cargo install cargo-deb cargo-generate-rpm --locked
scripts/package-linux.sh --manpages-only
cargo deb -p edge                          # Linux: deb package (also: -p supernode)
cargo generate-rpm -p clients/linux         # Linux: RPM package (also: -p supernode)
```

**Android** — requires a device running API 36 or newer. Building needs the
Android SDK + NDK, `protoc`, the Rust Android targets and `cargo-ndk`
(see [clients/android/README.md](clients/android/README.md)); then:

```bash
cd clients/android && ./gradlew :app:assembleDebug
```

Gradle locates the SDK via the `ANDROID_HOME` environment variable or
`sdk.dir` in `local.properties` (Android Studio creates that file
automatically on first open; CLI-only setup):

```properties
# clients/android/local.properties — adjust to your SDK location
# (macOS default shown; Linux: ~/Android/Sdk)
sdk.dir=/Users/you/Library/Android/sdk
```

Debug builds need no signing keys and coexist with a release-build app
(`.debug` applicationId suffix). To publish your own build, change
`applicationId` in `app/build.gradle.kts` and set up signing (see
[docs/releasing.md](docs/releasing.md)).

**Apple (iOS/macOS)** — the XCFramework and Swift bindings are generated
artifacts; build them once after cloning:

```bash
rustup target add aarch64-apple-ios aarch64-apple-ios-sim x86_64-apple-ios \
  aarch64-apple-darwin x86_64-apple-darwin
cd clients/apple && VaultCore/Scripts/build-xcframework.sh && open Vault.xcodeproj
```

Unsigned simulator builds can be used for UI development and tests; this does
not provide a working iOS VPN. Running Vault’s Network Extension on an iOS
device requires Apple Developer Program membership and correctly provisioned
Network Extension and App Group entitlements. Device and distribution builds
are signed by your own team, and the shipped bundle IDs
and app group are registered under the Dighole team (another account cannot
provision them), so point them at your own identifiers first:

```bash
# clients/apple/Config/Shared.xcconfig
APP_GROUP_ID = group.com.example.vault   # app group registered in your account
APP_BUNDLE_ID_PREFIX = com.example.Vault
```

Then set `DEVELOPMENT_TEAM` in Xcode (or pass `TEAM_ID` to
`scripts/package-apple.sh`). Details:
[Building Your Own Fork](clients/apple/README.md#building-your-own-fork).

## Packaging

One-command local packaging (artifacts land in `dist/`):

```bash
TEAM_ID=ABCDE12345 scripts/package-all.sh     # all platforms
scripts/package-android.sh    # signed Android APK only
scripts/package-linux.sh      # Linux DEB+RPM+tar.gz (requires Zig, cargo-deb, cargo-generate-rpm and asciidoctor)
scripts/package-linux.sh --binaries-only   # Linux tar.gz only; skips system packages
TEAM_ID=ABCDE12345 scripts/package-apple.sh   # Apple only (iOS IPA + macOS app)
```

Linux packages are cross-built with cargo-zigbuild. Local RPMs use public names
such as `dist/edge-v0.1.1-amd64.rpm`; filenames use amd64/arm64, while the RPM
metadata uses x86_64/aarch64.

Apple packaging requires an Apple Developer team; tagging `v*.*.*` triggers the
release workflow. Release mechanics, signing keys, and provisioning profiles:
[docs/releasing.md](docs/releasing.md).

## Documentation

- [Project website source and GitHub Pages deployment](website/README.md) — bilingual static site, light/dark themes and local preview

- Component READMEs: [supernode](supernode/README.md) ·
  [Apple client](clients/apple/README.md) ·
  [Android client](clients/android/README.md) ·
  [Linux client](clients/linux/README.md) ·
  [UniFFI bridge](clients/bridge/README.md)
- [docs/protocol.md](docs/protocol.md) — wire protocol: message types, handshake, encryption format
- [Network troubleshooting](docs/troubleshooting.md) — connection, routing, DNS and relay issues
- [docs/diagnostics-engine.md](docs/diagnostics-engine.md) — shared mobile diagnostics, network scopes and verification
- [docs/performance.md](docs/performance.md) — protocol costs, timers and measurement guidance
- [docs/releasing.md](docs/releasing.md) — release process and signing keys

## License

MIT — see [LICENSE](LICENSE). Application bundles include LICENSE and NOTICE.
Debian and RPM packages include the project license and NOTICE under
`/usr/share/doc/<package>/`.
