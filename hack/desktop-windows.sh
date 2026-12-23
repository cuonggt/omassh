#!/bin/bash
# Builds the Windows installer. Run it in Git Bash, with Python and Inno Setup
# 6 installed beside what docs/desktop.md lists for building.
#
#   hack/desktop-windows.sh
set -euo pipefail
cd "$(dirname "$0")/.."
target=${CARGO_TARGET_DIR:-target}
version=$(sed -n 's/^version = "\(.*\)"/\1/p' crates/omassh-app/Cargo.toml | head -1)
compiler="$(cygpath "$PROGRAMFILES (x86)")/Inno Setup 6/ISCC.exe"
[ -x "$compiler" ] || { echo "Install Inno Setup 6 to build the installer." >&2; exit 1; }
cargo build --release --locked -p omassh-app --target-dir "$target"

out="$target/download"
rm -rf "$out"
mkdir -p "$out/files/licenses"
cp "$target/release/omassh-app.exe" "$out/files/omassh.exe"
cp LICENSE crates/omassh-terminal/{NOTICE,LICENSE-APACHE,LICENSE-GHOSTTY} "$out/files/licenses/"
cp crates/ghostty-sys/NOTICE "$out/files/licenses/NOTICE-ghostty-sys"
python hack/licenses.py x86_64-pc-windows-msvc > "$out/files/licenses/THIRD-PARTY.txt"

# Git Bash would take the options for paths and rewrite them.
MSYS_NO_PATHCONV=1 "$compiler" /Qp "/DVersion=$version" \
    "/DFiles=$(cygpath -aw "$out/files")" "/O$(cygpath -aw "$out")" hack/desktop-windows.iss
rm -rf "$out/files"
ls "$out"
