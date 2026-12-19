# Local API

The tailnet listener answers HTTP on `127.0.0.1:41112`, on the Vita only. An
app on the Vita uses it to learn whether the tailnet is up and the Vita's
address on it, and to put one of its own TCP ports on the tailnet, for
example VitDirStat's FTP server on 2121. Both builds serve it: the Tailnet
Daemon (TVIT00013, service TVIT00014) and the foreground app (TVIT00011).
The code is in [`src/api.rs`](src/api.rs) and [`src/forwards.rs`](src/forwards.rs).

## The token

At every start the listener makes a new 64-character hex token and writes it,
with no newline, to:

```
ux0:data/tailscale-vita-api/token
```

It deletes the old file before it starts listening, so a token file is never
older than the running listener. If the file is missing, the API is not up:
either no listener is running, or it is a build from before this API.

Send the token on every request:

```
Authorization: Bearer <token>
```

Read the file again after a `401`; the listener may have restarted. The
folder holds nothing else. Never read `ux0:data/tailscale-vita/`, which holds
the Tailscale auth key.

## Requests

Every request needs the token, or the answer is `401`. The API listens on
loopback only, and answers `403` to any peer that isn't loopback. Answers are JSON with
`Connection: close`, one request per connection. The values in the
examples below are made up. Errors look like
`{"error":"..."}`.

### Tailnet state and address

```
GET /node HTTP/1.1
Authorization: Bearer <token>
```

`200` with:

```json
{"tailnet":"up","ip":"100.64.0.7","name":"vita.example.ts.net"}
```

| Field | Value |
| --- | --- |
| `tailnet` | `"up"` when the Vita has a tailnet address and the link is live or only slow. `"down"` while it connects, after it lost the link, when the node needs a login, or while the tailnet is restarting. |
| `ip` | The Vita's tailnet IPv4 as a string, or `null` before control has assigned one. |
| `name` | The Vita's MagicDNS name, without the trailing dot, or `null` before the first map from control or when the name is a bare host name. |

A forward added while `tailnet` is `"down"` answers `202` and binds once the
tailnet is up. An app can check `/node` first and show the tailnet as offline
instead. Peers reach a forward at either `ip` or `name`.

Any other method on `/node` gets `405`.

### Add a forward

```
POST /forward HTTP/1.1
Host: 127.0.0.1
Authorization: Bearer <token>
Content-Type: application/json
Content-Length: 26

{"port":2121,"kind":"ftp"}
```

The listener binds `port` on the Vita's tailnet address and forwards each
connection to `127.0.0.1:<port>`. `kind` must be `"ftp"`, which is also the
default. An `ftp` forward also carries the passive data connections. The
forwarder reads the control channel, binds the port from each `227` or `229`
reply on the tailnet for the control peer only, and rewrites the `227`
address to the Vita's tailnet IP. So the FTP server should answer `PASV`
with `127.0.0.1` or its LAN address. `PORT` and `EPRT` are refused with `502`.

| Status | Body | Meaning |
| --- | --- | --- |
| `201` | `{"port":2121,"kind":"ftp","state":"listening"}` | Added and listening on the tailnet. |
| `200` | the same | It was there already. Asking again is safe. |
| `202` | `{"port":2121,"kind":"ftp","state":"pending"}` | Added, but the tailnet is not up yet. It binds when the tailnet comes up. |
| `400` | | The body is not JSON, `kind` isn't `"ftp"`, or `port` is below 1024 or above 65535. |
| `409` | | The port is the listener's own (1337, 1338, 1339, 41112, 41338, or any `[[forward]]` in its config.toml), or 2 forwards exist already. |
| `500` | `{"error":"tailnet bind failed: ...","port":2121}` | The tailnet bind failed. The forward is dropped; asking again retries. |

At most 2 forwards exist at once. Each allows 2 control connections at once.

