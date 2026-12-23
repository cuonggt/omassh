#!/bin/sh
# Fetches Zig into .tools/
# (checksum checked against ziglang.org's index) and Ghostty, at the commit
# the desktop app pins, into .tools/ghostty. Safe to run again.
#
# The two are pinned together on purpose: this Ghostty commit refuses any
# Zig but 0.16, and Ghostty's main branch has since moved to 0.17.
#
# On Windows run it from Git Bash.
set -eu
cd "$(dirname "$0")/.."
GHOSTTY_COMMIT=291fd050b9e9c293c8adb6a140742649b7e42d3a
ZIG_VERSION=0.16.0

case "$(uname -s) $(uname -m)" in
  # Zig 0.16.0 for ARM crashes on Windows, and this one runs there as well.
  MINGW* | MSYS*) arch=x86_64 ;;
  *arm64 | *aarch64) arch=aarch64 ;;
  *x86_64) arch=x86_64 ;;
  *) echo "desktop-deps.sh: no Zig build for $(uname -m)" >&2; exit 1 ;;
esac
case "$(uname -s)" in
  Darwin) os=macos ;;
  Linux) os=linux ;;
  MINGW* | MSYS*) os=windows ;;
  *) echo "desktop-deps.sh: no Zig build for $(uname -s)" >&2; exit 1 ;;
esac

if [ "$(.tools/zig/zig version 2>/dev/null)" != "$ZIG_VERSION" ]; then
  mkdir -p .tools
  # The index has one key to a line. Reading it as lines asks for no Python,
  # which Windows does not come with, and a wrong checksum stops here anyway.
  set -- $(curl -fsSL https://ziglang.org/download/index.json |
    awk -F'"' -v version="$ZIG_VERSION" -v target="$arch-$os" '
      $2 == version { found = 1 }
      found && $2 == target { here = 1 }
      here && $2 == "tarball" { url = $4 }
      here && $2 == "shasum" { print url, $4; found = here = 0 }')
  if [ $# != 2 ]; then
    echo "desktop-deps.sh: ziglang.org lists no Zig $ZIG_VERSION for $arch-$os" >&2
    exit 1
  fi
  archive=.tools/$(basename "$1")
  curl -fsSL -o "$archive" "$1"
  # Git Bash has only the second of these.
  if command -v shasum >/dev/null; then sum="shasum -a 256"; else sum=sha256sum; fi
  echo "$2  $archive" | $sum -c -
  case "$archive" in
    *.zip)
      # Git Bash has no unzip, and its own tar cannot read one.
      "$SYSTEMROOT/System32/tar.exe" -xf "$archive" -C .tools
      # It also copies where it cannot link, and this is 20,000 files.
      rm -rf .tools/zig
      mv "${archive%.zip}" .tools/zig
      ;;
    *)
      tar -xJf "$archive" -C .tools
      ln -sfn "$(basename "$archive" .tar.xz)" .tools/zig
      ;;
  esac
fi
.tools/zig/zig version

if [ ! -d .tools/ghostty/.git ]; then
  mkdir -p .tools/ghostty
  git -C .tools/ghostty init -q
  git -C .tools/ghostty remote add origin https://github.com/ghostty-org/ghostty
fi
if [ "$(git -C .tools/ghostty rev-parse HEAD 2>/dev/null)" != "$GHOSTTY_COMMIT" ]; then
  git -C .tools/ghostty fetch -q --depth 1 origin "$GHOSTTY_COMMIT"
  git -C .tools/ghostty checkout -q FETCH_HEAD
fi
echo "ghostty $(git -C .tools/ghostty rev-parse --short HEAD)"
