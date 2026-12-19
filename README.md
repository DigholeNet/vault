# Vault

[![Rust checks](https://github.com/DigholeNet/vault/actions/workflows/rust.yml/badge.svg)](https://github.com/DigholeNet/vault/actions/workflows/rust.yml)
[![Release](https://github.com/DigholeNet/vault/actions/workflows/release.yml/badge.svg)](https://github.com/DigholeNet/vault/actions/workflows/release.yml)
[![License: MIT](https://img.shields.io/badge/License-MIT-yellow.svg)](LICENSE)

Vault is a self-hosted VPN for Android, iOS, macOS and Linux. Run a Linux
Supernode to authenticate devices, assign tunnel addresses and relay traffic.
Clients can switch between saved server profiles and connect directly to
other VPN peers over encrypted UDP when a verified path is available.

[Website](https://digholenet.github.io/vault/) · [Quick start](#quick-start) · [Releases](https://github.com/DigholeNet/vault/releases) · [Changelog](CHANGELOG.md)

## Interface previews

| Mobile · Android and iOS | Mobile · Diagnostics | macOS · Menu bar |
|:---:|:---:|:---:|
| <img src="docs/ui/mobile/status-connected.svg" alt="Active profile, tunnel addresses and traffic" width="180"> | <img src="docs/ui/mobile/diagnostics.svg" alt="DNS and HTTPS checks" width="180"> | <img src="docs/ui/macOS/menu-connected.svg" alt="Connection controls in the macOS menu bar" width="226"> |

Browse the [mobile designs](docs/ui/mobile) and [macOS designs](docs/ui/macOS)
for profiles, settings and runtime logs. Open [the design gallery](docs/ui/index.html)
locally to compare screens.

## Quick start

These instructions cover Vault 0.2.0 and protocol v2. Download available
packages from [GitHub Releases](https://github.com/DigholeNet/vault/releases)
or [build from source](#for-developers--build-from-source).

| Platform | Distribution | Setup |
|---|---|---|
| Android API 36+ | Signed APK | [Android guide](clients/android/README.md) |
| iOS 18.5+ | Build and sign with your Apple Developer team | [Signing guide](clients/apple/README.md#building-your-own-fork) |
| macOS 15.5+ | Universal ZIP for Apple Silicon and Intel | [Apple guide](clients/apple/README.md) |
| Linux amd64 / arm64 | DEB, RPM or static musl tar.gz | [Edge client](clients/linux/README.md) · [Supernode server](supernode/README.md) |

> **Before upgrading**, back up your settings and read the [upgrade notes](CHANGELOG.md).
> Upgrade Supernode and all clients together. Android clears legacy settings
> the first time it reads or saves profiles.

1. **Choose a server.** Get the host, UDP port and password from a trusted operator,
   or [deploy Supernode on Linux](supernode/README.md#usage-and-deployment).
   Review the [persistent host forwarding changes](supernode/README.md#automatic-host-forwarding)
   before starting it.
2. **Save a profile.** On Android, iOS or macOS, add a named profile with the
   server details and approve the VPN request on first connection. On Linux,
   [configure Edge](clients/linux/README.md#configuration) and set `default_profile`.
3. **Connect and verify.** Check the assigned addresses and test the destination
   you need. Use [Diagnostics](docs/diagnostics-engine.md) on mobile or macOS,
   or ping the server’s tunnel address on Linux. Verify routes and DNS separately.

### For developers — build from source

Install Rust 1.98+ and `protoc`, then run the following from the repository root.

```sh
cargo build
cargo test -p vault-core --features test
```

The default build includes the core and bridge. On Linux, use `cargo build --workspace`
to include Edge and Supernode. For native toolchains and signing, see the
[Android](clients/android/README.md#build-and-test) and [Apple](clients/apple/README.md#build-and-test) build guides.

## Architecture

The [Rust core](core/) handles the protocol, authentication, encryption, peer
discovery and session recovery. [Apple](clients/apple/) and [Android](clients/android/)
use one [UniFFI bridge](clients/bridge/README.md). [Linux Edge](clients/linux/)
links the core directly. Each client manages its own VPN interface, routes and DNS.

Clients maintain an encrypted session with [Supernode](supernode/). Peer traffic
starts on the relay, switches to direct UDP after a successful full-size probe,
and falls back to relay if the path fails. Internet traffic routed through the
VPN continues through Supernode. See the [protocol](docs/protocol.md) and
[recovery timers](docs/performance.md).

## Traffic routing and protection scope

Vault installs default routes for assigned address families. Server endpoints
and traffic outside those families may use the local network. Vault has no
persistent cross-platform kill switch. Verify IPv4, IPv6 and DNS behavior on
each device, including after disconnects. [Diagnostic results](docs/diagnostics-engine.md#execution-scopes)
alone cannot establish full traffic coverage.

Direct peer traffic bypasses Supernode forwarding rules and monitoring.
On fallback, Vault may resend up to six seconds of recent direct traffic
through Supernode. The operator can see these copies at the VPN layer.
Review [peer routing](clients/linux/README.md#peer-to-peer-traffic),
[security](SECURITY.md) and [privacy](PRIVACY.md).

## Packaging

Run `scripts/package-android.sh`, `scripts/package-linux.sh` or
`TEAM_ID=ABCDE12345 scripts/package-apple.sh` to write artifacts to `dist/`.
See [release instructions](docs/releasing.md) for prerequisites and signing.

## Documentation

[Network troubleshooting](docs/troubleshooting.md) · [UI guidelines](docs/ui/ui-component-spec.md) · [Website development](website/README.md) · [Contributing](CONTRIBUTING.md)

## License

MIT — see [LICENSE](LICENSE). Application bundles include LICENSE and NOTICE.
Debian and RPM packages include the project license and NOTICE under
`/usr/share/doc/<package>/`.
