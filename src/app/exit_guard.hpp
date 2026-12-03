#pragma once
// Quitting on the Switch, modelled on wiliwili (xfangfang/wiliwili main.cpp + ProgramConfig::exit).
//
// What went wrong before: after the main loop the app returned while worker threads were still
// inside curl. libnx then closed the socket service (socketExit) under them: a thread in poll()
// crashed on the closed socket, or socketExit hung. The process also went back to hbloader,
// which keeps the same process alive (firmware 22+ expects apps to exit cleanly through the am
// IPC commands; see Atmosphère 1.11.0 notes), so leaked threads kept running in unloaded code.
//
// The sequence now:
// 1. install(), right after createWindow: exitToHomeMode(true) sets libnx's
//    __nx_applet_exit_mode = 1, so appletExit ends the process through the am exit command and
//    the console goes back to HOME (what wiliwili does). It also hooks borealis' exit to record
//    each teardown step, and arms a watchdog that writes the stuck step to `reportPath`.
// 2. After mainLoop(): stop the app's own work (downloads etc.), then call finish() with the
//    result of the HTTP shutdown (abort all transfers, wait until no thread is inside curl;
//    wiliwili's cpr::async::cleanup + curl_global_cleanup).
// 3. finish(): if transfers could not be stopped, tells borealis' userAppExit to skip
//    socketExit; flushes stdio and leaves with _Exit (skips static destructors, still runs
//    libnx's exit: userAppExit, service cleanup, the am exit command).
#include <atomic>
#include <borealis.hpp>
#include <cstdio>
#include <cstdlib>
#include <string>
#include <thread>
#ifdef __SWITCH__
#include <switch.h>
extern "C" const char* volatile brls_quit_step;  // set by borealis' userAppExit
extern "C" volatile int brls_skip_socket_exit;
#endif

namespace exitguard {

inline std::atomic<const char*>& currentStep() {
    static std::atomic<const char*> s{"running"};
    return s;
}

// Records the teardown step about to run.
inline void mark(const char* step) {
    currentStep() = step;
    brls::Logger::info("quit: {}", step);
}

inline void install(const std::string& reportPath) {
#ifdef __SWITCH__
    brls::Application::getPlatform()->exitToHomeMode(true);
    static std::string path = reportPath;
    brls::Application::getExitEvent()->subscribe([] {
        mark("deleting views / stopping borealis threads");
        // libnx cannot detach threads; this one is leaked on purpose (the process is ending).
        new std::thread([] {
            svcSleepThread(5'000'000'000LL);
            if (FILE* f = fopen(path.c_str(), "w")) {
                const char* sys = brls_quit_step;
                fprintf(f, "quit hung at: %s%s%s\n", currentStep().load(), sys ? " / " : "", sys ? sys : "");
                fclose(f);
            }
        });
    });
    brls::Application::getExitDoneEvent()->subscribe([] { mark("deleting platform (video, audio, input)"); });
#else
    (void)reportPath;
#endif
}

// End of main(), see the comment at the top. `networkStopped`: the HTTP shutdown result.
[[noreturn]] inline void finish(bool networkStopped) {
    if (!networkStopped) brls::Logger::warning("quit: HTTP transfers still running, socketExit skipped");
#ifdef __SWITCH__
    if (!networkStopped) brls_skip_socket_exit = 1;
#endif
    mark("libnx exit");
    fflush(nullptr);
#ifdef __SWITCH__
    _Exit(EXIT_SUCCESS);
#else
    exit(EXIT_SUCCESS);
#endif
}

}  // namespace exitguard
