# Vault for iOS and macOS

SwiftUI clients using NetworkExtension and the shared Rust core.

[iOS](https://www.dighole.net/docs/ios.html) · [macOS](https://www.dighole.net/docs/macos.html) · [Build](https://www.dighole.net/docs/building.html#apple) · [Test](https://www.dighole.net/docs/testing.html#apple) · [Signing a fork](https://www.dighole.net/docs/building.html#building-your-own-fork)

Run from this directory after [setting up the toolchain](https://www.dighole.net/docs/building.html).

```sh
VaultCore/Scripts/build-xcframework.sh
swift test --package-path VaultCore
```
