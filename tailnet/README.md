# The tailnet listener

Joins the tailnet with the node identity of the tailscale-vita demo
(TVIT00010) and forwards tailnet TCP connections to the companion's loopback
services:

| Tailnet port | Target | Kind | Concurrent connections |
| --- | --- | --- | --- |
| 1337 | `127.0.0.1:1337` (FTP) | `ftp` | 2, plus 2 passive data connections |
| 1338 | `127.0.0.1:1338` (command port) | `tcp` | 4 |

It comes as two packages. **Tailvita MCP** (TVIT00013 and TVIT00014) is the one
to install: a background service with a small screen, described
[below](#tailvita-mcp-daemon). The app TVIT00011 has no screen and runs only
while it is open. The demo and both packages share one node identity, so only
one of them can run at a time.

Built on `koalabuttz/tailscale-vita` at rev `88a992c` (`run_supervised`, a
per-incarnation accept session, and `netstack::TcpListener`), following
`crates/tailscale-vita-demo/src/main.rs`.

## Build the app TVIT00011 (on the Mac)

```sh
~/.dotagents/bin/mac-run --get tailnet/target/armv7-sony-vita-newlibeabihf/release/tailnet-listener.vpk \
  'export PATH="$HOME/.cargo/bin:$PATH" && export TARGET_AR=arm-vita-eabi-ar && cargo vita build vpk -p tailnet-listener --release'
```

Host unit tests: `~/.dotagents/bin/mac-run 'export PATH="$HOME/.cargo/bin:$PATH" && cargo test --release'`,
once more with `--features daemon`, and `daemon/test/run.sh` for Tailvita MCP's
screen.

Two build details:

- `TARGET_AR=arm-vita-eabi-ar` is required. Without it, ring's C objects are archived with Apple's `ar` and the link fails.
- `build.rs` passes `--defsym,__sce_headroom=0x1000`. Without it, `vita-elf-create` can fail with "segment 1 overlaps" whenever the text segment happens to end within ~2 KiB of a 64 KiB boundary.

## Config

`ux0:data/tailnet-listener/config.toml` is written with defaults on first
launch. It holds no secrets. Control settings, and an auth key if there is
one, come from the demo's `ux0:/data/tailscale-vita/config.toml` and stay in
memory. Without that file the listener uses built-in settings, and the user
signs in with a link. Ports 1337 and 1338 open when sharing is on, which the
file `sharing` beside the config says, and a new install starts with it off.
The tailscale-vita FTP, Taildrop and egress-probe services are turned off
unless `keep_tailscale_services = true`. See `TEMPLATE` in
[`src/config.rs`](src/config.rs) for every key.

The log is `ux0:data/tailnet-listener/listener.log`: 1 MiB, with rotated
files `listener.log.0` (the newest) to `.2`. It is rotated while a run
writes, and at the start of a run that finds it at 1 MiB or more. A `listener.status` line every 60 s gives the active connection
counts and free user, CDRAM and phycont memory.

## How forwarding works

- Each connection uses two threads. A pump thread owns the netstack stream,
  polling it with a 30 ms read timeout. A reader thread blocks on the
  loopback socket and hands 4 KiB chunks to the pump over a 2-slot channel.
  netstack streams can't be cloned, and their `read` holds `&mut self` for
  the whole wait, so a lock shared by two copy threads would stall writes.
- netstack has no half-close, so EOF or an error on either side closes both.
  So do the idle timeout (300 s, or 60 s for FTP data) and a runtime relogin.
  An FTP control connection doesn't idle out while one of its data
  transfers is running, so slow multi-minute downloads keep their final reply.
- FTP: the companion picks an ephemeral passive port for each transfer, so a
  plain port forward can't carry the data connection. The 1337 forwarder
  reads the control channel line by line. For each `227`/`229` reply it binds
  the same port on the tailnet, accepting only the control peer's address,
  and rewrites the `227` address to the tailnet IP. `PORT`/`EPRT` are
  refused with `502`, because the companion can't dial a tailnet peer.

## Local API

Apps on the Vita can read the tailnet state and the Vita's tailnet address,
and add tailnet forwards at run time, through a token-checked HTTP API on
`127.0.0.1:41112`. The same API signs in and out, shares VitaCompanion and
serves the setup page (`page/setup.html`). The token is in
`ux0:data/tailscale-vita-api/token`. See [API.md](API.md). The listener
turns off upstream tailscale-vita's LocalAPI, which answered `logout`,
`down` and `up` from any app with no token.

## Memory

- Thread stacks: 256 KiB for the runtime, 64 KiB for accept, 64 KiB for the local API, 64 KiB for each connection pump, 32 KiB for each loopback reader.
- A forward added through the local API keeps 1 socket listening (32 KiB), and there are at most 2.
- netstack fixes each tailnet socket at 16 KiB rx + 16 KiB tx (`netstack::buf`, not configurable at this rev).
- Each port keeps `listen_pool` sockets listening (default `max_conns`, at most 4): that many
  connections can arrive at the same moment. The defaults hold 2 on 1337 and 4 on 1338,
  6 × 32 KiB in all.
- The newlib heap size is left at the default, the same as the demo (app build).

## Tailvita MCP (`daemon/`)

The same listener as a background service, which keeps running with no app
open and beside any game, and an app with a small screen that controls it: sign
in, share VitaCompanion, connect a computer, sign out and stop.

`daemon/build.sh` builds `daemon/build/tailvita-mcp.vpk` and the JSON file that
goes beside it in a release ([API.md](API.md#versions)):

```sh
~/.dotagents/bin/mac-run --get tailnet/daemon/build/ --get tailnet/Cargo.lock \
  'export VITASDK=/usr/local/vitasdk RUSTUP_HOME=/Users/liambsulliva/.rustup PATH=/Users/liambsulliva/.cargo/bin:$PATH; daemon/build.sh'
```

| Part | What it is |
| --- | --- |
| `eboot.bin` (TVIT00013) | `app/`. `ui.c` decides what the screen shows and what the buttons do, `screen.c` draws it, `start.c` starts the service, and `api.c` talks to it. |
| `eboot2.bin` (TVIT00014) | The listener built with `--features daemon`: a 2 MiB newlib heap inside a 15 MiB SELF budget. |
| `tailnet_shell.suprx` | `shell_module.c`, loaded into SceShell at run time by Tailvita MCP or VitDirStat. |
| `tailnet_capture.skprx` | `capture_kernel.c`, a kernel helper that Tailvita MCP loads at run time where `no-capture` is absent. It reads the frame on screen for the screenshot port. |

Nothing is written under `ur0:tai` and nothing loads at boot. After a
restart of the Vita, open Tailvita MCP or VitDirStat once. The service runs
while something uses it and ends 60 s after the last use
([API.md](API.md#who-keeps-the-service-running)).

### Staying up beside a game

The Vita ends every background service when an enlarged-memory game starts
(Ghost Trick is one), and SceShell then refuses to start one beside the game.
The SceShell module does three things about that. Its launch hook (the one
GrapheneCt's LowMemMode installs) makes the refused start pass. Its watchdog
checks every 5 s and starts the service again once it has been gone for
15 s, while `ux0:data/tailnet-listener/keepalive` exists. The app that starts
the service writes that file, and the service removes it when it ends on
purpose. Measured: the
tailnet is back about 25 s after a game launch, with nobody touching the
Vita.

The third is for SceShell itself, which ends the service by name in two cases:
when Tailvita MCP closes, and within a second of a start while Tailvita MCP isn't
open. The module makes SceShell skip that call for TVIT00014 while `keepalive`
exists, and logs `shell: kept the service when SceShell wanted to end it`. A
game that ends the service does it through the kernel, so that case is still the
watchdog's. Measured on firmware 3.65 on 2026-12-20. Without this, VitDirStat
couldn't start the service.

Tailvita MCP's screen and the service don't both fit beside a paused
enlarged-memory game. With Ghost Trick paused, opening Tailvita MCP ends the
service, and the watchdog's restart then closes Tailvita MCP. The service was
tried at 15, 13 and 11 MiB on 2026-12-20 with the same result. The service
alone runs beside the game, so close the game before opening Tailvita MCP.

The app does not start the service itself. It leaves `start-now`, and the
watchdog starts the service within a second. The app has to stay open until
the service answers: on 2026-11-24 the Vita rebooted within 5 s of three opens
in which an earlier launcher started the service and closed half a second
later. That a service coming up while its launcher closes is the cause is
suspected, not confirmed. The app starts the service itself only when no
watchdog is loaded.

Each start adds a byte to `open-attempts`, and the service removes the file
after a minute up or when it ends on purpose. A start that finds bytes there
follows starts that did not lead to a running service, and loads less: after
one, no kernel helper; after two, nothing in SceShell either; after three,
nothing at all for that one start, and the count starts again.

The service writes its start-up steps (`service: main entered` and so on)
straight into `launcher.log`, each with its own open, write and close, so
they are on the card even if the Vita dies a moment later. Its own log goes
through a queue and showed nothing for the three opens above.

The app (TVIT00011) and the service share one node key and one log, so only
one may run: each binds `127.0.0.1:41338` and the second one exits with
`listener.already_running`. Close TVIT00011 before starting the service.
Tailvita MCP's and the SceShell module's steps go to
`ux0:data/tailnet-listener/launcher.log`.

### Screenshots (port 1339)

The system screenshot (PS + Start) is no use beside a game: taken while an
enlarged-memory game is loaded, in front or suspended, it makes the system
end the service every time. PS alone does not, and neither does a system
screenshot with no game loaded.

So the service has its own screenshot port, `capture_port` (1339), on the
LAN and the tailnet. It is off on a new install, which has `capture_port = 0`
and a `no-capture` file. Connect, optionally send `jpeg <quality>` (1-100,
default 80), and read `OK jpeg <width> <height>` followed by the JPEG until
the connection closes, or `ERR <reason>`. The frame goes from the screen to
the socket; nothing is stored on the Vita. `~/.dotagents/bin/vita screenshot`
uses this port first.

How it works: `tailnet_capture.skprx` asks the display driver which
framebuffer is on screen and copies it out of the owning process into a
2 MiB block the service holds only while a picture is being sent
(`src/capture.rs`). The service encodes it 16 rows at a time.

Two things learned the hard way:

- A process can only call the helper if it started after the helper was
  loaded. Tailvita MCP loads it and must not call it; it writes
  `capture2-ready`, and the service offers the port only when that file
  exists.
- The helper must be loaded exactly once per boot. Tailvita MCP writes
  `capture2-tried` before it loads the helper and never loads it while that
  file exists, and the SceShell module removes it on its first load of a boot.
  The first scheme compared boot times, which drift by
  however long the Vita has slept: on 2026-11-21, after a night asleep, the
  launcher tried a second load (refused with `8002D013`, and the service then
  did not start) and a third, after which the Vita shut itself down.
- A small negative return value from a syscall reaches the caller with bit
  30 cleared (-7 arrived as `0xBFFFFFF9`), so the helper returns SCE-style
  `0x80F7xxxx` codes. Its first version also asked the kernel for a 2 MiB
  block and was refused; the current one allocates nothing.

A kernel module cannot be replaced without a reboot. If the helper's
interface changes, bump the `2` in `tailnet_capture.yml` and in
`capture2-ready`, so the new one loads beside the old.

### Install and stop

`vita install tailnet/daemon/build/tailvita-mcp.vpk` works on the LAN (6 s)
and over the tailnet (about 7 minutes at a hotspot's 5 KB/s). The Vita
refuses to replace the package while its service runs, and over the tailnet
that service is the link itself, so `vita` sends `quit TVIT00014; wait
3000ms; promote <folder>` as one command: the Vita finishes it alone and the
watchdog starts the new service. Reinstall after every rebuild; the system
binds the service's SELF at install time.

The SceShell module and the kernel helper are only replaced by a reboot
followed by opening Tailvita MCP, which says so when an older module is still
loaded. `vita launch TVIT00013` opens it too, but
only from the home screen (with a game in front the launch is ignored).

Files that switch things off, in `ux0:data/tailnet-listener/`:
`no-shell-module` (Tailvita MCP leaves SceShell alone and loads no kernel
helper), `no-capture` (the kernel helper is not loaded, from the next boot on)
and `stop` (the service exits). Files the parts leave for each other there:
`keepalive`, `start-now`, `shell-ready`, `capture2-ready`, `capture2-tried` and
`open-attempts`.

If something goes wrong: the bubble's parts live only in memory, so a
restart of the Vita removes the SceShell module and the kernel helper, and
nothing starts again until Tailvita MCP or VitDirStat starts it.

### Measured on the Vita

On 2026-11-20, with the build before 1.0.0. The tests for 1.0.0 are in
[TESTS.md](TESTS.md).

- On LiveArea with no app open, the tailnet answers 12-20 s after the start.
- With Ghost Trick in front, over the tailnet: `status`, a command, a file
  pull and a screenshot all work, and the service stays up. A screenshot is
  88-128 KB and takes 0.5 s on the LAN and 1.3-3 s over the tailnet.
- Inside a 16 MiB budget with a 6 MiB heap the service had 3.0 MiB free at
  start and 2.0 MiB once every thread was up; the heap peaked at 1.06 MiB
  used. Ghost Trick's own log showed 170 MB of its main memory free with the
  service running.
- On a phone hotspot with Ghost Trick in front, the same checks pass at
  about 5 KB/s: a screenshot takes 14 s (71 KB at quality 70) or 23 s
  (103 KB at 85), and a 200 KB upload and download each take about 40 s and
  come back identical.
- A soak on the home network ran 15 minutes clean (a check every minute, two
  identical screenshots); the heap stayed at 0.97 MiB used with a 1.16 MiB
  peak. It was then cut short when the Vita changed networks, so the
  one-hour soak is still to do.
- One start took 110 s to come online instead of 20: Tailscale's control
  server answered the map request after 82 s. Not seen again.

Open:

- 2026-11-24, three times: the Vita rebooted (no crash dump) while a file
  of more than about 300 KB went through the tailnet FTP forward. Once it
  was about a second after a 2.1 MB upload ended and the next file's data
  connection opened; once the service had logged almost nothing for 80 s
  first. Each time a second FTP session from another client was open. Cause
  unknown. The same day a 4.3 MB download straight from VitaCompanion on
  the LAN, with the service not running, went through.
- Early the same day every tailnet port refused connections while pings
  were answered: the main loop, the accept thread and a connection thread
  had all gone silent in the same second. Cause unknown. The service now
  ends itself when that happens (`sys::stall`) and the watchdog starts a
  fresh one.
- Whether the service reconnects by itself after a change of network is
  untested: it was not running during the one change so far.
- The first time the bubble was opened after a game had ended the service,
  the Vita said its saved data was corrupt and offered to delete it.
  Answering yes let it start. Not seen since.
- Not yet tested: sleep and wake, and a full one-hour soak.
