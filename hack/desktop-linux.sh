#!/bin/bash
# Builds the Linux downloads: a package for Debian and Ubuntu, one for Fedora
# and openSUSE, and an archive for everything else.
#
#   hack/desktop-linux.sh
#
# They run on systems as new as the one that built them, but not on older
# ones, so the release workflow does this on Ubuntu 22.04. Needs dpkg-dev,
# rpm and rsvg-convert beside what docs/desktop.md lists for building.
set -euo pipefail
cd "$(dirname "$0")/.."
mkdir -p "${CARGO_TARGET_DIR:-target}"
target=$(cd "${CARGO_TARGET_DIR:-target}" && pwd)
version=$(sed -n 's/^version = "\(.*\)"/\1/p' crates/omassh-app/Cargo.toml | head -1)
machine=$(uname -m)
summary="SSH hosts, sessions, tunnels and files in one window"
home=https://github.com/cuonggt/omassh
# Desktops look for the entry and the icon of a window under this name.
id=dev.omassh.desktop
cargo build --release --locked -p omassh-app --target-dir "$target"

out="$target/download"
root="$out/debian/omassh"
rm -rf "$out"
install -Dm755 "$target/release/omassh-app" "$root/usr/bin/omassh"
install -Dm644 crates/omassh-app/assets/omassh.desktop "$root/usr/share/applications/$id.desktop"
icons="$root/usr/share/icons/hicolor"
install -Dm644 crates/omassh-app/assets/omassh.svg "$icons/scalable/apps/$id.svg"
# For a desktop that cannot read the other one.
mkdir -p "$icons/256x256/apps"
rsvg-convert -w 256 crates/omassh-app/assets/omassh.svg -o "$icons/256x256/apps/$id.png"
doc="$root/usr/share/doc/omassh"
install -Dm644 -t "$doc" LICENSE crates/omassh-terminal/{NOTICE,LICENSE-APACHE,LICENSE-GHOSTTY}
install -m644 crates/ghostty-sys/NOTICE "$doc/NOTICE-ghostty-sys"
python3 hack/licenses.py "$machine-unknown-linux-gnu" | gzip -9n > "$doc/THIRD-PARTY.txt.gz"

archive="omassh-$version-linux-$machine"
cp -a "$root/usr" "$out/$archive"
tar -C "$out" --owner=0 --group=0 -czf "$out/$archive.tar.gz" "$archive"

# Both tools work out which libraries the program is linked to. The rest it
# starts or opens itself: OpenSSH, fc-match for the fonts and Vulkan to draw.
mkdir "$root/DEBIAN"
printf 'Source: omassh\n\nPackage: omassh\nArchitecture: any\n' > "$out/debian/control"
libraries=$(cd "$out" && dpkg-shlibdeps -O debian/omassh/usr/bin/omassh | sed 's/^shlibs:Depends=//')
cat > "$root/DEBIAN/control" <<CONTROL
Package: omassh
Version: $version
Architecture: $(dpkg --print-architecture)
Maintainer: Omassh <$home/issues>
Installed-Size: $(du -sk "$root/usr" | cut -f1)
Depends: $libraries, fontconfig, libvulkan1, openssh-client
Recommends: libsecret-tools, mesa-vulkan-drivers | vulkan-icd, xdg-desktop-portal
Section: net
Priority: optional
Homepage: $home
Description: $summary
 Omassh runs on top of the OpenSSH you already have. Sessions and tunnels
 keep running when you close the window.
CONTROL
dpkg-deb --root-owner-group -Zxz --build "$root" "$out/omassh_${version}_$(dpkg --print-architecture).deb"

cat > "$out/omassh.spec" <<SPEC
Name: omassh
Version: $version
Release: 1
Summary: $summary
License: MIT
URL: $home
Requires: /usr/bin/fc-match, /usr/bin/ssh, font(:lang=en), libvulkan.so.1()(64bit)
Recommends: /usr/bin/secret-tool, mesa-vulkan-drivers, xdg-desktop-portal

%description
Omassh runs on top of the OpenSSH you already have. Sessions and tunnels
keep running when you close the window.

%install
cp -a "$root/usr" "%{buildroot}/usr"

%files
/usr/bin/omassh
/usr/share/applications/$id.desktop
/usr/share/icons/hicolor/*/apps/$id.*
/usr/share/doc/omassh
SPEC
# The program is ready as it is. Unless told so, rpmbuild strips it again and
# looks for debug symbols to put in a package of their own.
rpmbuild -bb --quiet "$out/omassh.spec" --define "_topdir $out/rpm" \
    --define '__os_install_post %{nil}' --define 'debug_package %{nil}' --define '_build_id_links none'
mv "$out/rpm/RPMS/$machine/"*.rpm "$out/"
rm -rf "$out/debian" "$out/rpm" "$out/omassh.spec" "${out:?}/$archive"
ls "$out"
