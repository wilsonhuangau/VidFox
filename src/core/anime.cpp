// Thin wrappers over the Rust core (rust/src/stores.rs).
#include "core/anime.hpp"

#include <nlohmann/json.hpp>

#include "core/rust.hpp"

namespace kz {

AnimeStore& AnimeStore::instance() {
    static AnimeStore s;
    return s;
}

void AnimeStore::load() { kz_anime_load(); }

AnimeRecord AnimeStore::get(const std::string& name) {
    AnimeRecord r;
    auto j = nlohmann::json::parse(take(kz_anime_get(name.c_str())), nullptr, false);
    if (!j.is_object()) return r;
    r.bangumiId = j.value("bgm", 0);
    r.cover = j.value("cover", "");
    r.ruleName = j.value("rule", "");
    r.detailUrl = j.value("detail", "");
    r.resultTitle = j.value("result", "");
    r.road = j.value("road", 0);
    r.media = j.value("media", 0);
    return r;
}

void AnimeStore::rememberInfo(const std::string& name, int bangumiId, const std::string& cover) {
    kz_anime_remember_info(name.c_str(), bangumiId, cover.c_str());
}

void AnimeStore::rememberSource(const std::string& name, const std::string& ruleName, const std::string& detailUrl,
                                const std::string& resultTitle) {
    kz_anime_remember_source(name.c_str(), ruleName.c_str(), detailUrl.c_str(), resultTitle.c_str());
}

void AnimeStore::rememberRoad(const std::string& name, int road) { kz_anime_remember_road(name.c_str(), road); }

}  // namespace kz
