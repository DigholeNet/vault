# Network troubleshooting

Start with one affected device and one destination. Record the app and server
versions, time zone, network type, selected profile and last successful step.
Keep existing routes and firewall rules intact while collecting evidence.

## Choose the first failing step

| Symptom | Check | Next step |
|---|---|---|
| Linux Edge exits during the first DNS lookup | Check the server hostname and physical network DNS. | The packaged service restarts after five seconds. For a manual launch, retry once DNS works. [Background refresh](../clients/linux/README.md#server-reachability-and-recovery) starts only after a successful lookup. |
| No handshake | Resolve the configured server hostname on the physical network. Check the server UDP listener and port against the profile. | If no traffic reaches the server, check the physical route, UDP firewall and NAT. If the server rejects traffic, check the password and [wire version](protocol.md#protocol-compatibility). |
| Handshake succeeds, tunnel never becomes ready | Look for platform setup timeout or rejection after the handshake. | Check VPN permission, other active VPNs, assigned address families and OS route installation. On Linux also check TUN availability and DNS backend errors. |
| Reconnecting after a network change | Wait for the physical link to acquire an address. Compare the server route and the next handshake generation. | A new generation can reuse the same IP. If retries persist, check server DNS on the new network and look for one-way UDP loss. |
| Tunnel DNS fails | Compare the assigned families and resolver addresses. | Test a configured resolver over the tunnel. An AAAA lookup can use an IPv4 resolver. An empty AAAA response alone does not establish a transport failure. |
| DNS passes, TCP fails | Check the route to the returned IP for the affected family. | Check server forwarding, firewall counters, masquerading and the return route for that family. A LAN-only exit may have no Internet route. |
| TCP passes, HTTPS fails | Inspect the TLS or HTTP failure and the device clock. | Check hostname and certificate chain, captive portals and MTU. A successful system browser request can use different trust anchors. |
| Tunnel checks pass, application HTTPS fails | Compare system DNS and default routes with the tunnel routes. | Inspect split routing, OS DNS overrides and proxy settings. App probes follow the app's default network. |
| Transfer works but direct peer traffic stops | Compare direct traffic counters with total traffic. | Relay fallback can preserve connectivity. Check UDP reachability between peers before changing the server. |

## Android, iOS and macOS

Open **Diagnostics** while connected and run connection checks. Expand the
first failed row and inspect **Runtime Logs** around the same time. A cancelled
or incomplete run can retain earlier results. Repeat after the link settles.
Disconnected checks only exercise the application path. Ping is informational.
See [diagnostic scopes and verdicts](diagnostics-engine.md).

On Android, check the active VPN and underlying Wi-Fi or cellular network.
On Apple platforms, check the VPN configuration and NetworkExtension status.
If only the app can reach a destination, inspect the OS routing policy before
assuming other applications use the tunnel.

## Linux Edge and Supernode

Use the relevant service name on each host. The packaged units write daemon
logs under `/var/log/vault/`. The journal also shows startup failures.

```sh
systemctl status edge --no-pager
journalctl -u edge --since '10 minutes ago' --no-pager
ip -brief address
ip -4 route
ip -6 route
ip rule
ip -6 rule
ls -l /dev/net/tun
```

On Edge, run `ip route get <server-ip>` with the actual IPv4 endpoint, or
`ip -6 route get <server-ip>` for IPv6. The server endpoint must remain
reachable outside the tunnel. Compare with the route to the failing destination.
Use `resolvectl status` for systemd-resolved or inspect the NetworkManager
resolver view described in the [Edge guide](../clients/linux/README.md).

On the server, compare listener ports, forwarding settings and rule counters
before and after one request. Check only the configured address families.

```sh
systemctl status supernode --no-pager
ss -lun
sysctl net.ipv4.ip_forward net.ipv6.conf.all.forwarding
sudo iptables -nvL FORWARD
sudo iptables -t nat -nvL POSTROUTING
sudo ip6tables -nvL FORWARD
sudo ip6tables -t nat -nvL POSTROUTING
```

Check for earlier DROP rules. The server discovers exits at startup. After an
exit change, review [forwarding requirements](../supernode/README.md#automatic-host-forwarding)
before scheduling a restart.

## Reporting a problem

Share the smallest relevant log excerpt, the failing stage and whether the
problem affects IPv4, IPv6 or both. Redact credentials, keys, device and peer
IDs, hostnames and addresses. Use consistent placeholders to preserve the
relationship between events. Never attach a full profile or signing material.
