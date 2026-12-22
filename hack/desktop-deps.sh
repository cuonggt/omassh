#!/bin/sh
# Fetches Zig into .tools/
# (checksum checked against ziglang.org's index) and Ghostty, at the commit
# the desktop app pins, into .tools/ghostty. Safe to run again.
#
# The two are pinned together on purpose: this Ghostty commit refuses any
# Zig but 0.16, and Ghostty's main branch has since moved to 0.17.
set -eu
cd "$(dirname "$0")/.."
GHOSTTY_COMMIT=291fd050b9e9c293c8adb6a140742649b7e42d3a
ZIG_VERSION=0.16.0

case "$(uname -m)" in
  arm64 | aarch64) arch=aarch64 ;;
  x86_64) arch=x86_64 ;;
  *) echo "desktop-deps.sh: no Zig build for $(uname -m)" >&2; exit 1 ;;
esac
case "$(uname -s)" in
  Darwin) os=macos ;;
  Linux) os=linux ;;
  *) echo "desktop-deps.sh: no Zig build for $(uname -s)" >&2; exit 1 ;;
esac

if [ ! -x .tools/zig/zig ]; then
  mkdir -p .tools
  set -- $(curl -fsSL https://ziglang.org/download/index.json | python3 -c '
import json, sys
entry = json.load(sys.stdin)[sys.argv[1]][sys.argv[2]]
print(entry["tarball"], entry["shasum"])' "$ZIG_VERSION" "$arch-$os")
  tarball=.tools/$(basename "$1")
  curl -fsSL -o "$tarball" "$1"
  echo "$2  $tarball" | shasum -a 256 -c -
  tar -xJf "$tarball" -C .tools
  ln -sfn "$(basename "$tarball" .tar.xz)" .tools/zig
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
go build -mod=readonly -trimpath -o .tools/omassh-import ./hack/desktop-import
