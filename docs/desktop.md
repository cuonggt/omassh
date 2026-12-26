# Omassh Desktop

The native GPUI workspace opens your saved connections. A new installation
starts empty, so create a host or [import your SSH
config](#import-from-your-ssh-config) to begin. Omassh checks the local
OpenSSH client and agent at launch. You decide when to connect.

## Install

Download the file for your system from the
[latest release](https://github.com/cuonggt/omassh/releases/latest). Among the
Linux files, `amd64` and `x86_64` are for Intel and AMD processors, `arm64` and
`aarch64` for ARM.

- **macOS 13 or newer.** Open the disk image and drag Omassh to Applications.
- **Windows 11.** Run the installer. It installs for you alone, so it needs no
  administrator. Nobody has signed it, which makes Windows say **Windows
  protected your PC**. Choose **More info**, then **Run anyway**.
- **Ubuntu 22.04, Debian 12 and newer.**
  `sudo apt install ./omassh_*.deb`
- **Fedora.** `sudo dnf install ./omassh-*.rpm`
- **openSUSE.** `sudo zypper install --allow-unsigned-rpm ./omassh-*.rpm`
- **Other Linux systems.** Install OpenSSH, fontconfig, `libxkbcommon-x11` and
  [a Vulkan driver](#on-linux). Then unpack the archive:
  `sudo tar -xzf omassh-*.tar.gz --strip-components=1 -C /usr/local`

**To update, install the newer one the same way.** Your sessions and tunnels
keep running. On macOS quit Omassh first, because Finder does not replace an
app that is open. Elsewhere the window can stay open too, and you get the new
version when you quit and open it again. Settings shows which one that is.
Should a session ever turn out to have been started by a version this one
cannot show, it says **Other version** and offers to end it, so nothing is
left running that you cannot reach.

**Removing Omassh keeps your hosts.** They stay in the [config
folder](#local-data-and-recovery). On Windows end your sessions and tunnels
first, or the uninstaller asks you to.

Omassh has been exercised on Macs with Apple silicon and Intel, on Windows 11
and on several Linux desktops. On macOS that was version 15 and newer.

## Build from source

Use stable Rust, a native development toolchain with libclang, Git, curl
and OpenSSH. From the repository root, fetch Zig 0.16.0 and Ghostty at
`291fd05` once, then run the app. The fetch script checks the compiler
archive and keeps both dependencies under `.tools/`. Zig downloads build
dependencies on the first build.

```sh
./hack/desktop-deps.sh
cargo run --locked -p omassh-app
```

On macOS use Xcode with its command line tools. For a local app bundle, install
librsvg for `rsvg-convert`, then run `./hack/desktop-macos.sh`. The script
prints the path of the ad hoc signed app and leaves installation to you.

On Linux install these packages first. [rustup](https://rustup.rs) brings a
Rust that is recent enough.

| Distribution | Packages |
|---|---|
| Ubuntu, Debian | `build-essential curl git libclang-dev libfontconfig-dev libxkbcommon-x11-dev openssh-client pkg-config xz-utils` |
| Fedora | `clang-devel curl fontconfig-devel gcc gcc-c++ git libxkbcommon-x11-devel openssh-clients tar xz` |
| Arch | `base-devel clang curl fontconfig git libxkbcommon-x11 openssh` |

[On Linux](#on-linux) lists what your desktop adds to it.

On Windows use Visual Studio or its Build Tools with **Desktop development
with C++**, and install LLVM for libclang. Run both commands in Git Bash,
which comes with Git for Windows. A program built this way only starts on the
machine that built it. For one to take elsewhere, build with `--release`.
[On Windows](#on-windows) lists what works differently there.

## Packages

One script for each system builds the release version and puts what people
would download into `target/download/`.

| Run | To get | It also needs |
|---|---|---|
| `./hack/desktop-macos.sh --release` | A disk image for Apple silicon and Intel, macOS 13 or newer | librsvg and the Rust targets `aarch64-apple-darwin` and `x86_64-apple-darwin` |
| `./hack/desktop-windows.sh` | An installer for Windows 11 | Python and Inno Setup 6 |
| `./hack/desktop-linux.sh` | `.deb`, `.rpm` and `.tar.gz` for the processor it runs on | `dpkg-dev`, `rpm`, `librsvg2-bin` and Python |

Linux packages do not run on systems older than the one that built them.
Build them on Ubuntu 22.04 to reach that, Debian 12 and everything newer.

## Local data and recovery

`catalog.sqlite3` lives next to `settings.json` in the desktop config folder.
On macOS that is `~/Library/Application Support/omassh-desktop`, on Linux
`~/.config/omassh-desktop` and on Windows `%APPDATA%\omassh-desktop`. Back it
up with the app closed. It contains connection details, tunnel rules, snippet
bodies, key paths and references to passwords. Scripts are stored in plain
text. Treat the file as private. A backup does not include key files or
passwords. If the database cannot be read or belongs to a newer version,
Omassh leaves it alone. Restore a known good copy or update the app.

**Omassh keeps the last three catalogs for you**, as `catalog.sqlite3.1`,
`.2` and `.3` in the same folder, newest first. Each is taken when Omassh
opens, before anything that session does, and only once the catalog it found
read correctly, so a newer version always leaves the older one's catalog
behind untouched. To go back, close Omassh, rename `catalog.sqlite3` out of
the way and rename a copy to that name. The copies hold everything the
catalog holds, so keep them just as private.

A failed save keeps the draft open. If another window saved first, reopen
Omassh to load its changes. To try a scratch profile, set `OMASSH_APP_HOME`.
It does not create a separate OS keychain.

## Import from your SSH config

Choose **Import from SSH config** on the start page or in the command
palette. Omassh lists the names on every `Host` line in `~/.ssh/config`, with
the login, address and jump route written for each. It follows `Include` too.
Reading the file connects nowhere and runs none of its commands.

1. New hosts start ticked. Type to filter. Space toggles a host and
   Cmd/Ctrl+A toggles every match. Press Enter to continue.
2. Pick a group, type a name to create one, or keep **No group**. Press
   Enter to save.

**Omassh saves only the name**, as both the host's name and its address.
OpenSSH looks up the rest in your config each time you connect. Edit the file
and the change applies without importing again. The host editor shows no
username, port or key for such a host, and search cannot find it by the
address behind the name. As for any host, Omassh leaves out [agent forwarding,
connection sharing and configured port forwards](#connect-with-openssh).

A group can set a username, a private key or a jump host. Those win over your
config for every host in it. The group list shows them before you save.

| Beside a name | What it means |
|---|---|
| Already added | A saved host uses this name as its address. |
| Name in use | Another host has this name, ignoring case. Rename the saved one first to import this. |
| Unsupported name | Omassh connects to names made of letters, digits, dots, hyphens and underscores. |
| Git service | Nobody opens a shell there, so it starts unticked. |
| Same address as … | You probably have this machine under another name. It starts unticked. |

Patterns such as `*.example.com` hold settings rather than name a machine, so
they are not listed. Neither is a name from a file included below a `Host`
line, which OpenSSH reads for that one host. The list ignores a `Match` that
depends on the moment you connect, such as `exec` or `user`. OpenSSH still
applies it.

A scratch profile imports from `$OMASSH_APP_HOME/.ssh/config`. OpenSSH itself
always reads the one in your home folder.

## Connect with OpenSSH

1. Use **New host** to enter a name, address and optional port for a server
   you control. Set a username and private key path or choose a credential.
   For a name in your SSH config, enter that name as the address or
   [import it](#import-from-your-ssh-config). Leave fields blank to use
   OpenSSH defaults. Save the host.
2. Click **SSH** in the title bar or press **Cmd+Shift+O** on macOS.
   Search for the host and press Enter to review it. Shift+Enter requests
   a right split and Option+Enter requests a lower split. Selecting a
   host in the sidebar focuses a running session or opens the review.
3. Check the destination, identity, jump route and executable. **Connect**
   on the review opens a real network connection, including for sample
   addresses. OpenSSH applies your SSH configuration and normal host key
   checks. Verify a new host fingerprint independently before accepting it.
   For manual login, enter passwords and key passphrases at the OpenSSH
   prompt. For a saved password, see [credentials](#credentials-and-deletion).
4. Look for **SSH** in the pane and **OpenSSH** in the footer. Try `tty`
   and `stty size`. Resize the sidebar or split the pane and run
   `stty size` again. A split of an SSH pane asks you to review a new
   connection. Editing a host leaves running sessions unchanged.
5. Close a pane or tab to detach it. Click its row under **Sessions** to
   resume the same shell. To disconnect, type `exit` at the remote shell
   or choose **End SSH session** and confirm. After remote exit, inspect
   the last output, review a new connection in that pane or close the ended session.
   **Quitting Omassh keeps live SSH sessions running**, including detached ones.

The review uses the effective username, key and jump route from the host
and its groups. A resolved key path takes precedence. OpenSSH handles
agent authentication and interactive password prompts. The app starts a
separate client without agent forwarding, connection sharing or configured
port forwards.

A saved jump host signs in with its own username, port and private key, the
way it does when you open it. The review shows that key as **Jump key**. For a
jump host without a saved key, configure one in OpenSSH or load it into your
agent. Passwords saved for a jump host are not used yet, so type them at the
prompt.

The terminal supports scrollback, full-screen programs, terminal mouse
reporting and composed text. Hold Shift to select text in a mouse-aware
program. Copy sends only your selection to the clipboard. Remote OSC 52
clipboard requests are disabled. Paste respects bracketed paste mode and is
limited to 1 MiB. On Linux the middle button pastes whatever was selected
last, here or in another program. Ctrl+C, Ctrl+L, arrows and Escape go to the
program. Use the zoom shortcut again to restore a zoomed SSH pane.

### Check a port

Press **P** or choose **Check port** in a connection review. Omassh checks
only that destination. It reads the effective host, port and proxy settings
with the selected client’s `ssh -G`. Your usual OpenSSH configuration applies,
including any local commands in `Match exec` rules.

A direct check opens and closes a TCP connection. The elapsed time measures
the TCP connection after name lookup. An open port says nothing about login
permissions. For one jump host, Omassh requests a noninteractive `ssh -W`
forward through the jump and waits for the destination’s SSH greeting.
This requires a trusted jump host and its saved key, or a working agent or key
in OpenSSH configuration. The probe uses strict host key checks and disables
host key updates. It never sends a saved password or signs in to the destination.

A refused connection is shown separately from **Unknown**. The latter can
mean a three-second timeout, failed jump login, custom proxy command or
multiple jump hosts. Omassh never retries a jump route by dialing the
destination directly. Closing the review cancels the check.

### External terminal

Choose **External** in a new connection review to start a separate login
using the same OpenSSH executable, destination and options. Sign in at
the terminal’s own prompt. The desktop password helper and persistent
session holder stay out of this login. The terminal owns the session and
its scrollback. It will not appear in the restored workspace.

On macOS the first launch may ask for permission to control Terminal.
Allow it in System Settings → Privacy & Security → Automation. On Linux it is
the terminal named in `$TERMINAL`, then the desktop's own choice through
`xdg-terminal-exec` or `x-terminal-emulator`, then the first one installed of
GNOME Terminal, Ptyxis, Console, Konsole, Xfce Terminal, Ghostty, kitty,
Alacritty, foot, WezTerm and xterm. Windows opens the SSH executable in your
default terminal.

### Connection history

Click the clock in the title bar or choose **Connection history** in
the command palette. Search by current or previous host name, destination,
terminal or local time. Enter opens the **current** host settings for
review. Press Enter again to connect.

The desktop catalog keeps the latest 250 launches, including reconnects
and external handoffs. An entry records the host ID, name, destination,
time and terminal type. An SSH prompt or failed login may follow a launch.
Port checks, switching panes and restoring sessions add no entries.
Deleting a host removes its launches. **Clear history** asks for confirmation
and leaves saved hosts, active sessions and scrollback intact.

## Local terminal

Choose **Local terminal** in the command palette for a shell on this computer,
in a tab of its own. Nothing connects, so there is no host to pick, no review
and no entry in connection history. The pane is labelled **Local** and shows
the shell it runs beside that. A running shell is marked **Shell**, where a
session over SSH is marked **SSH**.

Omassh starts the shell your system says you chose: `SHELL` on macOS and
Linux, `COMSPEC` on Windows. Only an absolute path is run, and `/bin/sh`
stands in when there is no absolute one. A shell named `zsh`, `bash`, `fish`,
`ksh`, `csh` or `tcsh` is started as a login shell, so the PATH you see in
your own terminal is the PATH you get here. Started from the Dock or an
application menu, Omassh would otherwise have only the short one the desktop
gives it.

The pane behaves like any other. Split it and you get a second shell rather
than a review. It keeps running when you close the window and comes back when
you reopen the profile, because it has a background process of its own, as an
[SSH session does](#resume-your-workspace). **End local shell** stops it and
asks first, since a program may still be running in it. A shell that exits
says so in its pane and offers to close it.

**Local terminal** has no shortcut until you give it one. Open **Shortcuts**
in Settings and assign a key to `terminal.local`.

While a local shell is open, Omassh writes a newer `workspace.json`. An
earlier version keeps that file but cannot read it and starts with an empty
workspace, so end local shells first if you mean to go back a version and
want your layout.

## SSH tunnels

Open **SSH tunnels** with Cmd/Ctrl+Shift+J or the route icon beside **SSH**.
Press Cmd/Ctrl+N to create a rule. You can also press Cmd/Ctrl+J while
reviewing a new SSH connection to start a draft for that host.

1. Select a saved host. Use the left and right arrows to choose the direction.
2. Enter a port such as `15432` to listen on `127.0.0.1:15432`. To specify a
   bind address, use an IP or `localhost` with a port. Bracket IPv6 addresses
   as in `[::1]:15432`. A non-loopback address can expose the service to
   other machines. For remote listeners the SSH server controls the actual
   bind address through its forwarding policy, including `GatewayPorts`.
3. For local and remote forwarding, enter a destination with its port.
   Press Cmd/Ctrl+S to save. Saving leaves the current connection alone.
4. Select the rule and press Enter to review the route, credential and
   OpenSSH client. Press Enter again to start or Escape to cancel.

| Direction | Listener | Destination |
|---|---|---|
| Local (`-L`) | This computer | The SSH host connects to a service such as `db.internal:5432`. |
| Remote (`-R`) | SSH host | This computer connects to a service such as `127.0.0.1:3000`. |
| Dynamic (`-D`) | This computer | Set a SOCKS client to the listening address. The client supplies each destination. |

Verify the host key in an interactive session first. Tunnels use the host's
inherited settings and run without a terminal. Use an unlocked key, an
agent, or a saved password for a direct login. A reviewed password launch
allows one attempt. Use a key or agent with a jump host or proxy. Omassh
checks `ssh -G` before launch and rejects extra configured forwards. Choose
an SSH alias without additional listeners if this check fails.

Type to filter by host, port or type. Use Up and Down to select a rule,
Cmd/Ctrl+E to edit and Cmd/Ctrl+R to refresh. The selected row shows the
current action and, when available, the failure reason or previous route.

- **Running** means OpenSSH has authenticated and confirmed forwarding.
  The destination service can still be offline. Quitting Omassh leaves
  the tunnel running. Reopening checks the same background process.
- **Changed** means the saved rule or SSH route has changed. The old
  listener stays live until you choose **Stop** or confirm **Restart**.
  Restart checks the new settings, stops the old process and then launches
  the replacement. If launch fails, choose **Retry** after fixing the cause.
  Editing `~/.ssh/config` can mark all running tunnels changed. Changes to
  included or system config files may need a manual stop and start.
- **Failed** keeps its reason across launches. Choose **Retry** to review
  again or **Clear** to keep just the saved rule. For **Unavailable**,
  refresh or stop the existing process before trying a new launch.
- **Stop** closes the listener. Cmd/Ctrl+S in the list stops the selected
  tunnel or clears a failure. Stopped rules stay stopped. Omassh never
  reopens a tunnel automatically after a reboot, logout or network loss.

To remove a rule, stop it or clear its failure, open the editor and choose
the trash icon or press Cmd/Ctrl+Shift+Backspace. Confirm the deletion.

## Files and transfers

Press **Cmd+Shift+U** on macOS or **Ctrl+Shift+Z** elsewhere, or click the
folder next to **SSH**. The first time, Files offers the active terminal's
host or opens a host picker. Use **Browse files on a host** in the command
palette to pick another host. You can also press **Cmd/Ctrl+U** while
reviewing a new SSH connection.

Review the destination, jump route, authentication method and OpenSSH
client. Choose **Open files** to start a separate SFTP connection. The
terminal stays connected. Files docks to its right when there is room.
In smaller windows Files takes the work area. Escape hides it and returns
focus to the shell. Transfers keep running while the panel is hidden.
Use the footer indicator or the shortcut to return to the same browser.

### Copy files or folders

1. Navigate the **Local** and **Remote** panes to the source and
   destination folders. They start in your local home directory and the
   server's SFTP working directory. Double-click a folder or press Enter.
2. Select a local item and choose **Upload**, or a remote item and choose
   **Download**. Press **C** for either direction. Each job keeps its
   original paths as you browse. The queue runs one job at a time.
3. If the name is taken, review both paths. **Replace** overwrites a file.
   **Merge** copies a folder tree, replaces files with matching names and
   keeps unrelated items. Press Cmd/Ctrl+Enter to confirm or Escape to skip
   this job. An ordinary Enter cannot approve an overwrite.
4. Check **Transfers** for the current file, bytes copied, skipped items
   and failures. Click the square to cancel or **Retry** to put a failed or
   cancelled job at the back of the queue. Retry starts over and asks again
   before replacing anything.

| In Files | Action |
|---|---|
| Tab or Left / Right | Switch between local and remote |
| Up / Down or K / J | Select an item |
| Enter / Backspace | Enter a folder or go to its parent |
| Home / R | Return home or reload the active folder |
| C | Queue an upload or download |
| Q | Move between the queue and the files |
| X | Cancel the selected transfer |
| R or Enter in the queue | Retry the selected failed or cancelled transfer |
| Esc | Cancel an overwrite review or hide Files |

Each file is written to a unique temporary sibling and published with a
rename after the write finishes. Replacing a remote file requires the
server's `posix-rename@openssh.com` extension. If the extension is missing,
Omassh leaves the original alone. Cancelling a folder copy keeps files that
already landed. Links and special files are skipped during recursion.
Names containing path separators or control characters are excluded.

The **Disconnect Files** button closes the file connection independently
of the terminal. Finish or cancel pending work first. Only one host's file
browser is open at a time. Switching routes clears the old queue. Quitting
the app stops transfers and discards the queue. A sudden network loss can
leave a hidden `.omassh-*.part` file on the server. Reconnect to the same
route to inspect the destination before retrying an interrupted transfer.
Omassh never resumes a transfer automatically.

### How Files connects

The selected OpenSSH executable runs the `sftp` subsystem without a PTY
or configured port forwards. Verify a new host key in an interactive
session first. Use an unlocked key or agent for a jump host or proxy.
A direct connection can use a saved password through the one-use helper.
Check that the server enables SFTP if a shell works but Files cannot open.

## Snippets

Open **Snippets** in the toolbar or command palette, or press Cmd+Shift+X
on macOS or Ctrl+Shift+X on Linux and Windows. Type to filter by name and
use the arrow keys to preview a script.

- **Create or edit** with Cmd/Ctrl+N or Cmd/Ctrl+E. Tab switches between
  the name and script. Enter adds a line in the script. Save with Cmd/Ctrl+S.
  Names must be unique, ignoring case. Scripts can contain up to 1 MiB.
  Keep passwords and private keys out of scripts.
- **Delete** with the trash button or Cmd/Ctrl+Shift+Backspace. Review
  the script and press Cmd/Ctrl+Enter to remove it from the desktop library.
- **Paste** with Cmd/Ctrl+P. Check the active terminal and script, then
  press Cmd/Ctrl+Enter. Omassh strips trailing line breaks and sends a
  paste without pressing Enter. Multiple lines and tabs require the terminal
  to advertise bracketed paste. The foreground program controls how it
  handles the paste. Check the prompt before confirming.

### Run a snippet at login

Choose a snippet under **Run at login** in a host or group. Omassh types it
and presses Enter at the first prompt of every new session on that host. It
runs in your shell, so the folder it changes to, the variables it exports and
the tmux session it opens are still there afterwards. A host without one of
its own uses the snippet of its nearest group, like any other
[setting](#edit-connections).

The connection review shows the script. Press **S** or choose **Skip once** to
connect without it. It also runs when you reconnect or split a pane, because
both are new logins. It never runs when Omassh comes back to a session that is
still there. **External**, Files, tunnels and port checks leave it out.

Omassh waits for a shell that takes a command, so the script never answers a
question about a password, a passphrase or a host key. Until then the pane
says that the snippet is waiting.

- **Bash 5.1 or later, zsh and fish** say when they are ready. The snippet runs
  at once, whatever the prompt looks like, and can have several lines.
- **Other shells** get it once a line ending in `$`, `#`, `%`, `>` or `❯` has
  been still for a moment. They take one line at a time, so keep the snippet on
  one line, without tabs.
- **If you type first** at the prompt, Omassh leaves you to it.
- **If nothing happens**, choose **Run now** when the shell is ready, or
  **Skip**. A full-screen program that starts with the login is one reason.

Closing the window before the prompt appears drops the snippet for that
session. Deleting a snippet clears it from the hosts and groups that ran it.

### Run a script on multiple hosts

1. Press Enter on a snippet. The current session's host starts selected.
   Type to filter by host, address, group, login or tag. Space toggles a
   host. Cmd/Ctrl+A toggles matching hosts. Cmd/Ctrl+G toggles the active
   session's group and its subgroups. Selections survive filter changes.
2. Press Enter to review the complete script, OpenSSH client, destinations,
   jump routes and authentication methods. Check the count for hosts hidden
   by your filter. Use Page Up/Down and Left/Right for the script. Hold
   Shift while scrolling with the arrow keys to inspect the host list.
   Escape returns to selection.
3. Choose **Run script** or press Cmd/Ctrl+Enter. Plain Enter cannot start
   the run. Omassh checks the reviewed settings again and opens up to four
   fresh SSH connections at a time. Each host needs a known host key and a
   POSIX-compatible `sh`. OpenSSH runs `sh -s` without a PTY. The script
   travels over standard input with Unix line endings and a final newline.
   Use a key or agent, or a saved password for a direct connection. Prompts
   and interactive commands require a terminal.
4. Select a host to see combined stdout and stderr, status and elapsed time.
   Cmd/Ctrl+C copies the displayed output. The display retains the first
   256 KiB per host, reduced for larger batches to stay within 8 MiB total.
   The runner continues draining both streams after this limit.
5. Close the panel to let the run continue. Reopen Snippets during a run
   or use **Last results** (Cmd/Ctrl+R) afterward. Only the most recent
   batch is kept in memory. A new run replaces it. Results are excluded
   from workspace restoration and connection history.

**Cancel run** or Escape during a run stops queued work and terminates the
local SSH clients. Completed results and output received so far remain
visible. A second Escape hides the panel while cancellation finishes.
Quitting also cancels the batch. Remote processes may continue after SSH
disconnects. Check the host before repeating a command with side effects.

## Activity

Open **Activity** in the status bar or command palette, or use **Cmd+Shift+A**
on macOS or **Ctrl+Shift+A** on Linux and Windows. The number next to the
pulse icon counts items that need attention, including pending overwrites,
failed runs, tunnel problems and lost sessions. New terminal text alone
does not count as a problem.

- Use **Tab** or **Shift+Tab** to switch between All, Needs attention,
  Tunnels, Transfers, Runs and Sessions. Type to filter by name, destination
  or status. Up and Down select an item. Selection stays with that item
  when progress or exit status changes its position.
- Click a row to peek. For a session or snippet result, **Space** shows or
  hides recent output. Page Up, Page Down, Left and Right scroll the details.
  Peeking keeps detached sessions detached and preserves their unread markers.
  **Escape** closes Activity and restores the workspace or Files.
- **Enter** opens the selected tunnel, file queue, per-host result or session.
  Opening an item never approves an overwrite, retries a transfer, starts a
  tunnel or reruns a script. If an overwrite is pending, Files presents that
  decision first. Use the normal controls there to approve or cancel.
- Use **Return** or the Activity shortcut again after a jump to go back to
  your original pane or Files. A tab opened for a previously detached session
  detaches again on return. The shell keeps running. Switching tabs or
  changing the pane layout yourself ends this temporary navigation.

Activity shows current state. The transfer queue belongs to the current
Files connection, and Runs shows the latest snippet batch. Sessions lists
detached sessions, background sessions with unread output and sessions
that are attaching, ended or unavailable. A peek shows up to 24 lines from
the terminal screen or the last 8 KiB of retained run output. The filter
searches labels and routes only. Activity saves no extra transcript or
history and never interprets terminal text as a password request.

## Find in terminal

Press **Cmd+F** on macOS or **Ctrl+Shift+F** on Linux and Windows in an
SSH pane. The find bar replaces the pane header so the PTY keeps its
size. Type a literal phrase to search the current screen and its
scrollback. ASCII letters match regardless of case. Soft wraps can split
a single match over two rows. In a full-screen editor the search follows
the editor's screen.

The current match is amber and other visible matches are blue. The count
starts at the newest match. Enter moves toward older output and Shift+Enter
moves toward newer output. Both wrap at the end. The arrows in the bar,
Cmd+G and Shift+Cmd+G on macOS, or F3 and Shift+F3 in the bar also navigate.
Escape closes the bar and returns keyboard input to the shell. The search
is local and separate from the text selection. Search terms stay in memory
for the session in this window and are omitted from the saved workspace.

## Saved spaces

Use a space for a project, environment or task. Each space remembers its
tabs, split sizes, zoom and focused pane. Existing layouts open in **Default**.
Hosts, groups, credentials, snippets and tunnels are shared across the profile.
Spaces organize your view. They provide no access restrictions.

Click the layers button in the title bar or press **Cmd+Shift+Space** on
macOS or **Ctrl+Shift+Space** elsewhere. Type to filter, then use the arrow
keys or click a row to preview its selected tab and split layout. The blue
outline shows the focused pane. A blue dot marks unread output. Press
**Enter** to switch or **Escape** to go back.

| In the Spaces picker | macOS | Linux and Windows |
|---|---|---|
| Create an empty space | Cmd+N | Ctrl+N |
| Rename the highlighted space | Cmd+E | Ctrl+E |
| Move the current tab and all its panes | Cmd+T | Ctrl+T |
| Review removing the highlighted space | Cmd+Shift+Backspace | Ctrl+Shift+Backspace |
| Confirm removal | Cmd+Enter | Ctrl+Enter |

- Give each space a unique name up to 64 characters long. Press **Enter**
  to save. Names ignore case when checking for duplicates.
- When moving a tab, choose a destination or create a space from the move
  picker. You follow the tab to its new home with the same pane focused.
- Removing a space keeps all sessions open. Its tabs move to the space
  named in the confirmation. For an inactive space this is your current
  space. For the active space this is its previous neighbor, or the next
  one if it is first. The last space cannot be removed.

The sidebar lists sessions in the current space and detached sessions.
Selecting a host here can reuse one of these sessions. To go directly to
another space's shell, search **Sessions** by space name or session label.
Choosing a detached session adds it to the current space. [Activity](#activity)
can also take you across spaces and back.

## Resume your workspace

Close the window or quit Omassh. When you reopen the same desktop profile,
Omassh restores tab order, split directions and sizes, zoom, the focused
pane and collapsed groups. The previous window bounds are reused when they
fit on a connected display. A detached pane stays under **Sessions** until
you choose it. Click that heading or press **Cmd+Shift+S** on macOS or
**Ctrl+Shift+S** elsewhere to search by name, host, address or session
number. The main **Cmd+K** or **Ctrl+Shift+K** picker also includes sessions.
Server icons identify hosts. Terminal icons identify existing sessions.
Selecting a session focuses that exact shell, including a detached one.

Click the pencil beside the active session, or press **Cmd+Shift+M** or
**Ctrl+Shift+M**, to name it. Press Enter to save or Escape to cancel.
Clear the name and save to use the original host label. Names follow the
session through detach and relaunch. The host, username and route stay
independent of the display name.

A blue dot and **New** mark output received while another pane or window
has focus. A blue tab indicates that at least one of its panes has unread
output. Search for **unread** in the session switcher to find those panes.
Focusing a session clears its marker. These indicators track activity while
the window is open. Restoring a screen or resizing it creates no marker.

Each SSH connection has its own local background process. It keeps the
terminal, scrollback and running programs in memory while the window is
closed. Reopening attaches to the same process, including an editor's
unsaved buffer and output produced while away. There is no second login.
Use **End SSH session** and confirm to stop a connection before leaving
your machine. Closing a tab, hiding a pane and quitting all leave it live.

- **Unavailable** means the terminal could not attach. Choose **Reattach**
  to retry the existing session. Only one window can control a profile.
- **Ended** or **SSH disconnected** means the client exited. **Session lost**
  means the background process could not be found. A reboot, logout,
  network failure or server timeout can end a connection. A lost network shows
  within about two minutes. OpenSSH asks a quiet server every 30 seconds
  whether it is still there, and gives up after three questions without an
  answer. Your own `ServerAliveInterval` or `ServerAliveCountMax` in your SSH
  config comes first. Review a new
  connection with **Reconnect**, or close the old record with the square
  button. Check the host settings before confirming. Reconnect opens a
  fresh login in the same pane, preserving its name, tab and split layout.
  It replaces the previous output. Use **New SSH session** instead if you
  want to keep the old output visible. Escape cancels the review. Omassh
  never runs a previous command to recreate a lost shell.

Keep `workspace.json` private. It lives next to `catalog.sqlite3` and
contains the layout, connection labels and random identifiers that
authorize local reattachment. While tracking tunnels it also stores their
control identifiers, previous routes, a digest of the launch settings and
any reported failure codes. The file contains no passwords, key material,
commands or terminal output. Copying the file to another profile does
not transfer sessions. Omassh replaces it atomically and leaves unreadable
or newer layouts alone. If a warning appears, close any second instance,
check folder permissions and keep the original file for recovery.

A catalog in which a host or group runs a snippet at login requires a version 4
reader, which Omassh 0.25.0 and earlier are not. Clear **Run at login**
everywhere before going back to one of them. A catalog containing other
snippets requires version 3. Without snippets it requires version 2 if it has
tunnel rules, or version 1 otherwise. The
workspace file uses its own version. Multiple spaces or a single space
renamed from **Default** require workspace version 3. Keeping just **Default**
writes version 1, or version 2 while tracking live or failed tunnels.
To try an older preview, use a separate profile or a compatible backup.

## Check OpenSSH

Quit any running copy of Omassh. Open the built app in Finder or from the
Dock, then press **Cmd+Shift+I**. You can also click the agent status in the
footer or choose **OpenSSH diagnostics** in Settings or the command palette.

1. Check the **SSH client** path and version. **Launch PATH** shows the
   directories the desktop app received and highlights the selected one.
   Scroll horizontally to see a long list. A terminal can have a different
   PATH and a different agent.
2. Check **SSH agent**. On macOS and Linux, **Set at launch** means the
   app received `SSH_AUTH_SOCK`. **Reachable** means the agent responded.
   An empty agent is reachable and has no keys loaded. A loaded identity
   alone cannot establish that a particular host will accept it.
3. After loading a key in that agent, press **Cmd+R** in the panel to check
   again. If you change PATH or switch agent sockets, quit and relaunch from
   the desktop. Escape returns to the workspace or Settings.

On the Apple Silicon Mac used for the Finder check, the app received
`/usr/bin:/bin:/usr/sbin:/sbin`. It selected `/usr/bin/ssh` (OpenSSH_10.5p1)
and `/usr/bin/ssh-add`. The agent was reachable and empty. The values on
your machine depend on your desktop session.

### What runs locally

Omassh searches absolute PATH entries in order, skips duplicates and tries
standard installation directories if needed. On macOS these include `/usr/bin`
and Homebrew locations, and on Windows the OpenSSH that comes with it and then
Git's. The first client that successfully reports an OpenSSH version with
`ssh -V` wins. Omassh prefers `ssh-add` beside that client, then searches the
remaining locations for the helper. It runs each executable directly without
loading shell startup files.

The read-only agent check runs `ssh-add -l`. If the socket is unset, Omassh
skips this step unless the client is the one that comes with Windows, which
finds [its agent](#on-windows) without one. Each check runs in the background
with a three-second timeout. The report omits the socket address, key
fingerprints, comments and raw command output. The app neither changes the
agent nor saves the report.

**One request of its own.** Apart from the connections you ask for, Omassh
looks up whether a newer version has been released. It reads one public page
on github.com, at most once a day however often you open Omassh, using the
`curl` your system already has. The request says only that it comes from
Omassh. It carries nothing about you, your hosts, your keys or your settings,
and nothing is sent back. A version only counts as available once the download
for your system is attached to it, so you are never pointed at a release with
nothing on it for you. Turn **Tell me about new versions** off in Settings and
Omassh makes no request of its own at all; in `settings.json` this is
`check_for_updates`. When Omassh finds one, the bar along the bottom says so,
and choosing it opens the downloads page in your browser. Omassh never
downloads or installs anything itself. `updates.json` beside your settings
holds only when it last looked.

## Navigate the workspace

Click a group to fold or expand it. Search by host, address, group, tag
or username. Use **+** in the tab bar to start another session. Drag the
sidebar and pane dividers to resize them. When a split cannot fit, Omassh
shows the focused pane until there is room again.

| Action | macOS | Linux and Windows |
|---|---|---|
| New host | Cmd+N | Ctrl+Shift+N |
| New group | Cmd+Shift+N | Ctrl+Shift+G |
| Edit current host or selected search result | Cmd+E | Ctrl+Shift+H |
| Credentials | Cmd+Shift+L | Ctrl+Shift+L |
| Find hosts and sessions | Cmd+K | Ctrl+Shift+K |
| Find in terminal | Cmd+F | Ctrl+Shift+F |
| Older or newer match in the bar | Cmd+G or Shift+Cmd+G | F3 or Shift+F3 |
| Rename session | Cmd+Shift+M | Ctrl+Shift+M |
| Retry attachment or review reconnect | Cmd+R | Ctrl+Shift+R |
| Choose SSH host | Cmd+Shift+O | Ctrl+Shift+O |
| Check port during review | P | P |
| External terminal during new connection review | Cmd+E | Ctrl+E |
| Connection history | Cmd+Y | Ctrl+Shift+Y |
| SSH tunnels | Cmd+Shift+J | Ctrl+Shift+J |
| Files and transfers | Cmd+Shift+U | Ctrl+Shift+Z |
| Snippets | Cmd+Shift+X | Ctrl+Shift+X |
| Activity or return from a jump | Cmd+Shift+A | Ctrl+Shift+A |
| Browse files during new connection review | Cmd+U | Ctrl+U |
| New tunnel during new connection review | Cmd+J | Ctrl+J |
| New, edit or refresh in the tunnel list | Cmd+N, E or R | Ctrl+N, E or R |
| Stop or clear in the tunnel list | Cmd+S | Ctrl+S |
| Review clearing history in the picker | Cmd+Shift+Backspace | Ctrl+Shift+Backspace |
| Copy or paste in SSH | Cmd+C or Cmd+V | Ctrl+Shift+C or Ctrl+Shift+V |
| New SSH session | Cmd+T | Ctrl+Shift+T |
| Switch session, including detached panes | Cmd+Shift+S | Ctrl+Shift+S |
| Command palette | Cmd+Shift+P | Ctrl+Shift+P |
| Toggle sidebar | Cmd+B | Ctrl+Shift+B |
| Settings | Cmd+, | Ctrl+, |
| OpenSSH diagnostics | Cmd+Shift+I | Ctrl+Shift+I |
| Check again in diagnostics | Cmd+R | Ctrl+R |
| Switch space | Cmd+Shift+Space | Ctrl+Shift+Space |
| Previous or next space | Cmd+Shift+[ or Cmd+Shift+] | Ctrl+Shift+[ or Ctrl+Shift+] |
| Switch tab | Cmd+1…9 | Ctrl+1…9 |
| Next or previous tab | Ctrl+Tab or Ctrl+Shift+Tab | Ctrl+Tab or Ctrl+Shift+Tab |
| Split current host right | Cmd+D | Ctrl+Shift+D |
| Split current host below | Cmd+Shift+D | Ctrl+Shift+E |
| Focus next or previous pane | Option+Right or Left | Alt+Right or Left |
| Zoom or restore pane | Cmd+Shift+Enter | Ctrl+Shift+Enter |
| Detach pane | Cmd+W | Ctrl+Shift+W |
| Clear terminal | Ctrl+L | Ctrl+L |

Option+Left and Right, or Alt+Left and Right, go to the program in the
terminal while a tab has only one pane. On macOS they move the cursor by a
word there, as they do in Terminal. To have them with several panes as well,
[give the pane commands other shortcuts](#shortcuts).

In a picker use the arrow keys and Enter. In a host picker Shift+Enter splits
right and Alt+Enter splits down (Option on macOS). Escape dismisses a picker
or restores a zoomed pane.

## Edit connections

The three buttons beside **Hosts** open credentials, create a group and
create a host. Hover over a host or group and click its pencil to edit it.
The command palette also lists each record by name. Try searching for
`edit group US East`.

1. As an example, a host **web-01** may inherit **Production**’s
   **Prod deploy** credential for its username and private key, and a
   jump host from **US East**. Each arrow names the source of one
   value. Dim inherited text is a hint and leaves the underlying field empty.
2. Type a new username. Its source arrow disappears while the key and jump
   host stay inherited. Clear the username to follow the group again.
   Each setting is looked up on its own and the nearest value wins: the host,
   its credential, its group, the group's credential, then the parent group
   and so on up the tree. Only hosts have addresses and ports.
3. Save the host. The tree and search update immediately. Open a **New
   session** to try the changes. Existing and detached sessions retain their
   original connection details.
4. Create a host with a unique name and an address. Leave the port empty for
   22. Choose a group or type a new name to create a top-level group on save.
   Use the group editor to nest or move it. A jump can name an existing host
   or a destination such as `ops@edge.example:2222`.

### Form keys

| Key | Action |
|---|---|
| Tab or Shift+Tab | Check the field and move forward or back |
| Down or Up | Open suggestions for a group, credential, key path, jump, login snippet or tags and move through them |
| Space in the tag list | Toggle a tag. Enter finishes the selection |
| Left or Right on authentication | Switch between private key, SSH agent and password |
| Cmd+O or Ctrl+O in a key field | Browse for a private key |
| Cmd+G or Ctrl+G in a key field | Generate an Ed25519 key pair |
| Cmd+N or Ctrl+N in a credential field | Create a credential and return to the draft |
| Enter | Apply a suggestion, confirm a deletion or save the form |
| Cmd+S or Ctrl+S | Validate and save |
| Escape | Close suggestions, back out of a confirmation or discard the draft |
| Shift+Cmd+Backspace or Shift+Ctrl+Backspace | Review deletion of an existing record |

Use the arrows, Home, End and Shift to select text. Standard select all,
copy, cut and paste shortcuts work in regular fields. Ctrl+U clears the
field. On save, Omassh highlights errors and selects the first invalid
field. It checks duplicate names, addresses, ports from 1 to 65535,
credential requirements, parent cycles, jump loops and login snippets. Fix the highlighted
value and save again. Failed saves leave the catalog unchanged.

### Private keys

In a host, group or private key credential, press Down on **Private key
path** to see saved paths and local keys. Omassh checks the first line of
regular files in `~/.ssh` for OpenSSH and PEM private key headers when
you request suggestions. A scratch profile uses `$OMASSH_APP_HOME/.ssh`
for suggestions and the default save location. **Browse** checks the
selected file’s header. You can also type a path. OpenSSH handles the
key format and passphrase when you connect.

Choose **Generate** and select a new filename in a private, writable
folder. Enter and confirm your passphrase at the local `ssh-keygen` prompt.
Escape during generation cancels it. Omassh stages the files in a temporary
directory beside the destination and uses hard links to publish the key
and its `.pub` companion without overwriting existing files. Choose a local
filesystem with hard link support.

After generation, **Copy public key** copies the public half for installation
on the server. Save the editor to keep the private key path. Canceling an
edit leaves generated files on disk. Neither key contents nor the passphrase
are added to the catalog or saved workspace.

### Credentials and deletion

A key credential requires a private key path. An agent or password
credential requires a username. Creating a
credential from a host or group editor saves it separately. Canceling the
outer draft leaves that credential available.

New passwords go to the system keychain. On Linux install `secret-tool`
and unlock Secret Service. On Windows the provider is Credential Manager.
Omassh saves them under the `omassh-desktop` service. On another computer or
after losing the original item, edit the credential and enter the password
again. Leave the field empty on edit to keep the existing item.

For a direct password login to an already verified host, choose **Use saved
password** (Cmd/Ctrl+Enter) in the connection review. OpenSSH needs version
8.4 or later for this option. A one-use helper accepts the expected password
prompt for that login. Passwords stay out of arguments, environment variables
and the database. For a new host, jump route, multi-factor challenge or
alias that changes the prompt, use **Connect** and sign in manually.

Deleting a credential clears its direct assignments. Deleting a group moves
its direct hosts and subgroups up one level. To delete a host, remove it
from saved jump routes and tunnel rules and close its sessions, including
detached ones. Stop any tunnel still running through the old host.
Disconnect Files if it is browsing that host.

## Themes and shortcuts

Open **Settings** with the gear, **Cmd+,** on macOS or **Ctrl+,** elsewhere.
**Tab** switches between **Look** and **Shortcuts**. You can also search
the command palette for **Choose theme** or **Keyboard shortcuts**.

The desktop profile lives under `omassh-desktop` in the operating system's
config directory. On macOS this is below `~/Library/Application Support` and
on Windows it is below `%APPDATA%`.
Set `OMASSH_APP_HOME` to isolate preferences and saved connections.

| File | What it controls |
|---|---|
| `settings.json` | Theme name, terminal font size, sidebar, address visibility, the Option key, the version check and saved window bounds |
| `themes/<name>.json` | Terminal palette and optional interface colors |
| `keys.json` | Shortcut overrides for workspace commands |

Omassh checks the files in the background about once a second. Edits apply
to open windows and attached terminals without reconnecting. Window bounds
take effect at launch. On a bad edit, check the warning in Settings. The
app keeps the last working values for that file, or defaults at startup.
Correct the file and save it again to resume live updates. The app leaves
a malformed settings or shortcut file intact.

### Look

The check mark identifies the saved theme. Use **Up** or **Down** to
preview across the workspace. **Enter** saves and **Escape** cancels the
preview. Clicking a theme saves it immediately. Choose from Graphite,
Ink, Moss and Paper, or select **Duplicate theme** to create and reveal
a new editable copy. Omassh chooses an unused filename.

To use a theme file directly, put it in `themes/` and select the filename
without `.json`. For example, set `"theme": "harbor"` in `settings.json`
to select `themes/harbor.json`. Profiles using the earlier `light` setting
open with Paper or Graphite. **Restore defaults** resets the look and
workspace preferences and keeps your theme and shortcut files.

The palette follows [Herdr's desktop theme format](https://github.com/herdrdev/herdr-app/blob/master/defaults/AGENTS.md).
Use six-digit RGB colors and exactly 16 ANSI entries in normal then bright
order. The cursor defaults to the foreground. Panel shades derive from
the palette. A small `colors` object can override them.

```json
{
  "background": "#101920",
  "foreground": "#e0eff3",
  "selection": "#314454",
  "cursor": "#93d7e7",
  "ansi": [
    "#243340", "#f08686", "#8bd6ac", "#eeb778",
    "#89c4f5", "#c9acfc", "#76d4d9", "#c3d5df",
    "#607887", "#ffa2a2", "#b4efbc", "#ffd597",
    "#a4d3fa", "#dabdff", "#a0eaed", "#f4fbff"
  ],
  "colors": { "chrome": "#192731", "accent": "#93d7e7" }
}
```

The supported interface roles are `canvas`, `chrome`, `panel`, `hover`,
`selected`, `border`, `text`, `muted`, `dim`, `accent`, `purple`, `green`
and `amber`. File names must be different from the built-in names
`graphite`, `ink`, `moss`, `paper` and `omarchy`.

### Omarchy on Linux

Choose **Omarchy** in **Look** to follow the desktop. It appears when
Omassh can read `~/.local/state/omarchy/current/theme/colors.toml` or the
older `~/.config/omarchy/current/theme/colors.toml`. Both named colors
and numbered `color0` through `color15` are supported. Omassh follows
directory and symlink replacements, even if two files have the same size
and timestamp. It never writes to the Omarchy theme.

### Shortcuts

Search by command name, ID or shortcut. Select a row and press **Enter**
or click it, then press the new shortcut. **Escape** cancels recording.
A conflict identifies the command already using that key. Use the reset
arrow or **Cmd/Ctrl+Shift+Backspace** to restore the selected command.
The command palette shows current bindings.

**Show keys.json** reveals the file and creates it if missing. Every
command ID is listed beside its name in **Shortcuts**. Each assignment
replaces that command's default. Leave other commands out to keep their
defaults. Remove an override to restore a default, or use `{}` for all
defaults. For example, this gives the command palette F8 and reserves F7
for search while a terminal has focus.

```json
{
  "global": { "f8": "app.palette" },
  "terminal": { "f7": "terminal.search" }
}
```

Assign each command once. The same key can appear in both sections.
The terminal binding takes priority in a focused terminal. Use GPUI names
such as `cmd-shift-p`, `ctrl-shift-p` or `f8`. Plain typing and ordinary
shell controls such as Ctrl+C stay with the terminal. Clipboard, quit,
numbered tab selection and local form or confirmation keys keep their
separate behavior. Bindings only invoke the listed app commands.

## On macOS

**Option types characters** such as `ƒ` and `∫` until you turn on **Use Option
as Alt** in Settings. Option+F and Option+B then move by a word in most shells,
and Option works as Alt or Meta in Emacs, tmux and others. In `settings.json`
this is `option_as_alt`.

The first time you connect to a machine on your own network, macOS asks
whether Omassh may reach it. That connection can fail before you have
answered. Allow it and connect again. You can change the answer in System
Settings → Privacy & Security → Local Network. `ssh` in Terminal never has to
ask, so look there when a host works in Terminal and fails in Omassh.

## On Linux

Omassh runs on Wayland and on X11. It has been tried on GNOME, KDE Plasma,
Hyprland, Sway, i3, Openbox and the window manager of Xfce. A few things are
up to your desktop.

- **A Vulkan driver.** Omassh draws with it. Most desktops come with one. If the
  window does not open, install `mesa-vulkan-drivers`, or on Arch
  `vulkan-radeon`, `vulkan-intel` or `nvidia-utils`. On Debian 12 and Ubuntu
  22.04 the window can stay black over VNC, or wherever X11 has no graphics
  card. Start Omassh with `VK_ICD_FILENAMES=/none omassh` there, and it draws
  with OpenGL instead.
- **The window frame.** Omassh asks to draw its own and puts the buttons your
  desktop wants into its header. Double-click the header to maximize, or
  right-click it for the window menu. Some window managers draw a title bar
  above it regardless, and a tiling one shows no buttons at all.
- **Fonts.** The terminal uses your desktop's `monospace` font and the rest its
  `system-ui` font. `fc-match monospace` shows which one that is. Omassh reads
  the choice when it starts.
- **Saved passwords** need `secret-tool` and an unlocked keyring, such as GNOME
  Keyring or KWallet. The package is `libsecret-tools` on Ubuntu and Debian and
  `libsecret` elsewhere.
- **Browsing for a key** opens the file picker of your desktop through
  `xdg-desktop-portal`. Without it you can type the path.

## On Windows

Omassh is built for Windows 11 and works there as described above. A few
things around it are different.

- **Two clients.** Windows comes with OpenSSH, and Git for Windows brings
  another. Omassh takes the first on your PATH. The connection review and
  [diagnostics](#check-openssh) show which one that is.
- **The agent is a service that starts out disabled.** Run this once in
  PowerShell as an administrator, then load a key with `ssh-add`. Git's
  client cannot use that service.

  ```powershell
  Set-Service ssh-agent -StartupType Automatic -PassThru | Start-Service
  ```

- **A key that other accounts can read is refused.** The client that comes
  with Windows then says **UNPROTECTED PRIVATE KEY FILE**. Keep keys in the
  `.ssh` folder of your user folder. For a key that came from elsewhere, remove
  the other accounts under Properties → Security → Advanced.
- **A running session keeps the program file in use.** The installer can
  update Omassh all the same. If you build it yourself, end your sessions and
  tunnels first, because Windows refuses to overwrite the file until then.
- **An uploaded file gets the server's usual permissions.** Files on Windows
  have none to copy. Replacing a file keeps the permissions it had.

## Tests

```sh
cargo fmt --all --check
cargo test --workspace --locked
cargo clippy --workspace --all-targets --all-features --locked -- -D warnings
```

Every push runs these on Linux, macOS and Windows, from
`.github/workflows/test.yml`.
It ends the test command with `-- --include-ignored`, so the opt-in tests
below run too.

GPUI tests use sample data and temporary SQLite catalogs. Keychain write
and failure tests use an in-memory provider. The tests that log in for real
are opt-in. Each starts a private SSH server on loopback, from the
`omassh-loopback` crate, with credentials made for that run. The app itself
never includes that server. The password suite also launches
the real background process, drops the first view, checks output written
while detached and compares the remote PID and a shell variable after
reattachment. It checks explicit termination and recovery of exit status.
The tunnel suite passes real traffic through local, remote and SOCKS5
listeners, restores control from a saved identifier and tests port release,
occupied ports, failed authentication and disconnection. The SFTP test
uses the real OpenSSH client and the system's own `sftp-server` in a
temporary directory. Debian and Ubuntu package that as
`openssh-sftp-server`. The test checks both directions, nested folders,
merges, cancellation, replacement, reconnection and shutdown. The snippet
suite exercises real SSH execution, mixed exit codes, stderr, output limits
and cancellation with queued hosts. The interactive test also checks paste
without submission and an Activity round trip to a detached terminal. GPUI
tests cover selection as runs finish, pending overwrites, stale clicks and
zoomed pane focus.
Spaces tests exercise keyboard navigation, moving split tabs, failed saves,
returning to empty spaces, older layouts and invalid session placements.
The login snippet test signs in with a typed password, and checks that the
script stays out of that question and runs once at the prompt behind it.
The jump host test logs in through two of them in a row. Each accepts only its
own key and forwards only to the next one.
The SSH config tests ask the real client about every name and compare its
answers. The opt-in one imports a host whose username, port and key are only
in the config, then logs in to it.
Preference tests cover live edits, invalid files, shortcut conflicts,
theme previews and Omarchy symlink swaps. The interactive SSH test also
rebinds a function key in the middle of a pending shell command.

On Windows the private SSH server borrows its shell and `sftp-server` from Git
for Windows, which has to be in its default folder. The client is still the one
that comes with Windows.

```sh
cargo test --locked -p omassh-app --test password -- --ignored
cargo test --locked -p omassh-app --test tunnels -- --ignored
cargo test --locked -p omassh-app loopback_sftp -- --ignored
cargo test --locked -p omassh-app loopback_reports_per_host -- --ignored
cargo test --locked -p omassh-app an_imported_host -- --ignored
cargo test --locked -p omassh-app loopback_hops -- --ignored
cargo test --locked -p omassh-app a_login_snippet -- --ignored
```

The regular suite uses temporary executables for discovery. On macOS or
Linux with OpenSSH in `/usr/bin`, run this opt-in test for a real agent.
It starts a private agent, checks the empty state, adds a disposable key,
checks the loaded state, then stops the agent and checks the stale socket.

```sh
cargo test --locked -p omassh-app a_disposable_agent -- --ignored
```

Another opt-in test exercises the whole SSH path through GPUI. It starts the
same private server, generates temporary keys and pins its host key. It uses
a dedicated OpenSSH config with the agent disabled. It checks direct and single-jump reachability,
interactive commands, a real remote PTY, resize, local find and keyboard
navigation, detach, resume, clipboard isolation and exit. The key generation
test uses a temporary directory and a disposable passphrase. Neither test
needs an external host or personal SSH credentials.

```sh
cargo test --locked -p omassh-app interactive_openssh -- --ignored
cargo test --locked -p omassh-app keygen_uses -- --ignored
```

One more opt-in test starts the shell this computer would give you itself,
login flag and all, and checks the pane is still live a moment later. A shell
handed an argument it does not take prints its complaint and exits instead. It
needs no server and no network.

```sh
cargo test --locked -p omassh-app the_chosen_shell -- --ignored
```

To capture a native frame on macOS or Windows, use a test build. The window
exits after saving. Omit `OMASSH_SCENE` for the default session, or use
`split`, `commands`, `settings`, `diagnostics`, `review`, `host`, `group`,
`credential`, `password`, `suggestions` or `errors`. Use `library` with a
scratch profile for the real catalog, or `import` with one that has a
`.ssh/config`. Add `OMASSH_SMALL=1` for a 740 × 470 window.

```sh
OMASSH_APP_HOME="$(mktemp -d)" OMASSH_SCENE=split OMASSH_CAPTURE=/tmp/omassh-split.png \
  cargo run --locked -p omassh-app --features capture
```

The layout takes inspiration from [Herdr](https://herdr.dev/). The code
keeps pane layout and session identity in `workspace.rs`, sample data and
responses in `mock.rs` for tests and screenshots. The `omassh-core` crate owns
the catalog, inheritance, SQLite transactions and credential references.
`library.rs` connects those operations to GPUI.
`form.rs` builds and validates drafts. `editor.rs` renders the editors and
handles their commands. Input, workspace rendering and preferences live in
`input.rs`, `ui.rs` and `theme.rs`. Local discovery lives in `openssh.rs`
and the status panel in `diagnostics.rs`. The connection review and argument
builder live in `connect.rs`. `keys.rs` handles key selection and generation. `local.rs` picks the shell
this computer offers and opens it through the same holder, without any of
`connect.rs`: a local shell reaches no host.
`probe.rs`, `external.rs` and `history.rs` handle checks, terminal handoff
and recent launches. The per-profile lock and versioned workspace
live in `resume.rs`. The `omassh-terminal` crate starts a headless copy of
the app for each PTY. Its `holder` module owns the OpenSSH process and
libghostty-vt state, responds to terminal queries and hands one viewer a
resized snapshot followed by ordered live output. The GPUI view paints a
local copy of the grid. Terminal find uses the pinned Ghostty search API.
See the [terminal attribution](../crates/omassh-terminal/NOTICE).
Session names, unread markers and the find bar live in `sessions.rs`.
`omassh-core/src/tunnel.rs` validates forwarding rules. The app manages
reviews and lifecycle in `tunnel_ui.rs` and `tunnels.rs`. Each tunnel has
a dedicated OpenSSH process managed by `holder/tunnel.rs`. It accepts
authenticated status and stop requests and retains only a failure code
from OpenSSH diagnostics.

The desktop file browser lives in `omassh-app/src/files`. The GPUI view
and keyboard controller share a queue in `queue.rs`. A dedicated worker
runs [russh-sftp](https://github.com/AspectUnk/russh-sftp) over OpenSSH
standard streams. `fs.rs` handles local and remote paths, and `transfer.rs`
handles recursive copies, progress, cancellation and publication.

The snippet library, script editor, host selection and review live in
`omassh-app/src/snippets`. Its `run.rs` owns the queue and output limits.
`omassh-terminal/src/view/at_login.rs` decides when a login snippet is typed.
Files and Snippets share the OpenSSH process setup and direct password
check in `background.rs`. The Activity panel in `omassh-app/src/activity`
reads these managers and the existing tunnel and session state. It keeps
only the current selection and return destination for navigation.

`omassh-core/src/ssh_config.rs` lists the machines an SSH config names, and
`omassh-app/src/import` picks from them and saves the choice.

The Spaces picker in `omassh-app/src/spaces` previews layouts without
mounting extra terminal views. `workspace/spaces.rs` owns tab placement.
`resume.rs` validates the complete layout across all spaces before restoring
the shared session registry.
