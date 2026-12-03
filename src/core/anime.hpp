#pragma once

#include <string>

namespace kz {

// What the app remembers about one anime, keyed by its display name: the Bangumi id / cover
// (for the anime page) and the source the user picked (rule + result page + line).
struct AnimeRecord {
    int bangumiId = 0;
    std::string cover;
    std::string ruleName;
    std::string detailUrl;
    std::string resultTitle;
    int road = 0;
    int media = 0;  // 0 动漫, 1 电影, 2 电视剧
};

// anime.json, kept by the Rust core.
class AnimeStore {
public:
    static AnimeStore& instance();
    void load();
    AnimeRecord get(const std::string& name);
    void rememberInfo(const std::string& name, int bangumiId, const std::string& cover);
    void rememberSource(const std::string& name, const std::string& ruleName, const std::string& detailUrl,
                        const std::string& resultTitle);
    void rememberRoad(const std::string& name, int road);
};

}  // namespace kz
