#pragma once

#include <string>
#include <vector>

#include "core/http.hpp"
#include "core/rule.hpp"

namespace kz {

struct SearchItem {
    std::string name;
    std::string src;  // absolute detail-page URL
};

struct Road {
    std::string name;
    std::vector<std::string> names;
    std::vector<std::string> urls;  // absolute episode-page URLs
};

struct VideoSource {
    std::string url;      // m3u8 / mp4 (http(s) or local file)
    std::string referer;  // sent by the player and the downloader
    std::string userAgent;
    bool hls = false;
    Headers headers() const;
};

// Native (no-webview) XPath rule engine, implemented in Rust (rust/src/engine.rs).
// Rules are looked up by name in the Rust rule store.
class Engine {
public:
    static std::vector<SearchItem> search(const Rule& rule, const std::string& keyword, std::string* err);
    static std::vector<Road> chapters(const Rule& rule, const std::string& detailUrl, std::string* err);
    // Finds a playable media URL in the episode page without running JavaScript.
    static bool resolve(const Rule& rule, const std::string& episodeUrl, VideoSource& out, std::string* err);

    // Exposed for tests.
    static std::string extractPlayerUrl(const std::string& html);
    static std::string findMediaUrl(const std::string& text);
    static bool looksLikeMedia(const std::string& url);
};

}  // namespace kz
