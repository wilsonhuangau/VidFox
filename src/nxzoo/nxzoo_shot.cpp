// Desktop screenshot + scripted key presses for docs and UI tests (no-op on Switch and PS Vita). From NiuTV.
//   NXZOO_SCREENSHOT=<png> [NXZOO_SCREENSHOT_DELAY=<s>]        one shot, then exit
//   NXZOO_KEYS="down,a,wait:1500,shot:/tmp/x.png,b,quit" [NXZOO_KEYS_DELAY=<ms>]
#include <functional>
#include <string>

#include "nxzoo.hpp"

#include <cstdint>
#include <cstdio>
#include <cstdlib>
#include <vector>

#if !defined(__SWITCH__) && !defined(__PSV__)
#include <borealis.hpp>
#include <glad/glad.h>
#endif
#include <algorithm>

namespace nxzoo {

#if defined(__SWITCH__) || defined(__PSV__)
void screenshotScriptFromEnv() {}
#else

static uint32_t crc32(const uint8_t* p, size_t n, uint32_t crc = 0) {
    static uint32_t table[256];
    static bool init = false;
    if (!init) {
        for (uint32_t i = 0; i < 256; i++) {
            uint32_t c = i;
            for (int k = 0; k < 8; k++) c = (c & 1) ? 0xEDB88320u ^ (c >> 1) : c >> 1;
            table[i] = c;
        }
        init = true;
    }
    crc = ~crc;
    for (size_t i = 0; i < n; i++) crc = table[(crc ^ p[i]) & 0xFF] ^ (crc >> 8);
    return ~crc;
}

static void be32(std::vector<uint8_t>& v, uint32_t x) {
    for (int i = 3; i >= 0; i--) v.push_back((uint8_t)(x >> (8 * i)));
}

static void chunk(std::vector<uint8_t>& out, const char* type, const std::vector<uint8_t>& data) {
    be32(out, (uint32_t)data.size());
    std::vector<uint8_t> td(type, type + 4);
    td.insert(td.end(), data.begin(), data.end());
    out.insert(out.end(), td.begin(), td.end());
    be32(out, crc32(td.data(), td.size()));
}

static bool writePng(const std::string& path, const unsigned char* rgba, int w, int h) {
    // Raw scanlines (filter 0) wrapped in stored (uncompressed) deflate blocks.
    std::vector<uint8_t> raw;
    raw.reserve((size_t)(w * 4 + 1) * h);
    for (int y = 0; y < h; y++) {
        raw.push_back(0);
        raw.insert(raw.end(), rgba + (size_t)y * w * 4, rgba + (size_t)(y + 1) * w * 4);
    }
    std::vector<uint8_t> z = {0x78, 0x01};
    size_t pos = 0;
    while (pos < raw.size()) {
        size_t n = std::min<size_t>(65535, raw.size() - pos);
        bool last = pos + n == raw.size();
        z.push_back(last ? 1 : 0);
        z.push_back(n & 0xFF); z.push_back(n >> 8);
        z.push_back(~n & 0xFF); z.push_back((~n >> 8) & 0xFF);
        z.insert(z.end(), raw.begin() + pos, raw.begin() + pos + n);
        pos += n;
    }
    uint32_t a = 1, b = 0;
    for (uint8_t c : raw) { a = (a + c) % 65521; b = (b + a) % 65521; }
    be32(z, (b << 16) | a);

    std::vector<uint8_t> png = {0x89, 'P', 'N', 'G', 0x0D, 0x0A, 0x1A, 0x0A};
    std::vector<uint8_t> ihdr;
    be32(ihdr, (uint32_t)w);
    be32(ihdr, (uint32_t)h);
    ihdr.insert(ihdr.end(), {8, 6, 0, 0, 0});  // 8-bit RGBA
    chunk(png, "IHDR", ihdr);
    chunk(png, "IDAT", z);
    chunk(png, "IEND", {});
    FILE* f = fopen(path.c_str(), "wb");
    if (!f) return false;
    bool ok = fwrite(png.data(), 1, png.size(), f) == png.size();
    return fclose(f) == 0 && ok;
}

static bool grab(const std::string& path) {
    GLint vp[4] = {0, 0, 0, 0};
    glGetIntegerv(GL_VIEWPORT, vp);
    int w = vp[2], h = vp[3];
    if (w <= 0 || h <= 0) return false;
    std::vector<uint8_t> px((size_t)w * h * 4), flipped(px.size());
    glPixelStorei(GL_PACK_ALIGNMENT, 1);
    glBindFramebuffer(GL_FRAMEBUFFER, 0);
    // The loop callback runs right after the buffer swap: the frame just shown is the front buffer.
    glReadBuffer(GL_FRONT);
    glReadPixels(0, 0, w, h, GL_RGBA, GL_UNSIGNED_BYTE, px.data());
    for (int y = 0; y < h; y++)  // GL rows are bottom-up
        std::copy(px.begin() + (size_t)(h - 1 - y) * w * 4, px.begin() + (size_t)(h - y) * w * 4,
                  flipped.begin() + (size_t)y * w * 4);
    for (size_t i = 3; i < flipped.size(); i += 4) flipped[i] = 255;
    return writePng(path, flipped.data(), w, h);
}

namespace {
struct Pending {
    std::string path;
    int frames;
    std::function<void(bool)> done;
};
std::vector<Pending> g_pending;
bool g_hooked = false;
}  // namespace

namespace {
void screenshotRequest(const std::string& path, std::function<void(bool)> done) {
    g_pending.push_back({path, 3, std::move(done)});  // wait a few frames so animations settle
    if (g_hooked) return;
    g_hooked = true;
    // Runs after each frame is drawn and swapped.
    brls::Application::getRunLoopEvent()->subscribe([]() {
        for (size_t i = 0; i < g_pending.size();) {
            if (--g_pending[i].frames > 0) { i++; continue; }
            Pending p = g_pending[i];
            g_pending.erase(g_pending.begin() + i);
            bool ok = grab(p.path);
            brls::Logger::info("screenshot: {} {}", ok ? "saved" : "FAILED", p.path);
            if (p.done) p.done(ok);
        }
    });
}
}  // namespace

static void screenshotInstallFromEnv() {
    const char* path = getenv("NXZOO_SCREENSHOT");
    if (!path || !*path) return;
    double delay = getenv("NXZOO_SCREENSHOT_DELAY") ? atof(getenv("NXZOO_SCREENSHOT_DELAY")) : 2.0;
    std::string out = path;
    brls::Logger::info("screenshot: {} after {:.1f}s", out, delay);
    brls::delay((long)(delay * 1000), [out]() {
        screenshotRequest(out, [](bool ok) {
            fflush(stdout);
            exit(ok ? 0 : 3);
        });
    });
}

namespace {
std::vector<std::string> g_steps;
size_t g_step = 0;

bool keyFor(const std::string& k, brls::ControllerButton& b) {
    static const std::pair<const char*, brls::ControllerButton> m[] = {
        {"up", brls::BUTTON_NAV_UP},    {"down", brls::BUTTON_NAV_DOWN}, {"left", brls::BUTTON_NAV_LEFT},
        {"right", brls::BUTTON_NAV_RIGHT}, {"a", brls::BUTTON_A},        {"b", brls::BUTTON_B},
        {"x", brls::BUTTON_X},          {"y", brls::BUTTON_Y},           {"l", brls::BUTTON_LB},
        {"r", brls::BUTTON_RB},         {"zl", brls::BUTTON_LT},         {"zr", brls::BUTTON_RT},
        {"plus", brls::BUTTON_START},   {"minus", brls::BUTTON_BACK}};
    for (auto& e : m)
        if (k == e.first) { b = e.second; return true; }
    return false;
}

void runStep() {
    if (g_step >= g_steps.size()) return;
    std::string s = g_steps[g_step++];
    long next = 350;
    brls::ControllerButton b;
    if (s.rfind("wait:", 0) == 0) {
        next = atol(s.c_str() + 5);
    } else if (s.rfind("shot:", 0) == 0) {
        screenshotRequest(s.substr(5), [](bool) { brls::delay(50, runStep); });
        return;
    } else if (s == "quit") {
        brls::Logger::info("script: quit");
        fflush(stdout);
        exit(0);
    } else if (keyFor(s, b)) {
        brls::Logger::info("script: key {}", s);
        brls::Application::onControllerButtonPressed(b, false);
    } else {
        brls::Logger::warning("script: unknown step '{}'", s);
    }
    brls::delay(next, runStep);
}
}  // namespace

static void scriptInstallFromEnv() {
    const char* k = getenv("NXZOO_KEYS");
    if (!k || !*k) return;
    std::string all = k, cur;
    for (char c : all + ",") {
        if (c == ',') { if (!cur.empty()) g_steps.push_back(cur); cur.clear(); }
        else cur.push_back(c);
    }
    long delay = getenv("NXZOO_KEYS_DELAY") ? atol(getenv("NXZOO_KEYS_DELAY")) : 2500;
    brls::Logger::info("script: {} steps, starting in {} ms", g_steps.size(), delay);
    brls::delay(delay, runStep);
}

void screenshotScriptFromEnv() {
    screenshotInstallFromEnv();
    scriptInstallFromEnv();
}
#endif

}  // namespace nxzoo
