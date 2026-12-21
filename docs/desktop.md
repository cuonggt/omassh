# Omassh Desktop

The desktop app is a native Rust and GPUI workspace with a simulated terminal.
The **Demo** label means every host, session and response comes from sample
data. It does not invoke a shell, connect to a host, read your SSH config or
open the Go client's database. Do not paste secrets. Typed commands stay in
the window's in-memory history until the session ends or you quit.

## Run it

From the repository root, with stable Rust and a native development toolchain
(the initial build used Rust 1.100.1 on Apple Silicon):

```sh
cargo run --locked -p omassh-app
```

On macOS use Xcode with its command line tools. For a local app bundle, install
librsvg for `rsvg-convert`, then run `./hack/desktop-macos.sh`. The script
prints the path of the ad hoc signed app and leaves installation to you.
This build has been exercised on Apple Silicon. Linux and Windows still need
native verification.

## Try the workspace

1. Open **Find host or tag**, type `redis`, then press Shift+Enter. A new
   worker terminal opens to the right of web-01. Drag the divider to resize.
2. Type `help`, press Enter and try `jobs`. The sample interpreter supports
   a small command list and history. It cannot execute arbitrary input.
3. Close that pane. Select its numbered row under **Sessions** to see it again.
   Closing a tab detaches all its panes. The command `exit` ends only the
   focused mock session. Quitting the app clears every demo session.
4. Click a group to fold or expand it. Select a host to focus an existing
   session or create one. The **+** button always creates a new session.
   Search accepts fragments of names, addresses, groups, tags and usernames.
5. Drag the right edge of the sidebar. Use the gear to change theme, terminal
   text size and address visibility. When a split cannot fit in the window,
   Omassh shows the focused pane until there is room again.

| Action | macOS | Linux and Windows |
|---|---|---|
| Find host | Cmd+K | Ctrl+Shift+K |
| New session | Cmd+T | Ctrl+Shift+T |
| Command palette | Cmd+Shift+P | Ctrl+Shift+P |
| Toggle sidebar | Cmd+B | Ctrl+Shift+B |
| Settings | Cmd+, | Ctrl+, |
| Switch tab | Cmd+1…9 | Ctrl+1…9 |
| Next or previous tab | Ctrl+Tab or Ctrl+Shift+Tab | Ctrl+Tab or Ctrl+Shift+Tab |
| Split current host right | Cmd+D | Ctrl+Shift+D |
| Split current host below | Cmd+Shift+D | Ctrl+Shift+E |
| Focus next or previous pane | Option+Right or Left | Alt+Right or Left |
| Zoom or restore pane | Cmd+Shift+Enter | Ctrl+Shift+Enter |
| Detach pane | Cmd+W | Ctrl+Shift+W |
| Clear terminal | Ctrl+L | Ctrl+L |

In a picker use the arrow keys and Enter. In a host picker Shift+Enter splits
right and Alt+Enter splits down (Option on macOS). Escape dismisses a picker
or restores a zoomed pane. In the demo terminal Up and Down recall commands.
The input line supports appending text, paste, Backspace and Ctrl+U to clear.

## Preferences and tests

The app saves appearance, font size, address visibility, sidebar visibility and
width in `omassh-desktop/settings.json` under the operating system's config
directory. On macOS this is below `~/Library/Application Support`.
Set `OMASSH_APP_HOME` to a scratch directory to isolate preferences.
An unreadable file is left intact and the footer reports temporary settings.

```sh
cargo fmt --all --check
cargo test --workspace --locked
cargo clippy --workspace --all-targets --all-features --locked -- -D warnings
```

GPUI window tests exercise real input dispatch against sample data.
To capture a native frame on macOS, use a test build. The window exits
after saving. Omit `OMASSH_SCENE` for the default session, or use
`split`, `commands` or `settings`.

```sh
OMASSH_APP_HOME="$(mktemp -d)" OMASSH_SCENE=split OMASSH_CAPTURE=/tmp/omassh-split.png \
  cargo run --locked -p omassh-app --features capture
```

The layout takes inspiration from [Herdr](https://herdr.dev/). The code
keeps pane layout and session identity in `workspace.rs`, sample data and
responses in `mock.rs`, input in `input.rs`, and rendering and preferences
in `ui.rs` and `theme.rs`. Real terminal emulation, persistent background
processes and SSH integration belong to later milestones.
