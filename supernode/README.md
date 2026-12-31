# Vault Supernode

Linux VPN server for authentication, address assignment, peer discovery and relaying.

[Deployment](https://www.dighole.net/docs/supernode.html) · [Configuration](https://www.dighole.net/docs/supernode.html#configuration) · [Persistent forwarding changes](https://www.dighole.net/docs/networking.html#automatic-host-forwarding)

Run from the repository root after [setting up the toolchain](https://www.dighole.net/docs/building.html).

```sh
cargo build -p supernode --release
cargo test -p supernode
```
