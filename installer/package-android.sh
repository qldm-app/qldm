#!/bin/bash
# Creates the Android packages target/package/QLDM-<version>-android-<processor>.apk.
# Requires Node.js, Python 3.14, JDK 17 or later, and the Android SDK in ANDROID_HOME with the NDK version from android/app/build.gradle.kts.
# QLDM_ANDROID_KEY and QLDM_ANDROID_KEY_PASSWORD are the key store for the signature. Without them, the packages are
# unsigned.
# Options: the processors to build for (arm64-v8a, armeabi-v7a, x86_64), by default all.
set -euo pipefail
cd "$(dirname "$0")/.."

processors=("$@")
[ $# -gt 0 ] || processors=(arm64-v8a armeabi-v7a x86_64)
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
ndk=$ANDROID_HOME/ndk/$(sed -n 's/.*ndkVersion = "\(.*\)"/\1/p' android/app/build.gradle.kts)
oldest=$(sed -n 's/.*minSdk = \([0-9]*\).*/\1/p' android/app/build.gradle.kts)
tools=$(echo "$ndk"/toolchains/llvm/prebuilt/*/bin)
exe=
case "$tools" in *windows*) exe=.exe ;; esac

libraries=android/app/src/main/jniLibs
video=target/android-video
rm -rf "$libraries"
node tools/components.mjs android "$video" "${processors[@]}"
for processor in "${processors[@]}"; do
  case "$processor" in
    arm64-v8a) target=aarch64-linux-android system=$target ;;
    armeabi-v7a) target=armv7-linux-androideabi system=armv7a-linux-androideabi ;;
    x86_64) target=x86_64-linux-android system=$target ;;
    *) echo "unknown processor: $processor" >&2; exit 1 ;;
  esac
  name=${target//-/_}
  upper=$(tr a-z A-Z <<< "$name")
  for_system=--target=$system$oldest
  # Devices with memory pages of 16 KB need the page size.
  env "CC_$name=$tools/clang$exe" "CXX_$name=$tools/clang++$exe" "AR_$name=$tools/llvm-ar$exe" \
    "CFLAGS_$name=$for_system" "CXXFLAGS_$name=$for_system" "CARGO_TARGET_${upper}_LINKER=$tools/clang$exe" \
    "CARGO_TARGET_${upper}_RUSTFLAGS=-Clink-arg=$for_system -Clink-arg=-Wl,-z,max-page-size=16384" \
    cargo build --release --locked -p qldm-android --target "$target"
  mkdir -p "$libraries/$processor"
  if [ -d "$video/$processor" ]; then
    python=("$video/python-$processor"/prefix/include/python3.*)
    "$tools/clang$exe" "$for_system" -O2 -Wall -Werror -fPIE -pie -I"${python[0]}" android/video/start.c \
      -L"$video/$processor" "-l${python[0]##*/}" -lpy_zlib -Wl,-z,max-page-size=16384 -s -o "$video/$processor/libytdlp.so"
    cp "$video/$processor"/* "$libraries/$processor/"
  fi
  cp "${CARGO_TARGET_DIR:-target}/$target/release/libqldm.so" "$libraries/$processor/"
done

QLDM_TARGET=aarch64-linux-android node tools/licenses.mjs
assets=android/app/src/main/assets
rm -rf "$assets"
mkdir -p "$assets"
cp target/licenses.txt "$assets/"
out=target/package
mkdir -p "$out"
rm -f "$out"/*.apk
# Creates the packages for these processors.
package() {
  (cd android && "${GRADLE:-./gradlew}" --no-configuration-cache --console=plain assembleRelease)
  for processor in "$@"; do
    built=(android/app/build/outputs/apk/release/app-"$processor"-release*.apk)
    cp "${built[0]}" "$out/QLDM-$version-android-$processor.apk"
  done
}
# The assets are the same in all packages of a build, but without Python its files are of no use.
with=() without=()
for processor in "${processors[@]}"; do
  if [ -d "$video/$processor" ]; then with+=("$processor"); else without+=("$processor"); fi
done
if [ ${#without[@]} -gt 0 ]; then package "${without[@]}"; fi
if [ ${#with[@]} -gt 0 ]; then
  cp -r "$video/python" "$assets/"
  package "${with[@]}"
fi
ls -l "$out"/*.apk
