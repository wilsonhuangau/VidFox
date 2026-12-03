// Rebuilt on every build (see CMakeLists.txt), so __DATE__/__TIME__ are the build time.
#include "app/version.hpp"

#include <cstdio>
#include <cstring>

#ifndef KZ_VERSION
#define KZ_VERSION "dev"
#endif

namespace kz {

const char* appVersion() { return KZ_VERSION; }

std::string versionLabel() {
    // __DATE__ is "Nov 22 2026", __TIME__ is "22:31:05".
    static const char* months = "JanFebMarAprMayJunJulAugSepOctNovDec";
    const char* d = __DATE__;
    char mon[4] = {d[0], d[1], d[2], 0};
    const char* hit = std::strstr(months, mon);
    int m = hit ? (int)(hit - months) / 3 + 1 : 0;
    int day = (d[4] == ' ' ? 0 : d[4] - '0') * 10 + (d[5] - '0');
    char buf[64];
    std::snprintf(buf, sizeof buf, "v%s · %02d-%02d %.5s", KZ_VERSION, m, day, __TIME__);
    return buf;
}

}  // namespace kz
