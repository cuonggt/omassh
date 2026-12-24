# CLAUDE.md

This file provides guidance to Claude Code (claude.ai/code) when working with code in this repository.

Omassh is a native desktop SSH workspace (Rust + GPUI) that drives the real
OpenSSH binary rather than reimplementing SSH. `README.md` is the user-facing
front door, and `docs/desktop.md` is the reference for everything a user can
see. Read the relevant section before changing visible behaviour, and change
the section with the behaviour.

It was a terminal program in Go through v0.23.0. None of that is here; read it
at that tag.

## Commands

```bash
./hack/desktop-deps.sh             # once: Zig and Ghostty into .tools/
OMASSH_APP_HOME="$(mktemp -d)" cargo run --locked -p omassh-app   # a scratch profile
cargo run --locked -p omassh-app   # the real one
./hack/desktop-macos.sh            # an ad hoc signed Omassh.app (needs librsvg)
```

`docs/desktop.md#packages` has the scripts that build the downloads.

Manual verification should always set `OMASSH_APP_HOME`. The default profile
is the user's real host list, and opening it can attach to shells they have
running. It does not isolate the keychain: a password saved from a scratch
profile lands in the real one.

```bash
cargo test --workspace --locked
cargo test --locked -p omassh-app picking_a_host_by_tag   # one test
cargo fmt --all --check
cargo clippy --workspace --all-targets --all-features --locked -- -D warnings
```

### What the tests need from the machine

- **Nothing, for the plain run.** Under `cfg!(test)` the app starts from the
  sample data in `mock.rs` and hands every ssh an isolated config, so a test
  cannot read its runner's hosts or `~/.ssh/config`. Keep it that way.
- **The tests that open real connections are `#[ignore]`d**, because they need
  OpenSSH, a PTY or loopback sockets. `docs/desktop.md#tests` has the
  command for each. Run the ones covering what you touched: a plain run skips
  them, and passes without having logged in anywhere.
- **Time.** What starts a real program gets twenty seconds for it. That runs
  out only when something hangs, while six were too few for a machine that had
  just finished building.
- **No Docker and no external hosts.** Anything needing a server starts one
  from `omassh-loopback` inside the test, with a login made for that one run.
- **CI runs all of it on every push**, on Linux, macOS and Windows, with the
  `#[ignore]`d tests included: `.github/workflows/test.yml`, which also lists
  the packages Linux needs. The Rust version is pinned there, so a new
  release's lints arrive when that line changes.
- **On Windows, Git for Windows in its default folder.** `omassh-loopback`
  borrows its shell and SFTP server, because Windows has neither. The client
  under test stays the one that comes with Windows.

### A release

1. Set the version in `crates/omassh-app/Cargo.toml` and run `cargo check`,
   which updates `Cargo.lock`. The terminal client got as far as 0.23.0.
2. Push the tag `<version>`, without a "v". Go takes a `v0.24.0` for a newer
   terminal client, so `go install github.com/cuonggt/omassh/cmd/omassh@latest`
   would fail, and for good, because its servers never forget a version.
   `release.yml` builds the Linux and Windows downloads, installs them on clean
   systems and leaves a draft release.
3. Add the macOS download, on the Mac that has the certificate:

   ```bash
   OMASSH_SIGN="Developer ID Application: ..." OMASSH_NOTARY=omassh ./hack/desktop-macos.sh --release
   gh release upload <version> target/download/*.dmg
   ```

   `xcrun notarytool store-credentials omassh` sets up the second name, once.
   macOS refuses to open a download that Apple has not notarized.
4. Put the notes into the draft, read it, and publish it:

   ```bash
   gh release edit <version> --draft --notes-file notes.md
   gh release edit <version> --draft=false
   ```

   Write each paragraph on one line. GitHub keeps every line break in there.

## Architecture

Six crates: `omassh-app` is the GPUI app, `omassh-core` the catalog and its
SQLite file, `omassh-terminal` the terminal view and the process that holds a
session, and `ghostty-sys` the bindings to libghostty-vt. The end of
`docs/desktop.md#tests` says which module does what. The fifth,
`omassh-loopback`, is the SSH server the tests log in to. Keep it a
dev-dependency: the app must never ship a second implementation of SSH. The
sixth, `xim-ctext`, is not ours to grow: it replaces a decoder that GPUI's X11
input crashed on.

**`connect.rs` is the chokepoint.** Every connection to a saved host —
interactive, external terminal, tunnel, SFTP, snippet run, port check — starts
from the argv its `build` makes, so connection behaviour cannot drift between
paths. A new way to connect goes through it. Nothing connects until the user
acts on a review.

**An imported host is only a name.** Its address is the name `~/.ssh/config`
gives it, so ssh itself applies the block written under that name. Copying the
`HostName` in instead would lose everything else there, from a `ProxyCommand`
to the key. `ssh_config.rs` works out where a name leads for the list to show.
It must never decide a connection.

**Each session and tunnel is its own process.** `omassh-terminal`'s `holder`
starts a headless copy of the app that owns one PTY, or one forwarding ssh,
and outlives the window. `main` hands over to it before GPUI starts. Its
directory name hashes the profile path, so a copied layout cannot adopt
another profile's shells. A holder left running can be older than the code you
are editing, and `VERSION` in that module is the handshake between the two.
An update replaces the file they all run from while they run. So a window has
to ask `program()` where that file is, and the Windows installer renames it
rather than waiting for them to end.

**A Windows console has to be answered and closed.** It asks where the cursor
is before it lets a program write anything, so whoever reads a `Pty` must send
back what `take_replies` returns. It also outlives its program, and only
closing it ends the output, which `Pty` does itself. `Pty` presses Shift in it
once as well, because the ssh that comes with Windows can hang after a login
when no input is waiting. Local sockets differ too: a process that exits
without shutting its connection down takes back whatever the other side had
not read yet.

**On Linux the desktop decides what is there.** The window asks to draw its own
frame, and `Frame` in `frame.rs` says what it was left with: nothing, or the
shadow on its free sides and the buttons this desktop wants. `Shell::render`
takes the shadow off once, so nothing inside has to know about it. Never name a
font either. `omassh_terminal::mono` and `sans` know which ones are installed,
and GPUI panics or draws a proportional terminal without them.

**A catalog is saved whole.** `Store::save` validates the complete graph and
commits it in one transaction, refusing if another window saved first. The UI
publishes a change only after that commit.

**Inheritance lives in `Catalog::resolve`, not in the UI.** It fills a host's
empty settings from the nearest credential or group and records where each one
came from. The editors only display what it says.

**A catalog can hold what no code here writes any more.** Earlier builds
imported the terminal client's database. That left an `imported` table, which
nothing reads now, but those builds refuse a catalog without it, so never drop
it. It also left `Reference::Legacy`, a password in that client's own keychain
item: read it, never overwrite or delete it.

## Conventions

- **Comments say why**, in a line or two, and usually name what would go wrong
  otherwise.
- **Test names are sentences about behaviour** —
  `closing_an_earlier_tab_preserves_focus_and_empty_workspaces_can_reopen`.
- **Commit subjects are one line, imperative, in the user's terms** — "Peek at
  SSH activity and return to the original workspace pane". No
  conventional-commit prefixes; the log has none.
- **User-facing text never leaks implementation.** No type names, no raw errno,
  no bare exit codes. An error says what to do about it — "Unlock the system
  keychain and try saving again."
- **Nothing secret is stored.** A host names a key *path*, a password lives in
  the keychain, and neither the catalog nor `workspace.json` may hold a
  password, key material or terminal output.
