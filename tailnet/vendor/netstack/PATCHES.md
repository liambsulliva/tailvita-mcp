# netstack patches

The source is `crates/netstack` from `koalabuttz/tailscale-vita` at rev
`88a992c` (MIT). `tailnet/Cargo.toml` swaps it in for the git copy with
`[patch."https://github.com/koalabuttz/tailscale-vita"]`.

Changes from upstream:

1. **A listener replaces sockets stuck mid-handshake**
   (`src/tcp_listener.rs`: `HALF_OPEN_LIMIT`, `half_open_expired`,
   `heal_pool`). A pool socket that answered a SYN and never got the final
   ACK stayed in `SynReceived` for good: no timeout is set on pool sockets,
   and the pool's reaper counted `SynReceived` as healthy. Each client that
   gave up on a slow link left one behind. On 2026-11-23 the FTP port (pool
   of 2) answered "Connection refused" on the tailnet from 19:15 UTC, after
   several uploads timed out, while ports 1338 and 1339 kept working. A
   socket half-open for 20 seconds is now replaced with a fresh listening
   one, and `netstack.tcp_listener.half_open_reaped` is logged.
2. **Manifest.** Workspace inheritance is replaced with upstream's
   workspace values.

To refresh: copy `crates/netstack/src` from the new upstream rev and
re-apply change 1.
