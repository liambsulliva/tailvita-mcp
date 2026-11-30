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
