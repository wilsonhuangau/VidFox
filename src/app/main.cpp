#include <libxml/parser.h>

#include <borealis.hpp>
#include <cstdlib>
#include <cstring>

#include "app/activities.hpp"
#include "app/exit_guard.hpp"
#include "app/power_log.hpp"
#include "app/session.hpp"
#include "app/uitest.hpp"
#include "app/version.hpp"
#include "app/video_view.hpp"
#include "core/anime.hpp"
#include "core/download.hpp"
#include "core/favorites.hpp"
#include "core/history.hpp"
#include "core/rule.hpp"
#include "core/storage.hpp"
#include "core/threads.hpp"
#include "core/rust.hpp"
#include "host/host.hpp"
#include "nxzoo/nxzoo.hpp"

#ifdef __SWITCH__
#include <switch.h>
#elif defined(__PSV__)
#include <psp2/kernel/processmgr.h>
extern "C" {
// Extended memory mode (ATTRIBUTE2=12 in CMakeLists): newlib's heap, the default pthread stack and
// the libc heap that the GLES driver allocates from. After wiliwili's PSV build.
unsigned int _newlib_heap_size_user = 220 * 1024 * 1024;
unsigned int _pthread_stack_default_user = 2 * 1024 * 1024;
unsigned int sceLibcHeapSize = 24 * 1024 * 1024;
}
#else
#include <GLFW/glfw3.h>
#endif

// No rules ship with the app; the user downloads them from a repository they choose (设置 →
// 规则). Desktop testing can point KAZUMI_NX_RULES at a folder of rule files.
static std::string bundledRulesDir() {
#if defined(__SWITCH__) || defined(__PSV__)
    return "";
#else
    const char* env = getenv("KAZUMI_NX_RULES");
    return env ? env : "";
#endif
}

