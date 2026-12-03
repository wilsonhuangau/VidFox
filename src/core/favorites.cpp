// Thin wrappers over the Rust core (rust/src/stores.rs).
#include "core/favorites.hpp"

#include <nlohmann/json.hpp>

#include "core/rust.hpp"

namespace kz {

std::string Favorite::keyFor(int bangumiId, const std::string& name, const std::string& ruleName,
                             const std::string& detailUrl) {
    return take(kz_fav_key(bangumiId, name.c_str(), ruleName.c_str(), detailUrl.c_str()));
}

std::string Favorite::key() const { return keyFor(bangumiId, name, ruleName, detailUrl); }

Favorites& Favorites::instance() {
    static Favorites f;
    return f;
}

void Favorites::load() { kz_fav_load(); }
bool Favorites::contains(const std::string& key) { return kz_fav_contains(key.c_str()); }

bool Favorites::toggle(const Favorite& f) {
    nlohmann::json j = {{"bgm", f.bangumiId}, {"name", f.name},        {"cover", f.cover},
                        {"rule", f.ruleName}, {"detail", f.detailUrl}};
    if (f.media >= 0) j["media"] = f.media;
    return kz_fav_toggle(j.dump().c_str());
}

void Favorites::remove(const std::string& key) { kz_fav_remove(key.c_str()); }

std::vector<Favorite> Favorites::list() {
    std::vector<Favorite> out;
    auto arr = nlohmann::json::parse(take(kz_fav_list()), nullptr, false);
    if (!arr.is_array()) return out;
    for (auto& j : arr) {
        Favorite f;
        f.bangumiId = j.value("bgm", 0);
        f.name = j.value("name", "");
        f.cover = j.value("cover", "");
        f.ruleName = j.value("rule", "");
        f.detailUrl = j.value("detail", "");
        f.addedAt = j.value("t", 0LL);
        f.media = j.value("media", 0);
        out.push_back(std::move(f));
    }
    return out;
}

std::map<std::string, int> Favorites::unwatched() {
    std::map<std::string, int> out;
    auto arr = nlohmann::json::parse(take(kz_fav_updates()), nullptr, false);
    if (!arr.is_array()) return out;
    for (auto& j : arr) out[j.value("name", "")] = j.value("unwatched", 0);
    return out;
}

}  // namespace kz
