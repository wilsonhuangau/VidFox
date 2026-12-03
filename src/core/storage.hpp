#pragma once

#include <string>

namespace kz {

// Root folder for user data: sdmc:/switch/VidFox on Switch, ux0:data/VidFox on PS Vita, ~/.vidfox on desktop
// (override with the VIDFOX_HOME environment variable).
const std::string& dataRoot();
std::string dataPath(const std::string& rel);

bool readFile(const std::string& path, std::string& out);
bool writeFile(const std::string& path, const std::string& data);  // atomic via temp file
bool makeDirs(const std::string& path);
bool fileExists(const std::string& path);
long long fileSize(const std::string& path);
bool removeTree(const std::string& path);
std::string sanitizeFileName(const std::string& s);

}  // namespace kz
