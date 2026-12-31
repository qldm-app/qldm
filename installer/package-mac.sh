#!/bin/bash
# Creates target/package/QLDM-<version>.dmg with the application for Apple and Intel processors.
# Requires Node.js and the command line tools of Xcode.
# Option: --no-build uses the existing release builds.
set -euo pipefail
cd "$(dirname "$0")/.."

export MACOSX_DEPLOYMENT_TARGET=12.0
targets=(aarch64-apple-darwin x86_64-apple-darwin)
[ "${1:-}" = --no-build ] || cargo build --release --locked "${targets[@]/#/--target=}"
node tools/licenses.mjs

version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
out=target/package
rm -rf "$out"
app=$out/image/QLDM.app/Contents
mkdir -p "$app/MacOS" "$app/Resources"
programs=(qldm qldmd qldm-host qldm-desktop qldm-window)
for p in "${programs[@]}"; do
  lipo -create "${CARGO_TARGET_DIR:-target}"/{aarch64,x86_64}-apple-darwin/release/"$p" -output "$app/MacOS/$p"
done

sed "s/0\.0\.0/$version/" installer/Info.plist > "$app/Info.plist"
plutil -lint "$app/Info.plist"
cp crates/desktop/assets/app.icns "$app/Resources/"
cp target/licenses.txt target/licenses-rust.html THIRD-PARTY-NOTICES.md "$app/Resources/"
cp -r extension "$app/Resources/extension"
cp target/licenses-extension.txt "$app/Resources/extension/LICENSE.txt"
node tools/components.mjs fetch "$app/Resources/video"
# macOS then lists the languages of the application, and uses them for its own dialogs
for l in en $(ls languages | sed -n 's/\.json$//p'); do mkdir "$app/Resources/$l.lproj"; done
chmod -R u=rwX,go=rX "$app"

# Signed without an account at Apple: macOS then only checks that nothing was changed.
sign() { codesign --force --sign - --timestamp=none "$@"; }
video=$app/Resources/video
find "$video" -type f \( -name '*.so' -o -name '*.dylib' \) -print0 | xargs -0 codesign --force --sign - --timestamp=none 2> /dev/null
framework=$video/yt-dlp/_internal/Python.framework
[ ! -d "$framework" ] || sign "$framework/Versions/Current/Python"
sign "$video/yt-dlp/yt-dlp" "$video/qjs"
for p in "${programs[@]}"; do
  # the main program is signed with the bundle, after everything in it
  [ "$p" = qldm-desktop ] || sign --identifier "io.github.qldm-app.$p" "$app/MacOS/$p"
done
sign "$out/image/QLDM.app"
codesign --verify --deep --strict "$out/image/QLDM.app"

ln -s /Applications "$out/image/Applications"
# With a fixed size, because the size that hdiutil estimates can be too small. The file is compressed.
size=$(($(du -sm "$out/image" | cut -f1) * 5 / 4 + 50))
hdiutil create -volname QLDM -srcfolder "$out/image" -size "${size}m" -fs HFS+ -format ULMO -ov -quiet "$out/QLDM-$version.dmg"
(cd "$out" && shasum -a 256 -- *.dmg > SHA256SUMS.txt)
du -sm "$out/image/QLDM.app" "$out/QLDM-$version.dmg"
