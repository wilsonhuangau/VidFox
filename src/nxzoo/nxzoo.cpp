// NX Zoo shared module: crash capture, crash report upload, online update, settings cells.
// See nxzoo.hpp. Network work runs on one background thread at a time; UI work goes through
// brls::sync. Never uses thread_local (crashes on libnx worker threads).
#include <curl/curl.h>
#include <dirent.h>
#include <fcntl.h>
#include <sys/stat.h>
#include <unistd.h>

#include <atomic>
#include <cstdarg>
#include <borealis.hpp>
#include <chrono>
#include <cstdio>
#include <cstring>
#include <ctime>
#include <fstream>
#include <mutex>
#include <nlohmann/json.hpp>
#include <sstream>
#include <thread>

#include "nxzoo.hpp"

#ifdef __SWITCH__
#include <switch.h>
#endif

#ifndef NXZOO_GITHUB_OWNER
#define NXZOO_GITHUB_OWNER "wilsonhuangau"
#endif
#ifndef NXZOO_CRASH_ENDPOINT
#define NXZOO_CRASH_ENDPOINT "https://nxzoo-crash.wilsonhuangau.workers.dev/v1/report"
#endif

using json = nlohmann::json;

namespace nxzoo {

const char* githubOwner() { return NXZOO_GITHUB_OWNER; }
const char* crashEndpoint() { return NXZOO_CRASH_ENDPOINT; }

// Platform shown in the User-Agent, and the release asset this build installs from.
static std::string platformLabel() {
#ifdef __SWITCH__
    return "Nintendo Switch";
#elif defined(__PSV__)
    return "PS Vita";
#elif defined(__APPLE__)
    return "macOS";
#else
    return "desktop";
#endif
}
static std::string packageExt() {
#ifdef __PSV__
    return ".vpk";
#else
    return ".nro";
#endif
}

namespace {

AppInfo g_app;
std::mutex g_mu;  // guards g_cfg and g_pending*
json g_cfg;

std::atomic<bool> g_stop{false};
std::atomic<int> g_busy{0};
std::string g_pendingUpdate;   // verified download waiting to replace the NRO
std::string g_pendingReport;   // JSON body of a crash report not yet sent
long g_markerStart = 0;        // start time of the previous run if it did not end cleanly

std::string path(const std::string& rel) { return g_app.dataDir + "/" + rel; }

// ------------------------------------------------------------ config (nxzoo.json)

void loadConfig() {
    std::ifstream f(path("nxzoo.json"));
    json j = json::parse(f, nullptr, false);
    g_cfg = j.is_object() ? j : json::object();
    if (!g_cfg.contains("autoUpdate")) g_cfg["autoUpdate"] = true;
    if (!g_cfg.contains("crashPrompt")) g_cfg["crashPrompt"] = true;
}

void saveConfig() {
    std::string tmp = path("nxzoo.json.tmp");
    {
        std::ofstream f(tmp, std::ios::trunc);
        f << g_cfg.dump(2);
    }
    remove(path("nxzoo.json").c_str());
    rename(tmp.c_str(), path("nxzoo.json").c_str());
}

template <class T>
T cfg(const char* key, T def) {
    std::lock_guard<std::mutex> l(g_mu);
    return g_cfg.value(key, def);
}

template <class T>
void setCfg(const char* key, T v) {
    std::lock_guard<std::mutex> l(g_mu);
    g_cfg[key] = v;
    saveConfig();
}

std::string readFile(const std::string& p) {
    std::ifstream f(p, std::ios::binary);
    std::stringstream ss;
    ss << f.rdbuf();
    return ss.str();
}

// ------------------------------------------------------------ crash capture (Switch)

#ifdef __SWITCH__
uintptr_t g_modBase = 0, g_modEnd = 0;
char g_crashPath[512];

void findModule() {
    MemoryInfo mi;
    u32 pi;
    if (R_SUCCEEDED(svcQueryMemory(&mi, &pi, (u64)(uintptr_t)&findModule))) {
        g_modBase = mi.addr;
        // text, rodata and data follow each other; walk until the mapping is no longer ours.
        u64 a = mi.addr + mi.size;
        g_modEnd = a;
        for (int i = 0; i < 4; i++) {
            if (R_FAILED(svcQueryMemory(&mi, &pi, a)) || mi.type == MemType_Unmapped) break;
            if (mi.type != MemType_CodeStatic && mi.type != MemType_CodeMutable) break;
            a = mi.addr + mi.size;
            g_modEnd = a;
        }
    }
}

void putLine(int fd, const char* fmt, ...) __attribute__((format(printf, 2, 3)));
void putLine(int fd, const char* fmt, ...) {
    static char buf[256];
    va_list ap;
    va_start(ap, fmt);
    int n = vsnprintf(buf, sizeof(buf), fmt, ap);
    va_end(ap);
    if (n > 0) write(fd, buf, (size_t)std::min(n, (int)sizeof(buf) - 1));
}

const char* descName(u32 d) {
    switch (d) {
        case ThreadExceptionDesc_InstructionAbort: return "Instruction Abort";
        case ThreadExceptionDesc_MisalignedPC: return "Misaligned PC";
        case ThreadExceptionDesc_MisalignedSP: return "Misaligned SP";
        case ThreadExceptionDesc_SError: return "SError";
        case ThreadExceptionDesc_BadSVC: return "Bad SVC";
        case ThreadExceptionDesc_Trap: return "Trap";
        case ThreadExceptionDesc_Other: return "Data Abort / Other";
        default: return "Unknown";
    }
}

bool inModule(u64 a) { return a >= g_modBase && a < g_modEnd; }
#endif

}  // namespace
}  // namespace nxzoo

