#!/bin/sh
# Build and launch the macOS desktop build (used for testing the UI without a Switch).
set -e
cd "$(dirname "$0")/.."
PKG_CONFIG_PATH="$(brew --prefix libarchive)/lib/pkgconfig:$PKG_CONFIG_PATH"
export PKG_CONFIG_PATH
# Desktop keyboard -> gamepad mapping (X/Y/A/D/Z/C/-/=), kept as a patch on the borealis submodule.
if git -C library/borealis apply --check ../../patches/borealis-desktop-keys.patch 2>/dev/null; then
    git -C library/borealis apply ../../patches/borealis-desktop-keys.patch
fi
[ -f build-mac/CMakeCache.txt ] || cmake -B build-mac -DPLATFORM_DESKTOP=ON -DCMAKE_BUILD_TYPE=Debug
cmake --build build-mac -j10
A=build-mac/VidFox.app/Contents
mkdir -p "$A/MacOS"
cp tools/mac/Info.plist "$A/Info.plist"
cp build-mac/VidFox "$A/MacOS/VidFox"
cd build-mac && exec ./VidFox.app/Contents/MacOS/VidFox "$@"