int main(int argc, char* argv[]) {
    // Renamed from KazumiNX: move its data folder before anything opens files.
    nxzoo::migrateRenamedApp("VIDFOX_HOME", "KazumiNX", "VidFox", "kazumi-nx", "vidfox");
    std::string autoSearch;
    for (int i = 1; i < argc; i++) {
        if (strcmp(argv[i], "-d") == 0) brls::Logger::setLogLevel(brls::LogLevel::LOG_DEBUG);
        else if (strcmp(argv[i], "-s") == 0 && i + 1 < argc) autoSearch = argv[++i];  // desktop testing
    }

#if defined(__SWITCH__) || defined(__PSV__)
    // No console on the Switch: keep a log on the SD card (flushed per line) so a crash
    // report can be matched to the last step that ran.
    kz::makeDirs(kz::dataRoot());
    // Keep the previous run's log: after a crash the user usually relaunches right away,
    // which would otherwise overwrite the steps that led to it.
    remove(kz::dataPath("log_prev.txt").c_str());
    rename(kz::dataPath("log.txt").c_str(), kz::dataPath("log_prev.txt").c_str());
    if (FILE* lf = fopen(kz::dataPath("log.txt").c_str(), "w")) {
        // One write per line: borealis never flushes on the Switch, so a crash used to lose the last
        // few KB (and a short run all of it), which is exactly the part a crash report needs.
        setvbuf(lf, nullptr, _IOLBF, 4096);
        brls::Logger::setLogOutput(lf);
        brls::Logger::setLogLevel(brls::LogLevel::LOG_DEBUG);
    }
#ifdef __SWITCH__
    brls::Logger::info("VidFox {} start, applet type {}", kz::versionLabel(), (int)appletGetAppletType());
#else
    brls::Logger::info("VidFox {} start (PS Vita)", kz::versionLabel());
#endif
#endif
    nxzoo::init({"VidFox", "影狐", KZ_VERSION, kz::versionLabel(), kz::dataRoot(), nxzoo::nroPathFromArgs(argc, argv),
                 {"log_prev.txt"}});

    // The Rust core (rules, engine, HTTP, downloads, stores) logs through borealis.
    kz::setLogSink([](int level, const char* msg) {
        switch (level) {
            case 0: brls::Logger::error("{}", msg); break;
            case 1: brls::Logger::warning("{}", msg); break;
            case 2: brls::Logger::info("{}", msg); break;
            default: brls::Logger::debug("{}", msg); break;
        }
    });
    xmlInitParser();
    kz_set_low_resource(kz::lowResourceMode());  // sizes the core's worker pools
    kz::httpGlobalInit();
    brls::Logger::info("startup: http ok");
    kz::RuleStore::instance().load(bundledRulesDir(), kz::dataPath("rules"));
    brls::Logger::info("startup: rules loaded");
    kz::History::instance().load();
    kz::Favorites::instance().load();
    kz::AnimeStore::instance().load();
    brls::Logger::info("startup: history/favorites loaded");
    kz::DownloadManager::instance().start();
    brls::Logger::info("startup: downloads started");

    brls::Platform::APP_LOCALE_DEFAULT = brls::LOCALE_ZH_HANS;
    if (!brls::Application::init()) {
        brls::Logger::error("Unable to init Borealis application");
        return EXIT_FAILURE;
    }
    brls::Application::createWindow("VidFox");
    exitguard::install(kz::dataPath("exit_hang.txt"));
    brls::Logger::info("startup: window created");
#if !defined(__SWITCH__) && !defined(__PSV__)
    // Start with the OS input method off, otherwise a CJK IME swallows the letter keys that
    // stand in for gamepad buttons. borealis turns it on again while its text dialog is open.
    if (GLFWwindow* w = glfwGetCurrentContext()) glfwSetInputMode(w, GLFW_IME, GLFW_FALSE);
#endif
#if defined(__APPLE__)
    // borealis ships no CJK fallback on macOS (the Switch build uses the system shared fonts).
    for (const char* path : {"/System/Library/Fonts/STHeiti Medium.ttc", "/System/Library/Fonts/STHeiti Light.ttc",
                             "/System/Library/Fonts/Hiragino Sans GB.ttc"}) {
        if (brls::Application::loadFontFromFile("kz-cjk", path)) {
            NVGcontext* vg = brls::Application::getNVGContext();
            nvgAddFallbackFontId(vg, brls::Application::getFont(brls::FONT_REGULAR), brls::Application::getFont("kz-cjk"));
            break;
        }
    }
#endif
    brls::Application::getPlatform()->setThemeVariant(brls::ThemeVariant::DARK);
    brls::Application::setGlobalQuit(true);
#ifdef __SWITCH__
    // Draw only when something changes (static menus were redrawn at 60 fps).
    brls::Application::setIdleRendering(true);
    // borealis sets NoSuspend (keep running on HOME / sleep). With it the console never really
    // slept while VidFox was open: it stayed half-awake at ~3 W for hours (seen 2026-12-01).
    // Let the system suspend us instead; downloads and playback pause on HOME / sleep.
    appletSetFocusHandlingMode(AppletFocusHandlingMode_SuspendHomeSleep);
#elif defined(__PSV__)
    brls::Application::setIdleRendering(true);
#endif
    auto downloading = [] {
        for (auto& t : kz::DownloadManager::instance().tasks())
            if (t.state == kz::DownloadState::Queued || t.state == kz::DownloadState::Resolving ||
                t.state == kz::DownloadState::Running)
                return true;
        return false;
    };
    powerLogStart([downloading] {
        if (VideoView::anyPlaying()) return std::string("playing");
        if (downloading()) return std::string("downloading");
        return std::string(VideoView::anyOpen() ? "paused" : "menu");
    });
#ifdef __SWITCH__
    // While a video plays: no dimming, no auto-sleep. While only a download runs: no auto-sleep
    // (it would stop the download), but the screen may still dim, which saves the most power.
    // On menus the console dims and sleeps as usual.
    brls::RepeatingTimer wakeTimer;
    wakeTimer.setPeriod(3000);
    wakeTimer.setCallback([downloading] {
        static int held = -1;
        int want = VideoView::anyPlaying() ? 2 : downloading() ? 1 : 0;
        if (want == held) return;
        held = want;
        appletSetMediaPlaybackState(want == 2);
        appletSetAutoSleepDisabled(want >= 1);
        static const char* names[] = {"off", "no auto-sleep (downloading)", "no dimming/sleep (playing)"};
        brls::Logger::info("power: wake state {}", names[want]);
    });
    wakeTimer.start();
#elif defined(__PSV__)
    // While a video plays or a download runs, keep resetting the Vita's dim / suspend timers.
    brls::RepeatingTimer wakeTimer;
    wakeTimer.setPeriod(3000);
    wakeTimer.setCallback([downloading] {
        if (VideoView::anyPlaying()) sceKernelPowerTick(SCE_KERNEL_POWER_TICK_DEFAULT);
        else if (downloading()) sceKernelPowerTick(SCE_KERNEL_POWER_TICK_DISABLE_AUTO_SUSPEND);
    });
    wakeTimer.start();
#endif

    ui::applyStyle();  // sidebar metrics: must be set before the first TabFrame is built
    brls::Application::pushActivity(new MainActivity());
#ifdef __SWITCH__
    if (kz::lowResourceMode()) {
        brls::Logger::warning("applet mode: limited memory and 2 sockets");
        brls::sync([] {
            auto* d = new brls::Dialog(
                "当前是相册（小程序）模式：内存很少、只有 2 个网络连接，播放视频可能失败或崩溃。\n\n"
                "建议退出后按住 R 键启动任意游戏，进入完整模式再打开 VidFox。");
            d->addButton("知道了", [] {});
            d->open();
        });
    }
#endif
    brls::Logger::info("startup: main activity pushed");
    if (!autoSearch.empty()) SearchSession::instance().start(autoSearch);
    if (uitest::wanted(argc, argv)) uitest::start(argc, argv);

    nxzoo::screenshotScriptFromEnv();
    nxzoo::onWindowReady();
    while (brls::Application::mainLoop())
        ;

    exitguard::mark("stopping update / crash report transfers");
    bool nxzooStopped = nxzoo::shutdown(1500);
    exitguard::mark("stopping downloads");
    kz::DownloadManager::instance().stop();
    exitguard::mark("stopping HTTP");
    bool networkStopped = kz_http_shutdown(2000);
    // Workers whose HTTP call was just refused often fall back to the SD card (offline copies);
    // stop file access before libnx unmounts it, or they crash inside fread.
    exitguard::mark("stopping file access");
    if (!kz_host_io_shutdown(1000)) brls::Logger::warning("quit: file access still running");
    exitguard::finish(networkStopped && nxzooStopped);
}