**Answer time.** With the tailnet up, the answer comes once the port is
bound, normally within about 200 ms. The listener waits at most 3 s for the
bind. With no tailnet session, as while the tailnet restarts, `202` comes at
once. Give this request a read timeout of at least 4 s. After a timeout or a
broken connection, the forward may exist anyway, so send `DELETE` for the
port before giving up.

### Remove a forward

```
DELETE /forward?port=2121 HTTP/1.1
Authorization: Bearer <token>
```

`200` with `{"port":2121,"removed":true}`, or `404` if there was none. The
tailnet port stops taking new connections at once. A connection already open
runs until either side closes it or it is idle for 5 minutes.

### List forwards

```
GET /forward HTTP/1.1
Authorization: Bearer <token>
```

`200` with `{"forwards":[{"port":2121,"kind":"ftp","state":"listening"}]}`.
`state` is `listening`, `pending` (no tailnet yet) or `failed` (with an
`error` field). A `failed` forward stays in the list but carries nothing,
so treat it as missing. `POST` it again to retry the bind.

## How long a forward lasts

A forward lasts until the app removes it or the listener process ends. It
survives the tailnet reconnecting: it goes back to `pending` and binds again
when the tailnet is up. It does not survive a restart of the listener, which
also changes the token. An app should:

1. read the token and `POST /forward` when it starts serving,
2. `DELETE /forward?port=...` when it stops, and when it quits,
3. `POST` again after a `401`, a refused connection, or a list that doesn't
   show its port, since all three mean the listener restarted. A `POST` for
   a forward that exists is safe, so an app may simply repeat it.

An app that is closed from the home screen gets no chance to send `DELETE`,
and its forward stays until the listener restarts. That forward still takes
one of the 2 places. An app that may do this should save the port it
forwarded and `DELETE` it at its next start, before it adds a new one.

Don't check for the forward and then add it again in a second thread while
the app may be stopping. The `DELETE` can land between the check and the
`POST`, which leaves a forward the app no longer serves.

## What's gone

Upstream tailscale-vita's LocalAPI used the same port with no token. Any app
on the Vita could `POST /localapi/v0/logout` (expire the node key shared with
the tailscale-vita demo), `/down` or `/up`, and read `/status` and
`/netmap`. Nothing in this repo, dotagents or VitDirStat called it, so the
listener turns it off (`localapi_port = None`, in `src/config.rs`). There is
no logout or down request in this API. To take the Vita off the tailnet,
stop the listener: hold L while opening the Tailnet Daemon bubble, or close
the app.

## Testing

The API is on the Vita's loopback, so a host can't reach it. The host tests
(`cargo test` in `tailnet/`) drive it over a host loopback socket. On the
Vita, test it from an app such as VitDirStat.

# Proposed for API version 2 (not built yet)

Nothing in this section exists. It is the proposal for Tailnet MCP 1.0.0, the
first release VitDirStat installs, and it waits for Liam's approval. The
sections above describe what runs today, and all of it stays as it is except
where this section says otherwise. The on-device tests are in
[TESTS.md](TESTS.md), and the screens are in [`../mockup`](../mockup).

## Versions

The app version is `1.0.0`. The API version is a whole number that goes up
when a client has to change. Today's API is 1 and this one is 2. A `404` from
`GET /state` means API 1.

Each GitHub release has a tag, `v` and the version, and carries two files:

- `tailnet-mcp.vpk`
- `tailnet-mcp-api2.json`, with the release's own API version in its name.
  Made-up values:

```json
{"version":"1.0.0","api":2,"file":"tailnet-mcp.vpk","size":2163708,"sha256":"<64 hex characters>"}
```

### Find the newest release a client can use

A client that knows only API 2 must keep finding API 2 releases after an API 3
release is out. `releases/latest` can't do that, because it gives one release
whatever its API version. The file name can, because GitHub's release list
shows it without a download for each release.

1. Get `https://api.github.com/repos/liambsulliva/tailvita-mcp/releases?per_page=30&page=1`
   with a `User-Agent`, which GitHub requires. Read further pages until one is
   an empty list.
