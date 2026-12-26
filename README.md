# Omassh

A native desktop workspace for SSH, running on top of real OpenSSH.

Keep your hosts in groups that share a user, a key and a jump host. Open them
in tabs and split panes, browse files beside a shell, keep tunnels up after
you quit, and run a script across a whole group — all through the `ssh`
already on your machine.

## Why Omassh

**It runs the real OpenSSH.** Every connection is your own `ssh`, so
`~/.ssh/config`, host key checks and the agent apply as usual. There is no
second SSH implementation to disagree with the first.

**It keeps no secrets in its own files.** A host names a key by its path,
OpenSSH asks for the passphrase itself, and a saved password lives in the
operating system's keychain.

**What you start keeps running.** Every session and tunnel has a background
process of its own, so quitting detaches rather than disconnects. Open Omassh
again and the shell is where you left it, and the tunnel is still up.

## Install

Download the file for your system from the
[latest release](https://github.com/cuonggt/omassh/releases/latest).

| System | File |
|---|---|
| macOS 13 or newer | `.dmg`, for Apple silicon and Intel |
| Windows 11 | `.exe` |
| Ubuntu 22.04 or newer, Debian 12 or newer | `.deb` |
| Fedora, openSUSE | `.rpm` |
| Other Linux systems | `.tar.gz` |

[The guide](docs/desktop.md#install) has the steps for each, and says how to
update or remove Omassh. What each system does differently is under
[On macOS](docs/desktop.md#on-macos), [On Linux](docs/desktop.md#on-linux) and
[On Windows](docs/desktop.md#on-windows).

A new installation starts empty. Create a host, or import the ones your
`~/.ssh/config` names.

## What it does

- **[Import your SSH config](docs/desktop.md#import-from-your-ssh-config).**
  Pick from the hosts it names. OpenSSH goes on reading their logins, keys and
  routes from that file.
- **[Connect](docs/desktop.md#connect-with-openssh)** after reviewing the
  destination, key and jump route, in a pane or an external terminal.
  [Check the port](docs/desktop.md#check-a-port) first if you like, and find
  past launches in [connection history](docs/desktop.md#connection-history).
- **[Pick up where you left off](docs/desktop.md#resume-your-workspace).**
  Quit and reopen to the same shells, tabs and splits, and keep a
  [space](docs/desktop.md#saved-spaces) for each project.
- **[Files](docs/desktop.md#files-and-transfers).** Browse both sides and
  queue SFTP transfers beside the terminal.
- **[Tunnels](docs/desktop.md#ssh-tunnels).** Local, remote and dynamic
  forwards that outlive the window, say why they failed, and show when the
  route has changed underneath them.
- **[Snippets](docs/desktop.md#snippets).** Paste a script into a terminal, run
  it at every login, or review it and run it on several hosts at once.
- **[Activity](docs/desktop.md#activity).** See what needs attention, peek at
  its output, and return to the same pane.
- **[Find in terminal](docs/desktop.md#find-in-terminal)** through the whole
  scrollback.
- **[Keys](docs/desktop.md#private-keys) and
  [credentials](docs/desktop.md#credentials-and-deletion).** Choose or generate
  a key, and share one login across many hosts.
- **[Themes and shortcuts](docs/desktop.md#themes-and-shortcuts).** Both are
  files that reload as you edit them. On Linux, Omassh can follow Omarchy's
  colors.

Cmd+K finds a host or a session and Cmd+Shift+P lists every command, or
Ctrl+Shift+K and Ctrl+Shift+P on Linux and Windows.
[Every shortcut](docs/desktop.md#navigate-the-workspace) is in the guide.

## Coming from the terminal client

Omassh was a terminal program through
[v0.23.0](https://github.com/cuonggt/omassh/releases/tag/v0.23.0), the last
release of that client. Homebrew and `go install` still install it, and
[its guide](https://github.com/cuonggt/omassh/tree/v0.23.0/docs) is kept with
that version.

The desktop app keeps its own list of hosts and does not read that client's
database. To bring hosts over, run `omassh export-ssh-config` there and import
your SSH config here. Keep what the command wrote, because the app saves only
the names and OpenSSH looks up the rest in that file. Groups, tunnels, snippets
and saved passwords stay behind, and so does any host whose name has a space
in it.

## Build from source

From the repository root, in Git Bash if you are on Windows:

```sh
./hack/desktop-deps.sh             # once: fetches Zig and Ghostty into .tools/
cargo run --locked -p omassh-app
cargo test --workspace --locked
```

You need stable Rust, a native toolchain with libclang, Git, curl and
OpenSSH. [Build from source](docs/desktop.md#build-from-source) has the details
and the packages for Linux. [Tests](docs/desktop.md#tests) covers the opt-in
suites, which need no external host, and how the code is laid out.

## License

[MIT](LICENSE) © Cuong Giang
