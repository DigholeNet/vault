# Vault

[![Rust checks](https://github.com/DigholeNet/vault/actions/workflows/rust.yml/badge.svg)](https://github.com/DigholeNet/vault/actions/workflows/rust.yml)
[![Release](https://github.com/DigholeNet/vault/actions/workflows/release.yml/badge.svg)](https://github.com/DigholeNet/vault/actions/workflows/release.yml)
[![License: MIT](https://img.shields.io/badge/License-MIT-yellow.svg)](LICENSE)

Vault is a self-hosted VPN for Android, iOS, macOS and Linux. Run a Linux
Supernode to authenticate devices, assign tunnel addresses and relay traffic.
Clients can switch between saved server profiles and connect directly to
other VPN peers over encrypted UDP when a verified path is available.

[Website](https://www.dighole.net/) · [Documentation](https://www.dighole.net/docs.html) · [Releases](https://github.com/DigholeNet/vault/releases) · [Changelog](CHANGELOG.md)

## Quick start

1. Get a server address, UDP port and password from a trusted operator or
   [deploy Supernode](https://www.dighole.net/docs/supernode.html) on a separate Linux host.
   Review [persistent forwarding changes](https://www.dighole.net/docs/networking.html#automatic-host-forwarding) before starting it.
2. [Install a client](https://www.dighole.net/docs/installation.html) and save a server profile.
3. Connect and [verify traffic and DNS](https://www.dighole.net/docs/quick-start.html#connect-and-verify).
   Review [routing and protection](https://www.dighole.net/docs/routing.html) for each device.

Back up settings and read the [upgrade notes](https://www.dighole.net/docs/installation.html#upgrade-together) before upgrading.
Upgrade clients and Supernode together.

[Interface previews](https://www.dighole.net/preview.html) · [Troubleshooting](https://www.dighole.net/docs/troubleshooting.html) · [Build from source](https://www.dighole.net/docs/building.html) · [Contributing](CONTRIBUTING.md)

## License

MIT — see [LICENSE](LICENSE). Application bundles include LICENSE and NOTICE.
Debian and RPM packages include the project license and NOTICE under
`/usr/share/doc/<package>/`.