#ifdef __SWITCH__
// libnx calls this on its own stack for CPU exceptions in our threads. It writes a short report
// with module-relative addresses (symbolize against the release .elf), then returns so libnx
// breaks and Atmosphère still writes its own crash report.
extern "C" {
alignas(16) u8 __nx_exception_stack[0x4000];
u64 __nx_exception_stack_size = sizeof(__nx_exception_stack);

void __libnx_exception_handler(ThreadExceptionDump* ctx) {
    using namespace nxzoo;
    int fd = open(g_crashPath, O_WRONLY | O_CREAT | O_TRUNC, 0644);
    if (fd < 0) return;
    // Which build crashed: offsets only make sense against that build's .elf.
    putLine(fd, "app: %s %s\n", g_app.id.c_str(), g_app.build.c_str());
    putLine(fd, "exception: %s (0x%x)\n", descName(ctx->error_desc), ctx->error_desc);
    putLine(fd, "module: 0x%lx-0x%lx\n", (unsigned long)g_modBase, (unsigned long)g_modEnd);
    u64 pc = ctx->pc.x, lr = ctx->lr.x;
    putLine(fd, "pc: %s+0x%lx\n", inModule(pc) ? "app" : "ext", (unsigned long)(inModule(pc) ? pc - g_modBase : pc));
    putLine(fd, "lr: %s+0x%lx\n", inModule(lr) ? "app" : "ext", (unsigned long)(inModule(lr) ? lr - g_modBase : lr));
    putLine(fd, "far: 0x%lx  esr: 0x%x  sp: 0x%lx\n", (unsigned long)ctx->far.x, ctx->esr, (unsigned long)ctx->sp.x);
    // Frame-pointer walk; stop at the first frame that does not look like ours.
    u64 fp = ctx->fp.x;
    putLine(fd, "backtrace:\n");
    for (int i = 0; i < 24 && fp && (fp & 0xF) == 0; i++) {
        MemoryInfo mi;
        u32 pi;
        if (R_FAILED(svcQueryMemory(&mi, &pi, fp)) || !(mi.perm & Perm_R)) break;
        u64 next = ((u64*)fp)[0], ret = ((u64*)fp)[1];
        if (!ret) break;
        putLine(fd, "  #%02d %s+0x%lx\n", i, inModule(ret) ? "app" : "ext",
                (unsigned long)(inModule(ret) ? ret - g_modBase : ret));
        if (next <= fp) break;
        fp = next;
    }
    close(fd);
}
}
#endif