2. Skip entries where `draft` or `prerelease` is `true`, and entries whose
   `assets` lack `tailnet-mcp-api2.json` or `tailnet-mcp.vpk`.
3. Take the entry with the highest version in `tag_name`, compared as numbers,
   so `v1.10.0` is above `v1.9.0`. Don't go by list order or date, because a
   fix for API 2 can come out after the first API 3 release.
4. Keep that `tag_name`, and get both files from it:
   `https://github.com/liambsulliva/tailvita-mcp/releases/download/<tag_name>/tailnet-mcp-api2.json`,
   then the same address with the JSON's `file`. A release that lands in between
   changes nothing.
5. Before installing, check that `version` is the tag without its `v`, that
   `api` is 2, and that the size and SHA-256 match.

If step 2 leaves nothing, there is no release for this client. GitHub allows 60
of these list requests an hour for each internet address without a login, so
treat a `403` or `429` like GitHub not answering. A failed check at launch shows
nothing.

A client never replaces a newer API with an older one. If the installed
`release.json` has a higher `api` than the client knows, the client needs the
update, not Tailnet MCP.

The VPK holds `release.json` with the same `version` and `api`, so a client
reads the installed version from `ux0:app/TVIT00013/release.json` without
starting anything. If TVIT00013 is installed without that file, it is a build
from before 1.0.0.

## Read everything: `GET /state`

Poll it once a second while a screen shows it.

```json
{
  "version": "1.0.0",
  "api": 2,
  "tailnet": {
    "state": "up",
    "ip": "100.64.0.7",
    "name": "vita.example.ts.net",
    "login_url": null,
    "expired": false,
    "error": null
  },
  "companion": {"running": true, "version": "1.08", "shared": true, "ports": "open"},
  "setup": {"step": "none", "url": null, "files": "ok", "config": "ok"},
  "users": ["companion"]
}
```

