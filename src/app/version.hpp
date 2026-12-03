#pragma once

#include <string>

namespace kz {
// "0.2.0"
const char* appVersion();
// "v0.2.0 · 11-22 22:31": version plus build time, to tell builds apart on the device.
std::string versionLabel();
}  // namespace kz
