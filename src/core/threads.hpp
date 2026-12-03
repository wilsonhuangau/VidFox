#pragma once

#include <functional>

namespace kz {

// Runs fn on a background thread. libnx cannot detach threads (std::thread::detach throws), so
// this uses a shared pool of long-lived workers that grows when every worker is busy and is
// never destroyed.
void runAsync(std::function<void()> fn);

// True when the Switch app runs in applet (album) mode, which only gets 2 network sockets.
bool lowResourceMode();

}  // namespace kz
