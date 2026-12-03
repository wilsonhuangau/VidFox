#pragma once

#include <cstdint>
#include <string>
#include <vector>

#include "core/engine.hpp"

namespace kz {

enum class DownloadState { Queued, Resolving, Running, Paused, Done, Failed };

struct DownloadTask {
    std::string id;           // stable: hash of rule + episode URL
    std::string ruleName;
    std::string title;        // anime title
    std::string episodeName;
    std::string episodeUrl;
    DownloadState state = DownloadState::Queued;
    std::string error;
    int segmentsDone = 0;
    int segmentsTotal = 0;
    uint64_t bytes = 0;
    uint64_t speed = 0;       // bytes/s while running
    std::string localFile;    // index.m3u8 or video.mp4 once done
    long long createdAt = 0;
    std::string stateLabel;   // filled by the core
    double progressValue = 0;

    double progress() const { return progressValue; }
    std::string stateText() const { return stateLabel; }
};

// Background downloader for HLS and progressive MP4, implemented in Rust
// (rust/src/download.rs). Tasks persist across restarts in downloads.json.
class DownloadManager {
public:
    static DownloadManager& instance();

    void start();
    void stop();

    // Returns false if the episode is already queued or downloaded.
    bool enqueue(const Rule& rule, const std::string& title, const std::string& episodeName,
                 const std::string& episodeUrl);
    void pause(const std::string& id);
    void resume(const std::string& id);
    void remove(const std::string& id);  // also deletes the files
    std::vector<DownloadTask> tasks();
    // Local playable file for an episode, or "" when not downloaded.
    std::string localFileFor(const std::string& ruleName, const std::string& episodeUrl);

    static std::string makeId(const std::string& ruleName, const std::string& episodeUrl);
    std::string taskDir(const DownloadTask& t) const;

    // Synchronous download used by the CLI.
    bool downloadSource(DownloadTask& task, const VideoSource& src, std::string* err);
};

}  // namespace kz
