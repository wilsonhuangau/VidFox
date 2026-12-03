// NX Zoo shared module: pure helpers (versions, SHA-256, redaction, folder migration).
// No borealis, no curl: also built by nx-zoo/shared/test on the desktop.
#include <dirent.h>
#include <sys/stat.h>
#include <unistd.h>

#include <cctype>
#include <cstdint>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <deque>
#include <regex>
#include <string>
#include <vector>

#include "nxzoo.hpp"

namespace nxzoo {

// ---------------------------------------------------------------- versions

namespace {
struct Ver {
    std::vector<long> nums;
    std::string pre;  // text after '-', empty for a release
};

Ver parseVersion(std::string s) {
    Ver v;
    size_t i = 0;
    while (i < s.size() && !isdigit((unsigned char)s[i])) i++;  // "v1.2.3" -> "1.2.3"
    s = s.substr(i);
    size_t dash = s.find_first_of("-+");
    if (dash != std::string::npos) {
        if (s[dash] == '-') v.pre = s.substr(dash + 1);
        s = s.substr(0, dash);
    }
    long cur = 0;
    bool any = false;
    for (char c : s) {
        if (isdigit((unsigned char)c)) {
            cur = cur * 10 + (c - '0');
            any = true;
        } else if (c == '.') {
            v.nums.push_back(cur);
            cur = 0;
            any = false;
        } else break;
    }
    if (any || v.nums.empty()) v.nums.push_back(cur);
    while (v.nums.size() < 3) v.nums.push_back(0);
    return v;
}
}  // namespace

int compareVersions(const std::string& a, const std::string& b) {
    Ver x = parseVersion(a), y = parseVersion(b);
    size_t n = std::max(x.nums.size(), y.nums.size());
    for (size_t i = 0; i < n; i++) {
        long p = i < x.nums.size() ? x.nums[i] : 0, q = i < y.nums.size() ? y.nums[i] : 0;
        if (p != q) return p < q ? -1 : 1;
    }
    if (x.pre == y.pre) return 0;
    if (x.pre.empty()) return 1;   // 1.0.0 > 1.0.0-beta
    if (y.pre.empty()) return -1;
    return x.pre < y.pre ? -1 : 1;
}

// ---------------------------------------------------------------- SHA-256 (FIPS 180-4)

namespace {
struct Sha256 {
    uint32_t h[8] = {0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a,
                     0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19};
    uint8_t buf[64];
    size_t used = 0;
    uint64_t bits = 0;

    static uint32_t rotr(uint32_t x, int n) { return (x >> n) | (x << (32 - n)); }

    void block(const uint8_t* p) {
        static const uint32_t k[64] = {
            0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
            0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
            0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
            0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
            0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
            0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
            0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
            0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2};
        uint32_t w[64];
        for (int i = 0; i < 16; i++)
            w[i] = (uint32_t)p[i * 4] << 24 | (uint32_t)p[i * 4 + 1] << 16 | (uint32_t)p[i * 4 + 2] << 8 | p[i * 4 + 3];
        for (int i = 16; i < 64; i++) {
            uint32_t s0 = rotr(w[i - 15], 7) ^ rotr(w[i - 15], 18) ^ (w[i - 15] >> 3);
            uint32_t s1 = rotr(w[i - 2], 17) ^ rotr(w[i - 2], 19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16] + s0 + w[i - 7] + s1;
        }
        uint32_t a = h[0], b = h[1], c = h[2], d = h[3], e = h[4], f = h[5], g = h[6], hh = h[7];
        for (int i = 0; i < 64; i++) {
            uint32_t t1 = hh + (rotr(e, 6) ^ rotr(e, 11) ^ rotr(e, 25)) + ((e & f) ^ (~e & g)) + k[i] + w[i];
            uint32_t t2 = (rotr(a, 2) ^ rotr(a, 13) ^ rotr(a, 22)) + ((a & b) ^ (a & c) ^ (b & c));
            hh = g; g = f; f = e; e = d + t1; d = c; c = b; b = a; a = t1 + t2;
        }
        h[0] += a; h[1] += b; h[2] += c; h[3] += d; h[4] += e; h[5] += f; h[6] += g; h[7] += hh;
    }

