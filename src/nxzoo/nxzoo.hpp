#pragma once
// NX Zoo shared module: online update from GitHub Releases, crash reports through the relay,
// moving data from a pre-rename folder. The same files are copied into every NX Zoo app
// (master copy: nx-zoo/shared/nxzoo, sync with nx-zoo/tools/sync-shared.sh); keep them the same.
#include <functional>
#include <string>
#include <vector>

namespace brls {
class Box;
class View;
}  // namespace brls

namespace nxzoo {

struct AppInfo {
    std::string id;       // "VidFox": GitHub repo name, NRO name, data folder name
    std::string title;    // "影狐": shown in dialogs
    std::string version;  // "0.3.0" (no leading v)
    std::string build;    // full label for reports, e.g. "0.3.0 (2026-12-03 10:00)"
    std::string dataDir;  // where nxzoo.json, the crash marker and logs live
    std::string nroPath;  // the running NRO (argv[0] on Switch, empty elsewhere); updates replace this file
    std::vector<std::string> logs;  // files under dataDir whose tail goes into crash reports
};

// ---- pure helpers (no network, no UI; covered by nx-zoo/shared/test) ----

// -1 / 0 / 1 for a < b / a == b / a > b. Accepts "v1.2.3", "1.2", "1.2.3-beta" (pre-release < release).
int compareVersions(const std::string& a, const std::string& b);
// Lower-case hex SHA-256 of a file ("" if it cannot be read).
std::string sha256File(const std::string& path);
std::string sha256Hex(const void* data, size_t len);
// Removes secrets before text leaves the console: query/JSON values of token, password, cookie,
// auth, key, sign...; Authorization/Cookie headers; IPv4 addresses (last two octets); user names
// in sdmc paths are kept. Long lines are cut.
std::string redact(const std::string& text);
// Drops raw memory from an Atmosphère crash report (hex dump rows could hold tokens or passwords).
std::string stripMemoryDumps(const std::string& report);
// Last `maxLines` lines of a file, each cut to `maxCols` bytes, redacted.
std::string tailFile(const std::string& path, size_t maxLines, size_t maxCols = 300);

// Moves a pre-rename data folder into the new one. Entries already present in newDir win; the
// old NRO (oldDir/oldNro) is deleted so hbmenu does not list two copies; oldDir is removed when
// empty. Safe to call every launch. Returns true if anything moved.
bool migrateLegacyDir(const std::string& oldDir, const std::string& newDir, const std::string& oldNro);
// The usual case: the app was renamed from oldId. Switch: sdmc:/switch/<oldId> -> sdmc:/switch/<newId>
// (and <oldId>.nro removed); desktop: ~/.<oldHome> -> ~/.<newHome>. Skipped when envVar is set.
void migrateRenamedApp(const char* envVar, const char* oldId, const char* newId, const char* oldHome,
                       const char* newHome);
// The NRO being run (hbloader passes its path as argv[0]); "" on desktop.
std::string nroPathFromArgs(int argc, char** argv);

// ---- lifecycle ----

// Call once the data folder exists, before anything that may crash: reads the crash marker left
// by an unclean previous run, starts a new one, installs the CPU exception handler (Switch).
void init(const AppInfo& info);
// Call right after createWindow: offers to upload a pending crash report, then (in the
// background, at most once a day, if enabled) checks GitHub for a newer release.
void onWindowReady();
// Call after the main loop: aborts update/report transfers (waits up to timeoutMs), installs a
// downloaded update over the NRO, removes the crash marker. Returns false if a transfer would
// not stop (then skip socketExit, like the apps' own HTTP shutdown).
bool shutdown(int timeoutMs);

// Desktop only: NXZOO_SCREENSHOT / NXZOO_KEYS scripted screenshots (see nxzoo_shot.cpp). Call after createWindow.
void screenshotScriptFromEnv();

// ---- settings ----

// Cells for a settings page: 检查更新 / 自动检查更新 / 崩溃后询问上传报告.
// The caller adds a header above them; the GitHub link belongs in the app's 关于 section (repoLabel()).
std::vector<brls::View*> settingsCells();
std::string repoUrl();    // https://github.com/<owner>/<id>
std::string repoLabel();  // github.com/<owner>/<id> (for display)

// ---- endpoints (set at build time; see CMake NXZOO_* definitions) ----
const char* githubOwner();
const char* crashEndpoint();

}  // namespace nxzoo
