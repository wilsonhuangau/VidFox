#!/bin/bash
# Rebuilds devkitPro's switch-ffmpeg 7.1 (same patches and options) with the extra protocols
# VidFox needs: https (portlibs ffmpeg has tls but no https, so mpv cannot open https URLs),
# crypto (AES-128 HLS) and data. TLS is mbedTLS, not tls.patch's libnx backend: the system ssl
# service allows ~8 connections per app, shared with curl (tls.patch is still applied for its
# getnameinfo fix). mbedTLS is our 3.6 build from tools/build_curl_switch.sh (TLS 1.3; run that
# first), not the portlibs' 2.28 (TLS 1.2 only). Output: library/ffmpeg-switch/{include,lib}, which CMakeLists.txt
# links ahead of the portlibs copy. Run from the repo root; uses the devkitpro/devkita64 image.
set -euo pipefail
cd "$(dirname "$0")/.."
docker run --rm -v "$PWD":/src -w /src devkitpro/devkita64 bash -euo pipefail -c '
  W=/src/build-ffmpeg; mkdir -p $W; cd $W
  if [ ! -d pp ]; then
    git clone -q --depth 1 --filter=blob:none --sparse https://github.com/devkitPro/pacman-packages.git pp
    (cd pp && git sparse-checkout set switch/ffmpeg)
  fi
  [ -f ffmpeg-7.1.tar.xz ] || curl -sSLO https://ffmpeg.org/releases/ffmpeg-7.1.tar.xz
  echo "40973d44970dbc83ef302b0609f2e74982be2d85916dd2ee7472d30678a7abe6  ffmpeg-7.1.tar.xz" | sha256sum -c -
  rm -rf ffmpeg-7.1 && tar xf ffmpeg-7.1.tar.xz && cd ffmpeg-7.1
  patch -Np1 -i ../pp/switch/ffmpeg/ffmpeg-7.1.patch >/dev/null
  patch -Np1 -i ../pp/switch/ffmpeg/tls.patch >/dev/null
  source /opt/devkitpro/switchvars.sh
  OUT=/src/library/ffmpeg-switch
  MBED=/src/library/mbedtls-switch
  [ -f $MBED/lib/libmbedtls.a ] || { echo "run tools/build_curl_switch.sh first"; exit 1; }
  # Our headers must come before switchvars.sh'"'"'s -I portlibs/include, which holds mbedTLS 2.28:
  # --extra-cflags lands after CPPFLAGS, so before this fix tls_mbedtls.c was compiled against
  # 2.28 struct layouts and linked with 3.6 (smaller ssl/x509 structs than 3.6 writes into: heap
  # corruption on every https connection, crashing in tls_close on seek; 2026-12-03).
  export CPPFLAGS="-I$MBED/include ${CPPFLAGS:-}"
  ./configure --prefix=$OUT --enable-gpl --enable-version3 --disable-shared --enable-static \
    --cross-prefix=aarch64-none-elf- --enable-cross-compile \
    --arch=aarch64 --cpu=cortex-a57 --target-os=horizon --enable-pic \
    --extra-cflags="-I$MBED/include -D__SWITCH__ -D_GNU_SOURCE -O2 -march=armv8-a -mtune=cortex-a57 -mtp=soft -fPIC -ftls-model=local-exec" \
    --extra-cxxflags="-I$MBED/include -D__SWITCH__ -D_GNU_SOURCE -O2 -march=armv8-a -mtune=cortex-a57 -mtp=soft -fPIC -ftls-model=local-exec" \
    --extra-ldflags="-fPIE -L$MBED/lib -L${PORTLIBS_PREFIX}/lib -L${DEVKITPRO}/libnx/lib" \
    --disable-runtime-cpudetect --disable-programs --disable-debug --disable-doc --disable-autodetect \
    --enable-asm --enable-neon \
    --disable-avdevice --disable-encoders --disable-muxers \
    --enable-swscale --enable-swresample --enable-network \
    --disable-protocols --enable-protocol=file,http,https,ftp,tcp,udp,rtmp,tls,httpproxy,crypto,data,hls \
    --enable-zlib --enable-bzlib --enable-libass --enable-libfreetype --enable-libfribidi --enable-libdav1d \
    --enable-mbedtls --enable-nvtegra > ../configure.log || { tail -30 ffbuild/config.log; exit 1; }
  grep -A3 "Enabled protocols" ../configure.log | head -5 || true
  make -j"$(nproc)" > ../make.log 2>&1
  make install > /dev/null
  rm -rf $OUT/share
'
ls library/ffmpeg-switch/lib
