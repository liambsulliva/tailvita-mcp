# tailvita-mcp

Tools for driving a PS Vita with AI agents, reachable over a Tailscale tailnet. See it in action at [tailvita.liambsullivan.com](https://tailvita.liambsullivan.com).

## How it fits together

```
agent on liams-nas ── dotagents bin/vita ──┬── LAN 10.0.0.151 ─────────────┐
                                           └── tailnet 100.96.148.83 ──────┤
                                               (tailnet listener)           │
                                                                            ▼
                                      VitaCompanion 1.08 on the Vita: FTP :1337, commands :1338
```

- **VitaCompanion** is a taiHEN plugin pair loaded at boot from `ur0:tai/` (`vitacompanion_kernel.skprx` under `*KERNEL`, `vitacompanion.suprx` under `*main`). It serves FTP on port 1337 and a line-based command port on 1338 (`launch`, `quit`, `press`/`release`/`wait` synthetic input, `promote`, `screen`, `nosleep`, `reboot`, `version`).
- **The tailnet listener** (`tailnet/`) joins the tailnet as host `vita` and forwards tailnet ports 1337 and 1338 to the companion on loopback. It runs as Tailvita MCP, an app with a background service that stays up beside games (`TVIT00013` and `TVIT00014`), or as an app that works only while it is open (`TVIT00011`). Both share their node identity with the tailscale-vita demo (`TVIT00010`), so only one of them runs at a time.
- **The agent side** ships two layers: generalized skills in [`skills/`](skills/vita/SKILL.md) (`vita` and `vita-release`) for driving a Vita through the TypeScript `vitacompanion` MCP server (`vitacompanion-slim/tools/mcp-server.ts`), and my own CLI wrapper in [dotagents](https://github.com/liambsulliva/dotagents) (`bin/vita`, `bin/vita-loop`). `bin/vita` tries the Vita's local network first, through the Mac and then straight from the NAS, and falls back to the tailnet.

## Current state

| Path | What it is | State |
| --- | --- | --- |
| `vitacompanion/` | Companion plugins: FTP server, command port, kernel and user modules. Forked from [devnoname120/vitacompanion](https://github.com/devnoname120/vitacompanion), with history kept under this path. | `main` holds 1.10 plus the slim memory knobs. **The Vita runs slim 1.08** (commit `a997d7d`, 256 KiB pool, 64 KiB FTP buffer); upstream 1 MiB builds (1.08 and 1.12) starve SceShell at boot alongside nine other `*main` plugins. |
| `tailnet/` | The tailnet listener, as a background service and as an app. See [tailnet/README.md](tailnet/README.md), and [tailnet/API.md](tailnet/API.md) for the local API other Vita apps use. | Runs without the bubble open (`tailnet_shell2`), includes an in-app VitaCompanion installer (`POST /setup/install`) and mobile-first "Connect a computer" page, and works from the Mac and the NAS. |
| `skills/` | Generalized agent skills (`vita`, `vita-release`) built on the `vitacompanion` MCP tools. | Ready to copy into any MCP-capable agent setup. |
| `mockup/` | Clickable mockups of Tailvita MCP's screen and setup page, in Svelte. Run `npm ci && npm run dev` there. | The built screen follows them. |
| `site/` | The site at [tailvita.liambsullivan.com](https://tailvita.liambsullivan.com), in Astro. Run `npm ci && npm run dev` there. | A push to `main` that changes `site/` deploys it to GitHub Pages. |
| `tailnet/vendor/tailscale-vita/` | tailscale-vita `88a992c`, patched so the listener decides when to sign in and gets the link, which upstream writes to the log. See its `PATCHES.md`. | Vendored. |
| `tailnet/vendor/ts-control/` | ts-control from tailscale-vita `88a992c`, patched so packet-filter source ranges like `100.64.0.0-100.115.91.255` (Tailscale's default ACL) parse. Without it every tailnet packet is dropped. See its `PATCHES.md`. | Vendored. |
| `tailnet/vendor/wg-engine/` | wg-engine from tailscale-vita `88a992c`, with the per-packet log lines lowered to `debug`. See its `PATCHES.md`. | Vendored. |
| `tailnet/vendor/netstack/` | netstack from tailscale-vita `88a992c`, patched so a listener replaces sockets stuck mid-handshake. Without it a port answers "Connection refused" for good once every one of its listening sockets has taken a connection attempt the client abandoned. See its `PATCHES.md`. | Vendored. |
| `vitacompanion-slim/` | Paul's memory-reduced companion, imported from the Mac. `tools/` holds the `vitacompanion` MCP server in TypeScript: status, commands, FTP, VPK install, srcVita builds and `vita_loop` actions. It finds the Vita on the local network. With `VITA_TAILNET_HOST` set to the Vita's tailnet name it also reaches it from elsewhere. | The companion is reference; its memory knobs are ported to `vitacompanion/`. The Mac runs a copy of `tools/` as its `vitacompanion` MCP server. |
| `recorder/` | Records an app's screen and sound to the memory card as H.264, and converts the recording to MP4. See [recorder/README.md](recorder/README.md). | Recorded Ghost Trick's debug build across a chapter load with no loss, for about 3 minutes in each art set. The whole route, nearly 9 hours, lost 3 of 1.9 million pictures. |
| `ps-vita-mcp/` | devloop and resident MCP servers. | Not imported yet (still on the Mac). |

### The device

- Companion **1.08**, built from `a997d7d` with the slim memory sizes (256 KiB `taipool` and 64 KiB FTP buffer, vs upstream's 1 MiB and 512 KiB). Rebuilding that commit on the Mac gives a kernel module byte-identical to the one on the Vita. Its user module also needs VitaSDK's `taipool` library (`vdpm taipool`), which isn't on the Mac yet.
- The Vita reaches the tailnet through the listener only. Over the tailnet, ping takes 25 to 400 ms and FTP downloads run at about 25 KB/s; the LAN gives about 500 KB/s from the NAS, and about 2 MB/s through the Mac (measured on 2026-12-19).
- A backup of the running 1.08 pair is in `ux0:data/tmp/companion-1.08/`.

### Screenshots

`bin/vita screenshot` first asks Tailvita MCP for a JPEG from its capture port, 1339. If that port is closed, it uses the Vita's own screenshot: it fires hold-PS-press-Start through the companion's synthetic input, waits for the new image under `ux0:/picture/SCREENSHOT/<app>/`, pulls it and deletes it on the Vita. An app that blocks system screenshots gives no image that way.

### Live capture

`stream.mts` streams video of the Vita's screen, and is purpose-built for [GPT-6.3 Astra's video analysis tool](https://developers.openai.com/api/docs/guides/tools-video-understanding), `video_read`. It reads the capture port over and over. It writes the JPEGs to stdout as MJPEG and one JSON line for each frame to stderr. It needs Node 24 and dotagents' `bin/vita.mts`, and Tailvita MCP must be running on the Vita.

```sh
node stream.mts 20 > clip.mjpeg 2> frames.jsonl   # 20 frames
node stream.mts | ffplay -f mjpeg -                # until you close it
```

| Option | Effect |
| --- | --- |
| `[frame-count]` | Stops after that many frames. Without it the stream runs until it is closed. |
| `--quality 1-100` | Sets the JPEG quality. The default is 85 on the LAN and 70 over the tailnet. |
| `--overlap` | Asks for the next frame while the current one is arriving. It has no effect over the tailnet, where the daemon accepts one capture connection at a time. Not yet tested on the Vita. |

In each JSON line, `offset` and `bytes` locate the frame in stdout. `requested` and `received` are this machine's clock in milliseconds, and the daemon took the picture between the two. With `--overlap` that window also covers the wait behind the previous frame.

**Frame rate.** Expect 1 to 2 frames a second on the LAN and less over the tailnet, so use it to see what is on screen and not to judge animation timing. The daemon encodes on the Vita's CPU and needs a new connection for each frame. A lower `--quality` sends fewer bytes, which helps most on a slow link: on a phone hotspot a frame took 23 s at 85 (103 KB) and 14 s at 70 (71 KB).

**Enlarged-memory games.** Capture works with one in front, and was measured with Ghost Trick on 2026-11-20. Launching the game makes the Vita end the daemon, and its watchdog brings it back about 25 s later. A running stream waits for it and then goes on, leaving a gap in the frame times. The stream never falls back to the system screenshot, which would end the daemon again.

After the first frame, a request that is refused, times out or brings a cut-off picture is tried again for 3 minutes. That covers the tailnet forwarder holding its one capture slot, and a stalled daemon, which ends itself after 45 s and is started again by its watchdog. Cut-off pictures are never written. A failure on the first frame ends the stream at once.

Tests, with no Vita needed: `~/.dotagents/bin/mac-run node --test stream.test.mts follow.test.mts`.

#### Making a clip for GPT-6.3 Astra

MJPEG is JPEGs one after another, with no timestamps. Converted directly, ffmpeg assumes 25 frames a second and the clip plays far too fast. These commands take each frame's time from `received` in `frames.jsonl` and write an MP4 that runs at the speed of the capture. Run them in the folder that holds `clip.mjpeg` and `frames.jsonl`.

```sh
mkdir frames
ffmpeg -f mjpeg -i clip.mjpeg -c copy -start_number 0 frames/%d.jpg
node -e '
const lines = require("fs").readFileSync("frames.jsonl", "utf8").split("\n");
const rows = lines.filter((line) => line.startsWith("{")).map((line) => JSON.parse(line));
rows.forEach(({ frame, received }, i) => {
  const next = rows[i + 1]?.received ?? received + 1000;
  process.stdout.write(`file frames/${frame}.jpg\nduration ${(next - received) / 1000}\n`);
});
process.stdout.write(`file frames/${rows.at(-1).frame}.jpg\n`);' > frames.txt
ffmpeg -f concat -i frames.txt -t "$(awk '$1 == "duration" { total += $2 } END { print total }' frames.txt)" -vf fps=10 -c:v libx264 -pix_fmt yuv420p clip.mp4
```

Upload `clip.mp4` and ask Astra for timestamps. Add each timestamp in milliseconds to the first frame's `received` time to get the approximate wall time. If the game logs seconds since launch, align the two clocks at a visible event first. Each frame was captured between `requested` and `received`. The clip rounds times to 0.1 seconds and holds the last picture for one second.

The clip is 10 frames a second only because it repeats each picture until the next one arrives. Reading it at more than 2 frames a second shows Astra little or nothing new, and anything that happens between two pictures is missing. The clip has no sound. Use the recorder when you need every picture, or sound.

### Recording with sound

`recorder/` records an app at full speed, with its sound, into the Vita's memory card. The app has to ship and load `recorder_app.suprx`, so it works in your own debug builds and not in commercial games. It doesn't need Tailvita MCP.

```sh
node recorder/record.mts start --name run-1
node recorder/record.mts stop
node recorder/record.mts pull run-1 ~/recordings
node recorder/record.mts convert ~/recordings/run-1   # writes run-1.mp4 and a loss report
```

[recorder/README.md](recorder/README.md) has the options, the picture sizes that keep up, and how to add it to an app.

### Following files while a game writes them

`follow.mts` copies the new bytes of one or more growing files to local files. It needs the same setup as `stream.mts`, but not Tailvita MCP.

```sh
node follow.mts ux0:/data/ghosttrick/captures/burst/window.bin=window.bin ux0:/data/ghosttrick/run.log=run.log
```

It prints one JSON line to stderr for each pull. `--interval` sets the seconds between rounds (default 1), and `--idle` ends the run after that many seconds without new bytes. It continues from the size of the local file, so the same command resumes after a failure. It stops if the file on the Vita is shorter than the local one.

**Keep to one FTP session at a time with companion 1.08.** Name every file you need in one `follow.mts` call, and run no `vita get`, `vita logs`, `vita ls` or `vita screenshot` beside it. 1.08 takes its FTP memory from the `taipool` library. Versions of taipool before 2026-11-15 damage their block list when one session closes while a later one stays open and a third then opens. The next allocation or free loops forever, and after that FTP accepts connections but sends no greeting, while the command port still answers. Two downloads at once can't work on 1.08 in any case, because its 1 MiB heap has no room for a second 512 KiB buffer.

This matches a stall on 2026-12-19, when a `run.log` pull ran beside a reader that opened a new session for each poll. An offline run of the old taipool code hung the same way, but which taipool version the Vita's copy was built with is not recorded. The capture port stalled in the same second, and how the two are connected is not confirmed.

Only a restart of the Vita clears a hung FTP server. Turning Wi-Fi off doesn't, and it takes the command port down too: the companion stops that port first and then waits forever for the FTP thread. Companion 1.10 doesn't use taipool.

## Rules for deploying companion modules

On 2026-11-18 a 1.10 build with a kernel screenshot command was deployed over 1.08 and bootlooped the Vita (spinning wheel, freeze, power off). On 2026-12-20 both upstream 1.12 (`1 MiB` `USER_RW` memblock) and upstream 1.08 (`1 MiB` `taipool`) halted boot the same way, because SceShell already loads nine other `*main` plugins on this Vita and only the slim 256 KiB build fits. Always follow these rules when touching `ur0:tai/`:

1. Build on the version the Vita runs. Check `vita cmd version` first, and stop if it differs from the source you built.
2. Back up the running pair to `ux0:data/tmp/` and check the hashes before writing to `ur0:tai/`.
3. Deploy the kernel and user modules together; the user module requires an exact kernel ABI version.
4. Liam approves every `ur0:tai/` write and does the reboot.

To recover from a bootloop: boot without plugins, open VitaShell, and copy the backup pair over `ur0:tai/` (by hand, or through VitaShell's FTP server).

## Branches

| Branch | Contents | State |
| --- | --- | --- |
| `main` | Everything above. | |
| `companion-screenshot` | Kernel screenshot command on 1.10 (kernel ABI 4). | **Do not deploy**: this pair bootlooped the Vita. Kept for reference. |
| `bg-plugin` | The listener packaged as a background service (`tailnet/daemon/`) with a run-time SceShell hook, a watchdog and a screenshot port, plus the Rust `vpk-tool` that writes its SFO pair. | In progress. |
| `companion-screenshot-1.08` | The same command ported onto 1.08 (`a997d7d`). 43 host tests pass and the kernel module builds. | Not deployed. The user module needs `taipool`; the kernel side carries the same new code as the bootlooping build. |

## Roadmap

- **Tailnet throughput.** About 25 KB/s against 500 KB/s on the LAN; the limit looks like the Vita's userspace network stack, not the forwarding code.
- **Import `ps-vita-mcp/`** from the Mac.
- **Tailnet while another app is open.** The background service in `tailnet/daemon/` does this, and `tailnet/README.md` has its numbers and open points. These are the other options:
  - *Listener as a SceShell plugin: closed, measured 2026-11-20.* A 7 KB probe module, loaded into SceShell at run time (no `ur0:tai/config.txt` change), logged the shell's free memory. The probe (`shellprobe/`) has since been removed; it is in the history up to commit `befd32e`. From 29 s after boot, on LiveArea and with Ghost Trick running, `sceKernelGetFreeMemorySize` reports -2,048 KB of user memory and 0 of CDRAM and physically contiguous memory. The largest block the shell would give was 64 KiB; 256 KiB failed with `0x80024302`. The listener needs about 7 MB (3.0 MB image, 1.2 MB heap, 2.4 MB stacks). Upstream tailscale-vita hit the same wall at `88a992c` (`docs/PLUGIN-DEPLOY.md`), and no published plugin gets several MB in SceShell after boot. Ten user plugins already load under `*main` on this Vita. Their files total about 300 KB; what they allocate at run time has not been measured, so how much removing them would free is unknown.
  - *Subnet route from a machine on the Vita's network:* needs no Vita change, but needs a second machine there and a route approval.

## Conventions

- Each component keeps its own build tool at its root: CMake for `vitacompanion/`, Cargo for Rust crates, and npm for TypeScript, which Node 24 runs directly. Paul's tests stay in Python (`python3 -m unittest discover -s tests`); the rest run with `node --test`.
- Builds run on the Mac with `~/.dotagents/bin/mac-run`; the NAS takes only short builds when the Mac is unavailable. The Mac's VitaSDK has `libk` installed (needed by 1.10's user module).
- The repo's own code is under the MIT licence in [LICENSE](LICENSE). Each subtree keeps its upstream license and notices.
- Secrets never go in the repo: auth keys, device tokens and `*.priv` files are ignored by `.gitignore`. Never read or print `ux0:/data/tailscale-vita/config.toml`; it holds the Tailscale auth key.
