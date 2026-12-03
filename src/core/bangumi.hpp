#pragma once

#include <string>

namespace kz {

// Bangumi (bgm.tv) data, fetched and cached by the Rust core (rust/src/bangumi.rs).
struct BgmSubject {
    int id = 0;
    std::string name, original, cover, summary, date, tags;
    double score = 0;
    int rank = 0, eps = 0;
};

// Subject by id, or the best search match for a name (id 0). Cached for offline use.
BgmSubject bgmSubject(int id, const std::string& name);
// Raw JSON of the trending list / weekly calendar; falls back to the last good copy offline.
std::string bgmTrending(int offset, std::string* err);
std::string bgmCalendar(std::string* err);
// Cover image bytes from the disk cache or the network.
bool bgmImage(const std::string& url, std::string& bytes);

}  // namespace kz
