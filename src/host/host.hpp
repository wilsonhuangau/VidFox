#pragma once

// OS services for the Rust core (rust/src/host.rs calls the kz_host_* functions in host.cpp).

#include <cstdint>

namespace kz {

// Where the Rust core's log lines go (default: stderr). level: 0 error, 1 warning, 2 info, 3 debug.
using LogSink = void (*)(int level, const char* msg);
void setLogSink(LogSink sink);

}  // namespace kz

// Quitting: stop all file access by the core (kz_host_f* etc. fail from now on) and wait up to
// timeoutMs for calls in progress. False when some were still running at the timeout.
extern "C" bool kz_host_io_shutdown(uint32_t timeoutMs);
