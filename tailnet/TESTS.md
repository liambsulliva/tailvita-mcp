# On-device tests for Tailvita MCP 1.1.0

They cover [API.md](API.md) and all run on a real Vita, against the exact VPK
that the release will carry. A skipped test counts as a failure.

On 2026-12-26 these passed on firmware 3.65 with the 1.1.0 release VPK:

- Test 48 (in-app upgrade from VitaCompanion 1.08 to 1.13 slim, live download from GitHub, backups preserved, restart into 1.13).

On 2026-12-21 these passed on firmware 3.65 with the 1.0.1 release VPK:

- Tests 7, 8 and 10 (sign-in).
- Tests 44, 45, 46 and 47 (VitaCompanion install and backups).

On 2026-12-20 these passed on firmware 3.65, with 1.0.0 or a build before it, so
1.1.0 still has to repeat them and test 44 with slim 1.13:

- Test 1, 20 starts out of 20.
- Test 2 after a restart, once.
- Test 3 for an app closed with `quit`. Closing the card by hand is open.
- Test 33.

Test 4 failed beside Ghost Trick for the reason in
[README.md](README.md#staying-up-beside-a-game), and passed on the home screen.
No other test has a recorded pass.

Tests marked **OK** install, delete, restart the Vita or sign it out, and Liam
approves each of those runs. Copy `ux0:data/tailnet-listener` aside before the
first run. Never read or copy `ux0:/data/tailscale-vita`, which holds the keys.

## First, because the design depends on them

`daemon/test/starter/` is a small app, TVIT00016, that starts the service the way
VitDirStat does. Test 2 uses it.

1. **OK.** The service starts while the Tailvita MCP screen stays open, 20
   times, and the Vita never restarts.
2. **OK.** The service starts from another app by the steps in API.md, with
   Tailvita MCP never opened in that boot. Repeat after a Vita restart.
3. With sharing on, close Tailvita MCP, with PS and from its LiveArea card. The
   service still answers 10 minutes later. An earlier note suspects that
   closing the card ends it.
4. The screen opens on the home screen and over a paused app that has no
   enlarged memory, and the launcher's log shows the memory left.
5. The service can read `ur0:tai` and the taiHEN config. If it can't, both
   checks say `unknown`.
6. The service can tell within 10 s that a named app has closed.

## Sign-in

7. **OK.** With no Tailscale config or keys, the app opens to "Signed out" and
   no link is created until Sign in is pressed.
8. **OK.** A phone scans the code and approves it, and the screen shows the
   address within 30 s.
9. Cancel the code and sign in again. The new link works.
10. The log, the card and the setup page never contain the link.
11. **OK.** Sign out removes the Vita's access, turns sharing off, and the Vita
    stays signed out after a restart, also with an old auth key in the config.
12. **OK.** Expire the key in the Tailscale console. The screen shows "Sign-in
    expired", and a new sign-in works.
13. Turn Wi-Fi off during a sign-in, then on. The sign-in continues or gives a
    new link.
14. Tailscale lists one device through all of these, also after opening the
    tailscale-vita demo.

## VitaCompanion sharing

15. On a new install, ports 1337, 1338 and 1339 are closed on the tailnet.
16. Turning sharing on opens 1337 and 1338, and an FTP listing and `version`
    work from a computer on the tailnet.
17. Turning it off during a download ends that download, and both ports refuse
    new connections within a second.
18. **OK.** The choice survives a restart of the service and of the Vita, both
    on and off.
19. Sharing can't be turned on while VitaCompanion isn't running.

## Setup and restart

20. The page opens on a phone and on a computer from the QR code, and `url` is
    right when port 8080 is taken.
21. The page stays up while VitaShell is open, and while VitDirStat is closed.
22. The checks for the files and the config turn to done as each is fixed, with
    the config in `ur0:tai` and in `ux0:tai`.
23. "Restart Vita" refuses while a check says `missing`.
24. **OK.** After the restart the open tab reconnects, the app asks about
    sharing, and the MCP settings on the page work as pasted.
25. **OK.** With the two lines taken out of the config, the app says
    VitaCompanion isn't running and reopens the setup.
26. The undo steps in [API.md](API.md#backups-and-undo) work as written: hold L
    while starting, restore the backup with the highest number, restart. The
    same steps with 1.0.0's single backup were OK. Test h-encore too if a Vita without Enso is at hand.
27. The page refuses a wrong `Host` and can't be opened on the tailnet, and its
    answers have no token, key, link or account name.

## VitaCompanion install

44. **OK.** With VitaCompanion's files and config lines removed, the installer
    puts the slim 1.13 build in place, and after a restart the
    Vita boots with all its other plugins and `version` answers `1.13`. Have
    the working files and the config on `ux0:` first, because a failed boot
    needs L held while starting and VitaShell to undo it.
45. Run the installer twice in a row with VitaCompanion not running. The second
    run changes no file in `ur0:tai` and adds no backup.
46. With a line of its own added to the config and VitaCompanion's two lines
    taken out, the installer saves the config as `config.txt.bak2` and leaves
    `config.txt.bak` as it was.
47. With VitaCompanion listed under `ux0:tai/`, the installer puts a `#` in
    front of those lines and adds its own, and the Vita boots with one copy.
48. **OK.** With VitaCompanion `1.08` running, Tailvita MCP shows `Update
    VitaCompanion` (`1.13`) and `companion.update_available` is `true`. Running
    it backs up the `1.08` plugins, writes slim `1.13`, keeps the install
    dialog open on `Restart Vita` while `1.08` is still running, and after a
    restart boots with `version` answering `1.13` and the update row gone.

## Running and stopping

28. With nothing using it, the service ends 60 s after the app closes and the
    watchdog leaves it off.
29. With sharing on, ending a VitDirStat FTP session leaves the service up.
30. With a VitDirStat FTP session open, closing Tailvita MCP leaves it up.
31. Close VitDirStat from the home screen during FTP. Its forward is gone
    within 10 s.
32. Stop ends the service, and it stays off until an app starts it.
33. With sharing on, start Ghost Trick. The service is back within 30 s.
34. Open and close Tailvita MCP 10 times within a minute each. The start guard
    doesn't trip.

## Endurance

35. The service runs for an hour with sharing on and a check every minute.
36. It reconnects after sleep, and after a change of Wi-Fi network.
37. Twenty 5 MB uploads and downloads through port 1337, with a second FTP
    client connected, cause no restart, and every file matches by hash.

## Install, update and remove

38. **OK.** A new install has no kernel helper loaded.
39. **OK.** An update over the current TVIT00013 keeps the sign-in, the
    open ports and the screenshots, and asks for a restart when the old module
    is still loaded.
40. **OK.** Removing the app leaves the sign-in, and installing again needs no
    new one.
41. On firmware other than 3.60, 3.65, 3.67 and 3.68 the app says so and loads
    nothing. This needs a second Vita, or a build that pretends.
42. `tailvita-mcp-api2.json` matches the VPK's size, SHA-256 and `release.json`.
43. **OK.** An API 2 client picks the right release from a test repo whose
    releases are, in order of publishing, `v1.9.0` (API 2), `v2.0.0` (API 3),
    `v1.10.0` (API 2), `v1.11.0` (API 2, pre-release) and `v1.12.0` (API 2,
    draft). It installs `v1.10.0`, and both downloads come from that tag, also
    when `v1.10.1` is published between the two. Repeat with enough API 3
    releases that the API 2 ones are on page 2 of the list. With an API 3 build
    installed, it offers no downgrade. The client's repo address has to be
    changeable in a test build.