    void update(const uint8_t* p, size_t n) {
        bits += (uint64_t)n * 8;
        while (n) {
            size_t take = std::min(n, sizeof(buf) - used);
            memcpy(buf + used, p, take);
            used += take; p += take; n -= take;
            if (used == 64) { block(buf); used = 0; }
        }
    }

    std::string hex() {
        uint64_t total = bits;
        uint8_t pad = 0x80;
        update(&pad, 1);
        uint8_t zero = 0;
        while (used != 56) update(&zero, 1);
        uint8_t len[8];
        for (int i = 0; i < 8; i++) len[i] = (uint8_t)(total >> (56 - 8 * i));
        update(len, 8);
        char out[65];
        for (int i = 0; i < 8; i++) snprintf(out + i * 8, 9, "%08x", h[i]);
        return std::string(out, 64);
    }
};
}  // namespace

std::string sha256Hex(const void* data, size_t len) {
    Sha256 s;
    s.update((const uint8_t*)data, len);
    return s.hex();
}

std::string sha256File(const std::string& path) {
    FILE* f = fopen(path.c_str(), "rb");
    if (!f) return "";
    Sha256 s;
    std::vector<uint8_t> buf(64 * 1024);
    size_t n;
    while ((n = fread(buf.data(), 1, buf.size(), f)) > 0) s.update(buf.data(), n);
    fclose(f);
    return s.hex();
}

// ---------------------------------------------------------------- redaction

std::string redact(const std::string& text) {
    static const char* kKeys = "(token|access_token|refresh_token|password|passwd|pass|pwd|secret|cookie|session|sid|auth|authorization|apikey|api_key|key|sign|signature|pair_code)";
    std::string s = text;
    // key=value in URLs / ini / logs
    s = std::regex_replace(s, std::regex(std::string("\\b") + kKeys + "=([^&\\s\"']+)", std::regex::icase), "$1=***");
    // "key": "value" in JSON
    s = std::regex_replace(s, std::regex(std::string("\"") + kKeys + "\"\\s*:\\s*\"[^\"]*\"", std::regex::icase),
                           "\"$1\":\"***\"");
    // HTTP headers
    s = std::regex_replace(s, std::regex("(Authorization|Cookie|Set-Cookie|X-Token)\\s*:\\s*[^\\r\\n]*", std::regex::icase),
                           "$1: ***");
    // Bearer tokens anywhere
    s = std::regex_replace(s, std::regex("Bearer\\s+[A-Za-z0-9._~+/=-]+", std::regex::icase), "Bearer ***");
    // IPv4: keep the first two octets (enough to tell LAN from internet)
    s = std::regex_replace(s, std::regex("\\b(\\d{1,3})\\.(\\d{1,3})\\.\\d{1,3}\\.\\d{1,3}\\b"), "$1.$2.x.x");
    return s;
}

std::string stripMemoryDumps(const std::string& report) {
    static const std::regex hexRow("^\\s*[0-9A-Fa-f]{8,16}:?\\s+([0-9A-Fa-f]{2}\\s+){8,}.*$");
    std::string out, line;
    size_t pos = 0;
    while (pos <= report.size()) {
        size_t nl = report.find('\n', pos);
        if (nl == std::string::npos) nl = report.size();
        line = report.substr(pos, nl - pos);
        pos = nl + 1;
        if (line.find("Dump") != std::string::npos || std::regex_match(line, hexRow)) continue;
        out += line + "\n";
        if (nl == report.size()) break;
    }
    return out;
}

std::string tailFile(const std::string& path, size_t maxLines, size_t maxCols) {
    FILE* f = fopen(path.c_str(), "rb");
    if (!f) return "";
    // Read at most the last 256 KiB; logs can be large.
    fseek(f, 0, SEEK_END);
    long size = ftell(f);
    long start = size > 256 * 1024 ? size - 256 * 1024 : 0;
    fseek(f, start, SEEK_SET);
    std::string data;
    data.resize((size_t)(size - start));
    size_t got = fread(&data[0], 1, data.size(), f);
    fclose(f);
    data.resize(got);
    std::deque<std::string> lines;
    size_t pos = 0;
    while (pos < data.size()) {
        size_t nl = data.find('\n', pos);
        if (nl == std::string::npos) nl = data.size();
        std::string line = data.substr(pos, nl - pos);
        if (!line.empty() && line.back() == '\r') line.pop_back();
        if (line.size() > maxCols) line = line.substr(0, maxCols) + "…";
        lines.push_back(line);
        if (lines.size() > maxLines) lines.pop_front();
        pos = nl + 1;
    }
    if (start > 0 && !lines.empty() && lines.size() == maxLines) {}  // first line may be partial; fine
    std::string out;
    for (auto& l : lines) out += l + "\n";
    return redact(out);
}

// ---------------------------------------------------------------- folder migration

namespace {
bool isDir(const std::string& p) {
    struct stat st;
    return stat(p.c_str(), &st) == 0 && S_ISDIR(st.st_mode);
}
bool exists(const std::string& p) {
    struct stat st;
    return stat(p.c_str(), &st) == 0;
}
void mkdirs(const std::string& path) {
    for (size_t i = 1; i <= path.size(); i++) {
        if (i == path.size() || path[i] == '/') {
            std::string part = path.substr(0, i);
            if (!part.empty() && part.back() != ':') mkdir(part.c_str(), 0777);
        }
    }
}
}  // namespace

bool migrateLegacyDir(const std::string& oldDir, const std::string& newDir, const std::string& oldNro) {
    if (oldDir.empty() || oldDir == newDir || !isDir(oldDir)) return false;
    mkdirs(newDir);
    bool moved = false;
    std::vector<std::string> names;
    if (DIR* d = opendir(oldDir.c_str())) {
        while (struct dirent* e = readdir(d)) {
            std::string n = e->d_name;
            if (n != "." && n != "..") names.push_back(n);
        }
        closedir(d);
    }
    for (auto& n : names) {
        std::string from = oldDir + "/" + n;
        if (!oldNro.empty() && n == oldNro) {
            remove(from.c_str());  // the pre-rename app itself
            continue;
        }
        std::string to = newDir + "/" + n;
        if (exists(to)) continue;  // the new folder wins
        if (rename(from.c_str(), to.c_str()) == 0) moved = true;
    }
    rmdir(oldDir.c_str());  // only succeeds when empty
    return moved;
}

void migrateRenamedApp(const char* envVar, const char* oldId, const char* newId, const char* oldHome,
                       const char* newHome) {
    const char* e = getenv(envVar);
    if (e && *e) return;
#ifdef __SWITCH__
    (void)oldHome;
    (void)newHome;
    migrateLegacyDir(std::string("sdmc:/switch/") + oldId, std::string("sdmc:/switch/") + newId,
                     std::string(oldId) + ".nro");
#elif defined(__PSV__)
    // The PS Vita builds came after the renames: nothing to move.
    (void)oldId, (void)newId, (void)oldHome, (void)newHome;
#else
    (void)oldId;
    (void)newId;
    const char* h = getenv("HOME");
    std::string home = h ? h : ".";
    migrateLegacyDir(home + "/." + oldHome, home + "/." + newHome, "");
#endif
}

std::string nroPathFromArgs(int argc, char** argv) {
    if (argc < 1 || !argv[0]) return "";
    std::string p = argv[0];
    if (p.size() > 4 && p.substr(p.size() - 4) == ".nro" && p.find(":/") != std::string::npos) return p;
    return "";
}

}  // namespace nxzoo
