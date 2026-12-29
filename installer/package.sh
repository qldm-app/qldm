#!/bin/bash
# Creates the Linux packages in target/package:
#   QLDM-<version>-x86_64.AppImage
#   qldm_<version>_amd64.deb
#   QLDM-<version>-linux-x86_64.tar.gz
# Requires Node.js, unzip, squashfs-tools and dpkg. The packages need at least the C library of the system they are built on.
# Option: --no-build uses the existing release build.
set -euo pipefail
cd "$(dirname "$0")/.."

RUNTIME=https://github.com/AppImage/type2-runtime/releases/download/20251108/runtime-x86_64
RUNTIME_SHA256=2fca8b443c92510f1483a883f60061ad09b46b978b2631c807cd873a47ec260d

[ "${1:-}" = --no-build ] || cargo build --release --locked
node tools/licenses.mjs

version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
built=${CARGO_TARGET_DIR:-target}/release
out=target/package
rm -rf "$out"

# the programs, for all packages
files=$out/files
mkdir -p "$files"
for p in qldm qldmd qldm-host qldm-desktop qldm-window; do install -m 755 "$built/$p" "$files/$p"; done
cp target/licenses.txt target/licenses-rust.html THIRD-PARTY-NOTICES.md "$files/"
cp -r extension "$files/extension"
cp target/licenses-extension.txt "$files/extension/LICENSE.txt"
node tools/components.mjs fetch "$files/video"
chmod -R u=rwX,go=rX "$files"

# libraries that minimal systems lack; the .deb package depends on them instead
libraries=$out/lib
mkdir -p "$libraries"
for l in libxkbcommon.so.0 libxkbcommon-x11.so.0 libxcb-xkb.so.1; do
  from=$(ldd "$files/qldm-window" | sed -n "s|.*$l => \(/[^ ]*\).*|\1|p")
  install -m 644 "$from" "$libraries/$l"
  package=$(dpkg-query -S "$(realpath "$from")" 2>/dev/null || dpkg-query -S "/usr$(realpath "$from" | sed 's|^/usr||')")
  cp "/usr/share/doc/${package%%:*}/copyright" "$libraries/$l.LICENSE.txt"
done

# .tar.gz
folder=$out/qldm-$version
cp -r "$files" "$folder"
cp -r "$libraries" "$folder/lib"
tar -C "$out" --owner=0 --group=0 --numeric-owner -czf "$out/QLDM-$version-linux-x86_64.tar.gz" "qldm-$version"

# AppImage
app=$out/AppDir
mkdir -p "$app/usr/lib"
mv "$folder" "$app/usr/lib/qldm"
install -m 755 installer/AppRun "$app/AppRun"
cp installer/qldm.desktop "$app/qldm.desktop"
cp crates/desktop/assets/icon.png "$app/qldm.png"
ln -s qldm.png "$app/.DirIcon"
cached=target/components/$RUNTIME_SHA256
mkdir -p target/components
[ -f "$cached" ] || curl -fsSL --retry 3 -o "$cached" "$RUNTIME"
echo "$RUNTIME_SHA256  $cached" | sha256sum --check --quiet
mksquashfs "$app" "$out/squashfs" -root-owned -noappend -comp zstd -Xcompression-level 19 -quiet -no-progress
cat "$cached" "$out/squashfs" > "$out/QLDM-$version-x86_64.AppImage"
chmod 755 "$out/QLDM-$version-x86_64.AppImage"

# .deb
deb=$out/deb
mkdir -p "$deb"/DEBIAN "$deb"/usr/{bin,lib,share/applications,share/icons/hicolor/256x256/apps,share/doc/qldm}
cp -r "$files" "$deb/usr/lib/qldm"
ln -s ../lib/qldm/qldm "$deb/usr/bin/qldm"
ln -s ../lib/qldm/qldm-desktop "$deb/usr/bin/qldm-desktop"
cp installer/qldm.desktop "$deb/usr/share/applications/"
cp crates/desktop/assets/icon.png "$deb/usr/share/icons/hicolor/256x256/apps/qldm.png"
cp LICENSE "$deb/usr/share/doc/qldm/copyright"
libc=$(for p in "$files"/qldm*; do grep -aoE 'GLIBC_2\.[0-9]+' "$p"; done | sort -uV | tail -1 | cut -d_ -f2)
cat > "$deb/DEBIAN/control" <<END
Package: qldm
Version: $version
Architecture: amd64
Maintainer: Muhammad Qaisar Ali <qldm-app@users.noreply.github.com>
Installed-Size: $(du -sk "$deb/usr" | cut -f1)
Depends: libc6 (>= $libc), libgcc-s1, libxcb1, libxkbcommon0, libxkbcommon-x11-0, libdbus-1-3, xdg-utils
Recommends: libvulkan1, mesa-vulkan-drivers, xdg-desktop-portal
Suggests: ffmpeg
Section: net
Priority: optional
Homepage: https://qldm-app.github.io
Description: Download manager for files, videos and torrents
 QaisLaib Download Manager (QLDM) downloads files with multiple connections,
 videos and playlists from websites, and torrents. It takes over the downloads
 of Firefox, Chrome, Chromium, Brave and Edge with a browser extension.
END
install -m 755 /dev/stdin "$deb/DEBIAN/prerm" <<'END'
#!/bin/sh
# Ends running instances, because their files are replaced or removed. Downloads are paused and can be resumed.
for p in qldm-desktop qldm-window qldmd; do pkill -TERM -x "$p" || true; done
END
dpkg-deb --root-owner-group -Zxz --build "$deb" "$out/qldm_${version}_amd64.deb" > /dev/null

rm -rf "$app" "$deb" "$libraries" "$out/squashfs"
(cd "$out" && sha256sum -- *.AppImage *.deb *.tar.gz > SHA256SUMS.txt && ls -l -- *.AppImage *.deb *.tar.gz | awk '{printf "%s: %.1f MB\n", $NF, $5 / 1048576}')
echo "needs glibc $libc; installed: $(du -sm "$files" | cut -f1) MB"