namespace nxzoo {
namespace {

// ------------------------------------------------------------ networking

size_t onBody(char* p, size_t s, size_t n, void* u) {
    ((std::string*)u)->append(p, s * n);
    return s * n;
}
size_t onFile(char* p, size_t s, size_t n, void* u) { return fwrite(p, s, n, (FILE*)u) * s; }

struct Progress {
    std::function<void(curl_off_t, curl_off_t)> cb;
};
int onProgress(void* u, curl_off_t total, curl_off_t now, curl_off_t, curl_off_t) {
    if (g_stop) return 1;
    auto* p = (Progress*)u;
    if (p && p->cb) p->cb(now, total);
    return 0;
}

CURL* easy(const std::string& url, long timeoutSec) {
    CURL* c = curl_easy_init();
    if (!c) return nullptr;
    curl_easy_setopt(c, CURLOPT_URL, url.c_str());
    curl_easy_setopt(c, CURLOPT_FOLLOWLOCATION, 1L);
    curl_easy_setopt(c, CURLOPT_MAXREDIRS, 5L);
    curl_easy_setopt(c, CURLOPT_CONNECTTIMEOUT, 15L);
    curl_easy_setopt(c, CURLOPT_TIMEOUT, timeoutSec);
    curl_easy_setopt(c, CURLOPT_NOSIGNAL, 1L);
    curl_easy_setopt(c, CURLOPT_USERAGENT, (g_app.id + "/" + g_app.version + " (" + platformLabel() + "; NX Zoo)").c_str());
    curl_easy_setopt(c, CURLOPT_NOPROGRESS, 0L);
    curl_easy_setopt(c, CURLOPT_XFERINFOFUNCTION, onProgress);
    curl_easy_setopt(c, CURLOPT_XFERINFODATA, nullptr);
#ifdef __SWITCH__
    // Downloads replace the app itself: always verify (bundled Mozilla CA list).
    curl_easy_setopt(c, CURLOPT_CAINFO, "romfs:/nxzoo/cacert.pem");
#elif defined(__PSV__)
    curl_easy_setopt(c, CURLOPT_CAINFO, "app0:resources/nxzoo/cacert.pem");
#endif
    curl_easy_setopt(c, CURLOPT_SSL_VERIFYPEER, 1L);
    curl_easy_setopt(c, CURLOPT_SSL_VERIFYHOST, 2L);
    return c;
}

struct Resp {
    long status = 0;
    std::string body, error;
    bool ok() const { return error.empty() && status >= 200 && status < 300; }
};

Resp request(const std::string& url, const std::string& postJson = "", long timeoutSec = 20) {
    Resp r;
    CURL* c = easy(url, timeoutSec);
    if (!c) {
        r.error = "curl init";
        return r;
    }
    struct curl_slist* h = nullptr;
    h = curl_slist_append(h, "Accept: application/vnd.github+json, application/json");
    if (!postJson.empty()) {
        h = curl_slist_append(h, "Content-Type: application/json");
        curl_easy_setopt(c, CURLOPT_POSTFIELDS, postJson.c_str());
        curl_easy_setopt(c, CURLOPT_POSTFIELDSIZE, (long)postJson.size());
    }
    curl_easy_setopt(c, CURLOPT_HTTPHEADER, h);
    curl_easy_setopt(c, CURLOPT_WRITEFUNCTION, onBody);
    curl_easy_setopt(c, CURLOPT_WRITEDATA, &r.body);
    CURLcode rc = curl_easy_perform(c);
    if (rc != CURLE_OK) r.error = curl_easy_strerror(rc);
    curl_easy_getinfo(c, CURLINFO_RESPONSE_CODE, &r.status);
    curl_slist_free_all(h);
    curl_easy_cleanup(c);
    return r;
}

bool download(const std::string& url, const std::string& to, std::function<void(curl_off_t, curl_off_t)> progress,
              std::string* err) {
    FILE* f = fopen(to.c_str(), "wb");
    if (!f) {
        *err = "无法写入 " + to;
        return false;
    }
    CURL* c = easy(url, 600);
    Progress p{std::move(progress)};
    curl_easy_setopt(c, CURLOPT_XFERINFODATA, &p);
    curl_easy_setopt(c, CURLOPT_WRITEFUNCTION, onFile);
    curl_easy_setopt(c, CURLOPT_WRITEDATA, f);
    CURLcode rc = curl_easy_perform(c);
    long status = 0;
    curl_easy_getinfo(c, CURLINFO_RESPONSE_CODE, &status);
    curl_easy_cleanup(c);
    fclose(f);
    if (rc != CURLE_OK || status != 200) {
        *err = rc != CURLE_OK ? curl_easy_strerror(rc) : "HTTP " + std::to_string(status);
        remove(to.c_str());
        return false;
    }
    return true;
}

// Runs `job` on a background thread (one at a time). libnx cannot detach threads, so finished
// thread objects are joined by the next run() or by shutdown().
std::thread* g_worker = nullptr;
void run(std::function<void()> job) {
    if (g_busy.load() > 0 || g_stop) return;
    if (g_worker) {
        g_worker->join();
        delete g_worker;
        g_worker = nullptr;
    }
    g_busy++;
    g_worker = new std::thread([job] {
        job();
        g_busy--;
    });
}

void notify(const std::string& text) {
    brls::sync([text] { brls::Application::notify(text); });
}

void dialog(const std::string& text, std::vector<std::pair<std::string, std::function<void()>>> buttons) {
    brls::sync([text, buttons] {
        auto* d = new brls::Dialog(text);
        for (auto& b : buttons) {
            auto fn = b.second;
            d->addButton(b.first, [fn] {
                if (fn) fn();
            });
        }
        d->open();
    });
}

// ------------------------------------------------------------ crash reports

std::string platformName() {
#ifdef __SWITCH__
    return "switch";
#elif defined(__PSV__)
    return "psvita";
#elif defined(__APPLE__)
    return "macos";
#else
    return "desktop";
#endif
}

std::string firmware() {
#ifdef __SWITCH__
    u32 v = hosversionGet();
    char b[48];
    snprintf(b, sizeof(b), "%u.%u.%u%s", HOSVER_MAJOR(v), HOSVER_MINOR(v), HOSVER_MICRO(v),
             hosversionIsAtmosphere() ? " (Atmosphère)" : "");
    return b;
#else
    return "";
#endif
}

// Newest Atmosphère crash report written after `since` (unix seconds), or "".
std::string atmosphereReport(long since) {
#ifdef __SWITCH__
    const char* dir = "sdmc:/atmosphere/crash_reports";
    std::string best;
    long bestT = 0;
    if (DIR* d = opendir(dir)) {
        while (struct dirent* e = readdir(d)) {
            std::string n = e->d_name;
            if (n.size() < 5 || n.substr(n.size() - 4) != ".log") continue;
            long t = atol(n.c_str());  // "<unix seconds>_<program id>.log"
            if (t >= since - 5 && t > bestT) {
                bestT = t;
                best = std::string(dir) + "/" + n;
            }
        }
        closedir(d);
    }
    return best.empty() ? "" : stripMemoryDumps(tailFile(best, 400, 200));
#else
    (void)since;
    return "";
#endif
}

std::string firstLineWith(const std::string& text, const char* key) {
    size_t p = text.find(key);
    if (p == std::string::npos) return "";
    size_t e = text.find('\n', p);
    return text.substr(p, e == std::string::npos ? std::string::npos : e - p);
}

// Builds the report for an unclean previous run, or "" if there is nothing worth sending.
std::string buildReport() {
    std::string own = readFile(path("crash_last.txt"));
    std::string ams = g_markerStart ? atmosphereReport(g_markerStart) : "";
    if (own.empty() && ams.empty()) return "";  // closed from HOME / power loss: not a crash
    json j;
    j["app"] = g_app.id;
    j["version"] = g_app.version;
    j["build"] = g_app.build;
    j["platform"] = platformName();
    j["firmware"] = firmware();
    std::string where = firstLineWith(own, "pc:");
    std::string what = firstLineWith(own, "exception:");
    j["summary"] = what.empty() ? "崩溃（见 Atmosphère 报告）" : what + (where.empty() ? "" : "，" + where);
    j["fingerprint"] = sha256Hex((g_app.id + g_app.version + where + firstLineWith(own, "lr:")).data(),
                                 g_app.id.size() + g_app.version.size() + where.size() + firstLineWith(own, "lr:").size())
                           .substr(0, 16);
    j["crash"] = own;
    j["atmosphere"] = ams;
    std::string logs;
    for (auto& l : g_app.logs) {
        std::string t = tailFile(path(l), 150);
        if (!t.empty()) logs += "==> " + l + " <==\n" + t + "\n";
    }
    j["log"] = logs;
    return j.dump();
}

void clearCrashFiles() {
    remove(path("crash_last.txt").c_str());
    std::lock_guard<std::mutex> l(g_mu);
    g_pendingReport.clear();
}

void sendReport() {
    std::string body;
    {
        std::lock_guard<std::mutex> l(g_mu);
        body = g_pendingReport;
    }
    if (body.empty()) return;
    run([body] {
        Resp r = request(crashEndpoint(), body, 30);
        if (r.ok()) {
            json j = json::parse(r.body, nullptr, false);
            std::string num = j.is_object() && j.contains("number") ? "#" + std::to_string(j.value("number", 0)) : "";
            clearCrashFiles();
            notify("崩溃报告已提交 " + num + "，感谢反馈");
        } else {
            notify("崩溃报告上传失败：" + (r.error.empty() ? "HTTP " + std::to_string(r.status) : r.error) +
                   "（下次启动会再问）");
        }
    });
}

void offerReport() {
    std::string preview;
    {
        std::lock_guard<std::mutex> l(g_mu);
        if (g_pendingReport.empty()) return;
        json j = json::parse(g_pendingReport, nullptr, false);
        preview = j.value("summary", "");
    }
    dialog(g_app.title + " 上次运行时意外退出。\n\n" + preview +
               "\n\n上传崩溃报告可以帮助修复问题。报告只含版本、系统版本、崩溃位置和最近的日志，"
               "已去掉密码、令牌和完整 IP，并会公开在 GitHub Issues。",
           {{"不上传", [] { clearCrashFiles(); }},
            {"不再询问", [] { clearCrashFiles(); setCfg("crashPrompt", false); }},
            {"上传", [] { sendReport(); }}});
}

// ------------------------------------------------------------ updates

struct Release {
    std::string tag, notes, url, digest, error;
    long long size = 0;
};

Release latestRelease() {
    Release rel;
    Resp r = request(std::string("https://api.github.com/repos/") + githubOwner() + "/" + g_app.id + "/releases/latest");
    if (!r.ok()) {
        rel.error = r.error.empty() ? "HTTP " + std::to_string(r.status) : r.error;
        return rel;
    }
    json j = json::parse(r.body, nullptr, false);
    if (!j.is_object()) {
        rel.error = "无法解析版本信息";
        return rel;
    }
    rel.tag = j.value("tag_name", "");
    rel.notes = j.value("body", "");
    for (auto& a : j.value("assets", json::array())) {
        if (a.value("name", "") == g_app.id + packageExt()) {
            rel.url = a.value("browser_download_url", "");
            rel.size = a.value("size", 0LL);
            std::string d = a.value("digest", "");  // "sha256:<hex>"
            if (d.rfind("sha256:", 0) == 0) rel.digest = d.substr(7);
        }
    }
    if (rel.url.empty()) rel.error = "这个版本没有 " + g_app.id + packageExt();
    return rel;
}

std::string shortNotes(const std::string& md) {
    std::string out;
    std::istringstream in(md);
    std::string line;
    int n = 0;
    while (std::getline(in, line) && n < 8) {
        if (!line.empty() && line.back() == '\r') line.pop_back();
        if (line.empty() || line.rfind("#", 0) == 0) continue;
        out += line + "\n";
        n++;
    }
    return out;
}

void downloadUpdate(Release rel) {
    run([rel] {
#ifdef __PSV__
        // A VPK cannot replace itself: download it next to the data and let VitaShell install it.
        std::string part = path(g_app.id + "-" + rel.tag + ".vpk");
#else
        if (g_app.nroPath.empty()) {
            notify("桌面版请到 GitHub 下载新版本：" + repoUrl());
            return;
        }
        std::string part = g_app.nroPath + ".new";
#endif
        std::string err;
        int lastPct = -1;
        bool ok = download(rel.url, part,
                           [&](curl_off_t now, curl_off_t total) {
                               if (total <= 0) return;
                               int pct = (int)(now * 100 / total) / 25 * 25;
                               if (pct != lastPct && pct > 0 && pct < 100) {
                                   lastPct = pct;
                                   notify("正在下载 " + rel.tag + "：" + std::to_string(pct) + "%");
                               }
                           },
                           &err);
        if (ok) {
            struct stat st;
            if (stat(part.c_str(), &st) != 0 || (rel.size && st.st_size != rel.size)) {
                ok = false;
                err = "文件大小不对";
            } else if (!rel.digest.empty() && sha256File(part) != rel.digest) {
                ok = false;
                err = "校验失败（SHA-256 不一致）";
            }
            if (!ok) remove(part.c_str());
        }
        if (!ok) {
            notify("更新下载失败：" + err);
            return;
        }
#ifdef __PSV__
        dialog(rel.tag + " 已下载并校验通过：\n" + part + "\n\n退出后用 VitaShell 打开这个文件安装。",
               {{"稍后", nullptr}, {"现在退出", [] { brls::Application::quit(); }}});
        return;
#endif
        {
            std::lock_guard<std::mutex> l(g_mu);
            g_pendingUpdate = part;
        }
        dialog(rel.tag + " 已下载并校验通过，退出 " + g_app.title + " 后生效。",
               {{"稍后", nullptr}, {"现在退出", [] { brls::Application::quit(); }}});
    });
}

void checkForUpdate(bool manual) {
    run([manual] {
        Release rel = latestRelease();
        setCfg("lastCheck", (long)time(nullptr));
        if (!rel.error.empty()) {
            if (manual) notify("检查更新失败：" + rel.error);
            return;
        }
        if (compareVersions(rel.tag, g_app.version) <= 0) {
            if (manual) notify("已是最新版本 " + g_app.version);
            return;
        }
        if (!manual && cfg<std::string>("skipVersion", "") == rel.tag) return;
        std::string tag = rel.tag;
        dialog("发现新版本 " + rel.tag + "（当前 " + g_app.version + "）\n\n" + shortNotes(rel.notes),
               {{"以后再说", nullptr},
                {"跳过此版本", [tag] { setCfg("skipVersion", tag); }},
                {"下载更新", [rel] { downloadUpdate(rel); }}});
    });
}

bool applyUpdate() {
    std::string part;
    {
        std::lock_guard<std::mutex> l(g_mu);
        part = g_pendingUpdate;
    }
    if (part.empty()) return false;
#ifdef __SWITCH__
    romfsExit();  // the romfs is read from the NRO file; close it before replacing the file
#endif
    std::string old = g_app.nroPath + ".old";
    remove(old.c_str());
    if (rename(g_app.nroPath.c_str(), old.c_str()) != 0) return false;
    if (rename(part.c_str(), g_app.nroPath.c_str()) != 0) {
        rename(old.c_str(), g_app.nroPath.c_str());
        return false;
    }
    remove(old.c_str());
    return true;
}

}  // namespace

std::string repoUrl() { return std::string("https://github.com/") + githubOwner() + "/" + g_app.id; }
std::string repoLabel() { return std::string("github.com/") + githubOwner() + "/" + g_app.id; }

void init(const AppInfo& info) {
    g_app = info;
    loadConfig();
    // A marker left over from the previous run means it did not reach shutdown().
    std::string marker = readFile(path(".running"));
    g_markerStart = marker.empty() ? 0 : atol(marker.c_str());
    if (FILE* f = fopen(path(".running").c_str(), "w")) {
        fprintf(f, "%ld %s\n", (long)time(nullptr), g_app.version.c_str());
        fclose(f);
    }
    // A stale download from a run that never quit cleanly is not trusted.
    if (!g_app.nroPath.empty()) remove((g_app.nroPath + ".new").c_str());
#ifdef __SWITCH__
    snprintf(g_crashPath, sizeof(g_crashPath), "%s", path("crash_last.txt").c_str());
    findModule();
#endif
    std::string report = buildReport();
    std::lock_guard<std::mutex> l(g_mu);
    g_pendingReport = report;
}

void onWindowReady() {
    bool hasReport;
    {
        std::lock_guard<std::mutex> l(g_mu);
        hasReport = !g_pendingReport.empty();
    }
    if (hasReport) {
        if (cfg("crashPrompt", true)) offerReport();
        else clearCrashFiles();
    }
    long last = cfg("lastCheck", 0L);
    if (cfg("autoUpdate", true) && time(nullptr) - last > 20 * 3600) {
        // Let the first screen load before using the network.
        std::thread* t = new std::thread([] {
            for (int i = 0; i < 50 && !g_stop; i++) std::this_thread::sleep_for(std::chrono::milliseconds(100));
            if (!g_stop) brls::sync([] { checkForUpdate(false); });
        });
        (void)t;  // leaked on purpose: tiny, ends after 5 s
    }
}

bool shutdown(int timeoutMs) {
    g_stop = true;
    bool stopped = true;
    for (int waited = 0; g_busy.load() > 0; waited += 20) {
        if (waited >= timeoutMs) {
            stopped = false;
            break;
        }
        std::this_thread::sleep_for(std::chrono::milliseconds(20));
    }
    if (stopped && g_worker) {
        g_worker->join();
        delete g_worker;
        g_worker = nullptr;
    }
    if (applyUpdate()) brls::Logger::info("nxzoo: update installed");
    remove(path(".running").c_str());
    return stopped;
}

std::vector<brls::View*> settingsCells() {
    std::vector<brls::View*> out;

    auto* check = new brls::DetailCell();
    check->setText("检查更新");
    check->setDetailText("当前 " + g_app.version);
    check->registerClickAction([](brls::View*) {
        brls::Application::notify("正在检查更新…");
        checkForUpdate(true);
        return true;
    });
    out.push_back(check);

    auto* autoUp = new brls::BooleanCell();
    autoUp->init("自动检查更新", cfg("autoUpdate", true), [](bool on) { setCfg("autoUpdate", on); });
    out.push_back(autoUp);

    auto* crash = new brls::BooleanCell();
    crash->init("崩溃后询问是否上传报告", cfg("crashPrompt", true), [](bool on) { setCfg("crashPrompt", on); });
    out.push_back(crash);

    return out;
}

}  // namespace nxzoo