| Field | Value |
| --- | --- |
| `tailnet.state` | `signed_out`, `signing_in`, `connecting`, `up`, `offline` or `error`. `offline` means Wi-Fi or Tailscale doesn't answer, and the service keeps trying. `error` is final and has a reason in `error`. |
| `tailnet.login_url` | The link to show as a QR code, only in `signing_in`. It is `null` for the first seconds, until Tailscale sends it. |
| `tailnet.expired` | `true` with `signed_out` when Tailscale ended the sign-in, which it does after 180 days by default. |
| `companion.running` | Whether VitaCompanion answered `version` on `127.0.0.1:1338` within 2 s. The service checks every 5 s while setup is open or sharing is on, and otherwise when `/state` is read and the last check is over 5 s old. |
| `companion.shared` | The switch, as saved on the card. |
| `companion.ports` | `open`, `closed`, or `waiting` when sharing is on but the tailnet is not up. `failed` when a port didn't open. |
| `setup.step` | `none`, `guide`, `restarting` or `done`. See [VitaCompanion setup](#vitacompanion-setup). |
| `setup.url` | The setup page's address while the Vita serves it, or `null`. |
| `setup.files`, `setup.config` | `ok`, `missing` or `unknown`. `files` is `ok` when both files are in `ur0:tai`. `config` is `ok` when the taiHEN config loads each under its own heading. |
| `users` | What keeps the service running: `companion`, `setup`, and `ftp:<title id>` or `app:<title id>`. |

`GET /node` stays for VitDirStat 1.0.0. Its `tailnet` is `"up"` exactly when
`tailnet.state` is `up`.

## Sign in and out

| Request | Answer |
| --- | --- |
| `POST /login` | `202`, and `state` becomes `signing_in`. Asking again during a sign-in keeps the same link. `200` if the Vita is signed in already. |
| `DELETE /login` | `200`. Drops the link and goes back to `signed_out`. Send it when the user leaves the QR screen. |
| `POST /logout` | `200` once Tailscale has ended the sign-in. It turns sharing off and removes every forward. `409` if the tailnet isn't up, because Tailscale has to hear about it, and then nothing changes. |

Rules:

- The service never asks Tailscale for a link by itself. A new Vita stays
  `signed_out` until `POST /login`.
- The link is never in the log, in a file or on the setup page. Upstream
  writes it to the log today.
- Without `ux0:/data/tailscale-vita/config.toml` the service uses built-in
  settings and writes no file there. The keys still go in
  `ux0:/data/tailscale-vita`, so the demo and Tailnet MCP stay one device.
- An older config may hold an auth key. The service uses it as before, but
  `POST /logout` leaves a `signed-out` marker, and while that exists the
  service ignores the key. Without the marker the key would sign the Vita in
  again at the next start. `POST /login` removes it once the sign-in succeeds.
- If Tailscale refuses the key, the state becomes `signed_out`, not a retry
  loop.

## VitaCompanion sharing

```
PUT /companion
{"shared":true}
```

`200` with the new `companion` object. It opens or closes ports 1337 and 1338
on the tailnet together, and the choice is saved before the answer, so it
survives a restart of the service and of the Vita. After a Vita restart the
ports open once an app has started the service.

- Turning it on gives `409` while VitaCompanion isn't running.
- Turning it off closes open connections at once.
- The client shows the confirmation. The API doesn't ask twice.
- The choice is one file, `ux0:data/tailnet-listener/sharing`, with `on` or
  `off`. If it is missing, sharing is on only when an existing `config.toml`
  already forwards both ports. A new `config.toml` has no `[[forward]]`, sets
  `capture_port = 0`, and comes with a `no-capture` file.
- `[[forward]]` entries for other ports keep working and count as `companion`
  in `users`.

## VitaCompanion setup

The service serves the setup page, so it works the same from both apps.

| Request | Answer |
| --- | --- |
| `POST /setup` | `200` with the `setup` object, including `url`. Starts the page. The step becomes `guide`, or `done` if VitaCompanion runs already. Safe to repeat. `409` without Wi-Fi. |
| `POST /setup/restart` | `200` once `restarting` is on the card. The app then restarts the Vita itself. `409` with `{"missing":["files"]}` or `["config"]` when a check says `missing`. `unknown` doesn't block it. |
| `DELETE /setup` | `200`. Clears the step. The page stays up for 10 more minutes if sharing is on, and otherwise stops at once. |

The progress is one word in `ux0:data/tailnet-listener/setup`. Only the
service writes it. A client may check at launch whether the file exists, and
starts the service only if it does.

| Step at launch | VitaCompanion | What the app shows |
| --- | --- | --- |
| `guide` | not running | The setup QR code again. The user went to VitaShell to copy the files. |
| `restarting` | not running after 10 s of checks | "VitaCompanion isn't running", with the failed check as the reason, and "Open setup". |
| any | running | The service sets `done`, and the app asks whether to share. |
| `done` | sharing is on | Nothing. The service clears the file. |

After "Share", send `PUT /companion`, show the code for "Connect a computer",
and send `DELETE /setup` when it closes. After "Cancel", send `DELETE /setup`.

The service reads `ur0:tai` and the taiHEN config for the two checks and never
writes there. taiHEN reads `ux0:tai/config.txt` before `ur0:tai/config.txt`,
so the check does too.

### The page

- It runs for the whole setup, not only while its code is on screen, because
  opening VitaShell closes VitDirStat. It also stops after an hour without a
  request.
- It uses port 8080, or the next free port up to 8089. Always use `url`.
- It is one HTML file with its styles and script inside, so an open tab keeps
  every instruction when the Vita is off. The tab asks the Vita for its state
  every 3 s and picks up again by itself. If the Vita came back with another
  address, the user scans the code again.
- It answers `GET /` and `GET /state.json` on the Wi-Fi address only, not on
  the tailnet, and refuses any `Host` other than its own address. Nothing
  sent to it changes anything.
- `state.json` has the Wi-Fi address, the tailnet name, the two checks,
  whether VitaCompanion runs and whether it is shared. It never has the token,
  a key, the sign-in link or the account name.

## Who keeps the service running

The service runs while `users` has an entry, and ends 60 s after the last one
is gone. It removes `keepalive` first, so the watchdog leaves it off.

| User | Starts | Ends |
| --- | --- | --- |
| `companion` | sharing turned on | sharing turned off |
| `setup` | `POST /setup` | the page stops |
| `ftp:<title id>` | `POST /forward` with `"app":"<title id>"` | `DELETE /forward`, or the app is no longer running |
| `app:<title id>` | `POST /app` with `{"app":"<title id>"}` | `DELETE /app?app=<title id>`, or the app is no longer running |

The service checks every 5 s whether each named app still runs. This also
frees a forward whose app was closed from the home screen. A forward without
`app`, as VitDirStat 1.0.0 sends it, lasts as it does today. An app that is
only suspended still counts as running.

Tailnet MCP sends `POST /app` while its screen is open.

`POST /stop` ends the service at once, whoever uses it, and answers with the
`users` it cut off. The sharing choice stays saved. Only these may send it:

- Tailnet MCP's Stop row, after its question.
- VitDirStat before USB mode, an update or a removal. After USB mode or an
  update it starts the service again if `companion.shared` was `true`.

Ending an FTP session is `DELETE /forward` and never `POST /stop`.

## Start the service without opening Tailnet MCP

All files are in `ux0:data/tailnet-listener/`. These names and their order are
part of the API version. Tailnet MCP follows the same steps.

1. Call `GET /state`. If it answers, the service runs already.
2. Read the size of `open-attempts`. At 3 bytes or more, delete it, stop here
   and show "Tailnet MCP didn't start". Otherwise append one byte. This is the
   guard against a start that restarts the Vita.
3. Delete `stop`, `start-now` and `shell-ready`.
4. Copy `ux0:app/TVIT00013/tailnet_shell.suprx` to
   `ux0:data/tailnet-listener/tailnet_shell.suprx`, and load the copy into
   SceShell with `taiLoadStartModuleForPid`. A second load in one boot refuses
   itself and is harmless.
5. Read `shell-ready`. It holds the module's version, `2`. If the file is
   empty, an older module is still loaded, so ask the user to restart the
   Vita. If it is missing, the start failed.
6. Create `keepalive`, then `start-now`.
7. Wait up to 30 s for a new token file and a `200` from `GET /state`.
8. Send `POST /app`, `POST /setup` or `POST /forward` within 60 s.

Stay open until step 7 is done. On 2026-11-24 the Vita rebooted three times
when the service came up while the app that started it was closing.

The service deletes `open-attempts` after a minute, and also when it ends on
purpose, so short visits don't count as failures.

## Changes this needs in the daemon

- **Upstream crate.** `run_supervised` hands over its snapshot only after the
  sign-in. It has to do so before, and also accept the sign-in and cancel
  signals then. That means a fourth patched crate in `vendor/`, `tailscale-vita`
  itself, or a change upstream.
- **Watchdog.** Today it waits for TVIT00013 to close before it starts the
  service. Version 2 starts it while the screen is open.
- **Kernel helper.** The launcher loads it only when its own open loaded the
  SceShell module. If VitDirStat loaded that module first, an existing install
  has no screenshots until the next boot. The launcher should go by
  `capture2-ready` instead, which the module clears once per boot.
- **Launcher.** It gets a screen, and it has a 4 MiB budget today, which lets it
  open beside a game. The screen has to fit that, or the budget has to grow.
- **MCP server.** The default addresses in
  `vitacompanion-slim/tools/mcp-server.ts` go, and without
  `VITA_TAILNET_HOST` it uses the local network only.
