# tailscale-vita patches

The source is `crates/tailscale-vita` from `koalabuttz/tailscale-vita` at rev
`88a992c` (MIT). `tailnet/Cargo.toml` swaps it in for the git copy with
`[patch."https://github.com/koalabuttz/tailscale-vita"]`.

Changes from upstream:

1. **The app drives the sign-in** (`src/runtime.rs`, `src/error.rs`,
   `src/lib.rs`). Upstream's `run_supervised` hands over the snapshot and the
   control handle only after the sign-in, so an app couldn't show the link.
   `run_supervised_with` and `Runtime::up_with` take a `SignIn`:
   - `on_start` gets both before control is contacted.
   - `may_link = false` gives `RuntimeError::NeedsSignIn` where upstream would
     ask control for a new link. It turns off after the first sign-in.
   - `failures` counts attempts in a row that didn't reach control.
   - `should_stop` during a sign-in gives `RuntimeError::SignInCancelled`
     instead of building the data plane for a parked runtime.

   `run_supervised` and `Runtime::up` behave as upstream's do.
2. **A sign-out that reports its result** (`src/runtime.rs`).
   `ControlSignal::LogoutAndExit` sets a `LogoutResult`, and on success ends
   the event loop with `LoopExit::LoggedOut`. Upstream's `Logout` says
   nothing to the caller and keeps the runtime in memory.
3. **No sign-in link in the log** (`src/runtime.rs`).
4. **Manifest.** Workspace inheritance is replaced with upstream's workspace
   values.

To refresh: copy `crates/tailscale-vita/src` from the new upstream rev,
re-apply changes 1 to 3, and update the versions in `Cargo.toml`.
