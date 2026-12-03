#pragma once

#include <string>
#include <vector>

namespace kz {

struct HistoryEntry {
    std::string ruleName;
    std::string title;
    std::string detailUrl;
    std::string episodeName;
    std::string episodeUrl;
    int roadIndex = 0;
    int episodeIndex = 0;
    double position = 0;  // seconds
    double duration = 0;
    long long updatedAt = 0;
    int media = 0;  // 0 动漫, 1 电影, 2 电视剧
};

// Watch history and per-episode resume positions (history.json), kept by the Rust core.
class History {
public:
    static History& instance();
    void load();
    void record(const HistoryEntry& e);  // upserts by rule + detail URL
    double positionFor(const std::string& episodeUrl);
    std::vector<HistoryEntry> entries();  // newest first
    // Removes one entry (rule + detail URL, the key record() replaces by).
    void remove(const std::string& ruleName, const std::string& detailUrl);
    void clear();
};

}  // namespace kz
