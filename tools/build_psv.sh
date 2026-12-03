#!/bin/sh
# PS Vita build: the Rust core in the nxzoo-build image (nightly, -Zbuild-std), then the app in
# wiliwili's PSV builder image (vitasdk). Output: build-psv/VidFox.vpk
set -e
cd "$(dirname "$0")/.."
docker run --rm -v "$PWD":/src -v nxzoo-cargo:/opt/cargo/registry -w /src/rust nxzoo-build \
  cargo build --release -Zbuild-std=core,alloc --target armv7-sony-vita-newlibeabihf
docker run --rm --platform linux/amd64 -v "$PWD":/src xfangfang/wiliwili_psv_builder:latest \
  "cmake -B build-psv -G Ninja -DPLATFORM_PSV=ON -DUSE_SYSTEM_SDL2=ON -DCMAKE_BUILD_TYPE=Release && cmake --build build-psv -- -k 0"
