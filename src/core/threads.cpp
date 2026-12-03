#include "core/threads.hpp"

#include <condition_variable>
#include <deque>
#include <mutex>
#include <thread>

#ifdef __SWITCH__
#include <switch.h>
#endif

namespace kz {

namespace {

std::mutex mtx;
std::condition_variable cv;
std::deque<std::function<void()>> jobs;
int idle = 0;

void worker() {
    for (;;) {
        std::function<void()> job;
        {
            std::unique_lock<std::mutex> lk(mtx);
            idle++;
            cv.wait(lk, [] { return !jobs.empty(); });
            idle--;
            job = std::move(jobs.front());
            jobs.pop_front();
        }
        job();
    }
}

}  // namespace

void runAsync(std::function<void()> fn) {
    std::lock_guard<std::mutex> lk(mtx);
    jobs.push_back(std::move(fn));
    // idle counts workers waiting; queued jobs beyond that need a new worker.
    if ((int)jobs.size() > idle) new std::thread(worker);  // intentionally leaked: lives forever
    cv.notify_one();
}

bool lowResourceMode() {
#ifdef __SWITCH__
    AppletType at = appletGetAppletType();
    return at != AppletType_Application && at != AppletType_SystemApplication;
#elif defined(__PSV__)
    return true;  // PS Vita: 3 cores and about 330 MiB, like the Switch's applet mode
#else
    return false;
#endif
}

}  // namespace kz
