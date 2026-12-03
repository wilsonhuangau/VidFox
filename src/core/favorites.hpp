#pragma once

#include <map>
#include <string>
#include <vector>

namespace kz {

// A favourite is either a Bangumi subject (opened by searching its name across sources)
// or a specific source page (rule + detail URL, opened directly).
struct Favorite {
    int bangumiId = 0;
    std::string name;
    std::string cover;      // image URL, may be empty
    std::string ruleName;   // set for source favourites
    std::string detailUrl;  // set for source favourites
    long long addedAt = 0;
    int media = -1;  // 0 动漫, 1 电影, 2 电视剧; -1 = the current mode (new favourites)

    std::string key() const;
    static std::string keyFor(int bangumiId, const std::string& name, const std::string& ruleName,
                              const std::string& detailUrl);
};

// favorites.json, kept by the Rust core.
class Favorites {
public:
    static Favorites& instance();
    void load();
    bool contains(const std::string& key);
    // Adds when missing, removes when present. Returns true if it is now a favourite.
    bool toggle(const Favorite& f);
    void remove(const std::string& key);
    std::vector<Favorite> list();  // newest first
    // Favourites of the current mode that got new episodes, by name -> episodes after the one
    // last watched (only those with watch history; gone once the newest one is watched).
    std::map<std::string, int> unwatched();
};

}  // namespace kz
