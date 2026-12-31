# Contributing to Vault

Thank you for your interest in contributing to Vault! We welcome contributions from the
community.

## Code of Conduct

This project and everyone participating in it is governed by our commitment to:

- Be respectful and inclusive
- Welcome newcomers and help them learn
- Focus on constructive criticism
- Prioritize user privacy and security

## How to Contribute

### Reporting Bugs

Before creating a bug report, please:

1. Check if the issue already exists in
   the [issue tracker](https://github.com/DigholeNet/vault/issues)
2. Check whether the issue still occurs in the latest release. If possible,
   also check the current `main` development snapshot
3. Collect relevant information: platform, OS version, vault version

When reporting bugs, include:

- Clear description of the bug
- Steps to reproduce
- Expected vs actual behavior
- Relevant logs (redact passwords and other secrets)

### Suggesting Enhancements

Enhancement suggestions are tracked as GitHub issues. When creating an enhancement suggestion:

- Use a clear, descriptive title
- Provide detailed description of the proposed feature
- Explain why this enhancement would be useful
- Consider potential security implications

### Pull Requests

1. Fork the repository
2. Create a branch from `main` (`git checkout -b feature/amazing-feature`)
3. Make your changes
4. Run tests and ensure code compiles
5. Commit your changes (`git commit -m 'Add amazing feature'`)
6. Push to the branch (`git push origin feature/amazing-feature`)
7. Open a Pull Request

#### Pull Request Guidelines

- Follow the existing code style (see Coding Standards below)
- Update documentation for any changed functionality
- Ensure your code compiles without warnings
- Keep changes focused and atomic
- Reference any related issues
- Commit messages in the conventional style (`feat:`, `fix:`, ...) are appreciated

## Development Setup

### Prerequisites

- Rust 1.98 or newer (`rust-toolchain.toml` selects rolling `stable`; it does not pin a compiler version)
- `protoc` (required by the protobuf build script in `core/`)
- For the Android client: Android SDK + NDK and `cargo-ndk`
- For the Apple client: full Xcode and the Rust Apple targets

### Building

See the [developer quick start](https://www.dighole.net/docs/building.html)
for platform prerequisites and build commands.

```bash
# Run the Rust test suites
cargo test --locked --workspace --features vault-core/test
cargo clippy --locked --workspace --all-targets --features vault-core/test -- -D warnings
```

Plain `cargo test` covers only the default members and skips the feature-gated
client integration suite. Use the workspace command above before opening a PR.

## Coding Standards

### Rust

The protocol core, server, Linux client, and mobile bridge are all Rust:

- Use `name.rs` for a single-file module. When adding child modules, move
  the parent to `name/mod.rs`. If only `mod.rs` remains, flatten it back
  to `name.rs`. Keep Cargo entry points such as `src/lib.rs` and `src/main.rs`.
- Run `cargo fmt` before committing
- Keep `cargo clippy` clean; fix or explicitly allow new lints
- Use `anyhow` for error handling
- Prefer safe code; every `unsafe` block needs a `// SAFETY:` justification comment

### Kotlin / Swift

Client apps follow the conventions of their platform:

- Kotlin: [Kotlin Coding Conventions](https://kotlinlang.org/docs/coding-conventions.html)
- Swift: the project lints with SwiftLint (`swiftlint lint` in `clients/apple`)

## Testing

- Keep small unit tests beside their code. For larger suites in `vault-core`,
  place files under `core/tests/unit/` and load them from the owning module
  with `#[cfg(test)]` and `#[path]`. Examples include `unit/discovery/mod.rs` and
  `unit/client/mod.rs`. This preserves access to private state.
- Group public API tests by component under `core/tests/integration/`.
  Register each test target in `core/Cargo.toml`. Keep shared fixtures in
  the suite's `main.rs` and group test cases by behavior in sibling modules.
  The `client` target uses the mock server and requires the `vault-core/test` feature.
  Keep remote checks in the separate `diagnostics_network` target with `#[ignore]`.
- Check `vault_core::PROTOCOL_VERSION` for the current wire version.
  Supernodes reject other versions. Preserve compatibility within a wire version.
  Breaking framing, authentication or message-semantics changes must increment
  `PROTOCOL_VERSION`, update the protocol documentation, and require a coordinated
  client/server upgrade. See [protocol compatibility](https://www.dighole.net/docs/protocol.html#protocol-compatibility).
- Test on real devices/networks when possible (mobile data switching, backgrounding, NAT)

### Fuzzing

The `fuzz/` crate (cargo-fuzz, excluded from the main workspace) fuzzes the
network-facing parsers: handshake decoding, AEAD decrypt of arbitrary ciphertext,
and TUN frame parsing. It requires nightly Rust and cargo-fuzz.
Run `fuzz_tun_parse` on Linux, where the TUN device module is available.

```bash
cargo install cargo-fuzz
cd fuzz && cargo +nightly fuzz run fuzz_handshake   # or fuzz_decrypt / fuzz_tun_parse
```

Fuzz targets are not part of CI; run them locally when changing the parsing or
decryption code paths.

## License

By contributing, you agree that your contributions will be licensed under the MIT License.
