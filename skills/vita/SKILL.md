---
name: vita
description: Drive a PS Vita through the tailvita-mcp server: check status, install VPKs, launch or close apps, pull logs, take screenshots, and run edit-build-test loops.
argument-hint: "[install <app.vpk> | launch <TITLEID> | screenshot | logs | loop <goal>]"
---

# Drive a PS Vita

Requested: $ARGUMENTS

Run only the part the user asked for. Start with `vita_status` to confirm the Vita answers and see which route is active (LAN or tailnet) and which VitaCompanion version is running. If nothing answers, the Vita is asleep, off Wi-Fi, or VitaCompanion is not loaded. Report that and stop.

## Install a VPK

1. Confirm the `.vpk` path exists locally and was built or provided for this task.
2. Call `vita_install_vpk` with the `.vpk` path. It quits the app if it is running, uploads the package over FTP, and promotes it to a bubble.
3. Report the title ID, file count, and promote reply.

- Over LAN, uploads run at 500 KB/s or faster. Over a tailnet (especially a phone hotspot at 5 to 25 KB/s), a multi-megabyte VPK can take several minutes. On a slow link, prefer `vita_ftp_upload` to `ux0:/vpk/` and ask the user to install it in VitaShell, since one transfer survives a slow link better than many small staged files.
- Reinstalling Tailvita MCP (`TVIT00013`) stops its background service; reopen the bubble afterward.
- Replacing plugins under `ur0:/tai/` (`*.suprx`, `*.skprx`, `config.txt`) is not a VPK install. Ask the user for confirmation first, back up the existing files, and let the user handle the reboot.

## Launch or close an app

- Launch by title ID with `vita_command`: `launch <TITLEID>`.
- Close one app with `vita_command`: `quit <TITLEID>`.
- Ask the user before sending `quit all` or `reboot`.
- The Vita runs one foreground app at a time. `launch` is ignored while a game is in front and works from LiveArea.
- `launch` returns `Launched.` once the shell accepts the request. Confirm the app started by checking its log or taking a screenshot.
- When using Tailvita MCP (`TVIT00013`), its background service (`TVIT00014`) stays up with no app open and recovers beside enlarged-memory games after about 25 seconds. After a reboot, open the bubble once to start it.

## Pull logs and browse files

- List directories with `vita_ftp_list`, download logs or dumps with `vita_ftp_download`, upload files with `vita_ftp_upload`, and delete files with `vita_ftp_delete` (ask the user before deleting).
- Never read or print `ux0:/data/tailscale-vita/config.toml`, which holds the Tailscale auth key.
- Common log paths: `ux0:/data/tailnet-listener/launcher.log`, `ux0:/data/tailnet-listener/listener.log`, and crash dumps under `ux0:/data/*.psp2dmp`.

## Screenshots

- If Tailvita MCP's capture port (`1339`) is open, pull a JPEG from it so nothing is written to the memory card and enlarged-memory games do not lose the background service.
- Otherwise, use synthetic input (`press ps; wait 100ms; press start; wait 100ms; release start; release ps`), pull the new image from `ux0:/picture/SCREENSHOT/`, and open it with `vita_show_image`. Note that the system screenshot shortcut ends the background service while an enlarged-memory game is loaded, and some apps block system screenshots.

## Edit-build-test loop

When asked to iterate until a crash is gone or a screen looks right:

1. Build the project with `vita_build` (or the repo's build command) and deploy with `vita_install_vpk` or `vita_loop`.
2. Launch the app and capture the log or screenshot that shows the current state.
3. State what changed, what still fails, and the single change to try next.
4. Make one targeted edit per round and commit locally when a round improves the result. Never push without the user's approval.

Stop when:

- The goal is met, with the log lines or screenshot that confirm it.
- Five rounds are done without finishing; report what remains.
- Two rounds in a row make no progress; report what you tried instead of guessing again.
- The Vita stops answering or needs user action (a reboot, plugin edit, or manual input).
