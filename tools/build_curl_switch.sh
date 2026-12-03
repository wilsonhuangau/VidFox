#!/bin/bash
# Builds mbedTLS 3.6 LTS and curl on top of it for the Switch.
#
# Why not devkitPro's switch-curl: its TLS goes through the system ssl service, which allows
# about 8 connections per app (mpv's included); past that every HTTPS request fails with
# "SSL connect error".
# Why not devkitPro's switch-mbedtls portlib: it is 2.28, which speaks TLS 1.2 only. Some
# sites now refuse TLS 1.2 (they answer "protocol version"), so the Switch needs TLS 1.3,
# which mbedTLS has since 3.6.
#
# Output: library/mbedtls-switch/{include,lib} and library/curl-switch/{include,lib}, linked
# ahead of the portlibs by CMakeLists.txt. Run from the repo root; uses the nxzoo-build image.
set -euo pipefail
cd "$(dirname "$0")/.."
CURL_VER=8.11.1
MBED_VER=3.6.8
docker run --rm -v "$PWD":/src -w /src nxzoo-build bash -euo pipefail -c '
  CV='"$CURL_VER"'
  MV='"$MBED_VER"'
  source /opt/devkitpro/switchvars.sh
  W=/src/build-curl; mkdir -p $W; cd $W

  # ---- mbedTLS ----
  MBED=/src/library/mbedtls-switch
  [ -f mbedtls-$MV.tar.bz2 ] || curl -sSLO https://github.com/Mbed-TLS/mbedtls/releases/download/mbedtls-$MV/mbedtls-$MV.tar.bz2
  rm -rf mbedtls-$MV && tar xf mbedtls-$MV.tar.bz2 && cd mbedtls-$MV
  # Switch config on top of the default one: kernel RNG as entropy (no /dev/urandom), pthread
  # locks (PSA key slots are shared by the HTTP worker threads), system tick as ms clock (TLS 1.3
  # ticket ages), no BSD net/timing modules. Appended to mbedtls_config.h itself so curl and the
  # app see exactly the same struct layouts as the library.
  cat >> include/mbedtls/mbedtls_config.h <<EOF

/* ---- Nintendo Switch (tools/build_curl_switch.sh) ---- */
#define MBEDTLS_NO_PLATFORM_ENTROPY
#define MBEDTLS_ENTROPY_HARDWARE_ALT
#define MBEDTLS_THREADING_C
#define MBEDTLS_THREADING_PTHREAD
#define MBEDTLS_PLATFORM_MS_TIME_ALT
#undef MBEDTLS_NET_C
#undef MBEDTLS_TIMING_C
EOF
  cat > library/entropy_switch.c <<EOF
#include <stddef.h>
#include <stdint.h>
#include <switch/kernel/random.h>
#include <switch/arm/counter.h>
int64_t mbedtls_ms_time(void) { return (int64_t)(armTicksToNs(armGetSystemTick()) / 1000000ULL); }
int mbedtls_hardware_poll(void *data, unsigned char *output, size_t len, size_t *olen) {
    (void)data;
    randomGet(output, len);
    *olen = len;
    return 0;
}
EOF
  MCFLAGS="$CFLAGS -O2 -I$DEVKITPRO/libnx/include"
  make -C library -j"$(nproc)" GEN_FILES= CC="$CC" AR="$AR" CFLAGS="$MCFLAGS" \
    libmbedcrypto.a libmbedx509.a libmbedtls.a > ../mbedtls-make.log 2>&1 || { tail -30 ../mbedtls-make.log; exit 1; }
  $CC $MCFLAGS -Iinclude -c library/entropy_switch.c -o library/entropy_switch.o
  $AR rcs library/libmbedcrypto.a library/entropy_switch.o
  rm -rf $MBED && mkdir -p $MBED/lib $MBED/include
  cp library/libmbed*.a $MBED/lib/
  cp -r include/mbedtls include/psa $MBED/include/
  grep -m1 "MBEDTLS_VERSION_STRING " include/mbedtls/build_info.h
  cd $W

  # ---- curl ----
  [ -f curl-$CV.tar.xz ] || curl -sSLO https://curl.se/download/curl-$CV.tar.xz
  rm -rf curl-$CV && tar xf curl-$CV.tar.xz && cd curl-$CV
  # Our headers first: the portlibs include dir also holds mbedTLS 2.28 headers.
  export CPPFLAGS="-I$MBED/include ${CPPFLAGS:-}"
  export LDFLAGS="-specs=${DEVKITPRO}/libnx/switch.specs ${LDFLAGS}"
  OUT=/src/library/curl-switch
  # libnx has socketpair() but no AF_UNIX: curl must not use it (it wakes threads with a pipe).
  ./configure --prefix=$OUT --host=aarch64-none-elf --disable-socketpair \
    --disable-shared --enable-static --disable-ipv6 --disable-unix-sockets \
    --disable-manual --disable-docs --disable-threaded-resolver --disable-ntlm \
    --disable-ldap --disable-ldaps --disable-rtsp --disable-dict --disable-telnet --disable-tftp \
    --disable-pop3 --disable-imap --disable-smtp --disable-gopher --disable-mqtt --disable-smb \
    --with-mbedtls=$MBED --with-zlib=$PORTLIBS_PREFIX \
    --without-libpsl --without-brotli --without-zstd --without-nghttp2 --without-libidn2 \
    --without-ca-bundle --without-ca-path > ../configure.log || { tail -40 config.log; exit 1; }
  sed -i "s|^#define HAVE_SOCKETPAIR 1|/* no AF_UNIX on the Switch */|" lib/curl_config.h
  grep -E "SSL:|SSL backends|Protocols:" ../configure.log || tail -20 ../configure.log
  make -j"$(nproc)" -C lib > ../make.log 2>&1 || { tail -30 ../make.log; exit 1; }
  rm -rf $OUT
  make -C lib install > /dev/null
  make -C include install > /dev/null
  make install-pkgconfigDATA > /dev/null
'
ls library/mbedtls-switch/lib library/curl-switch/lib
