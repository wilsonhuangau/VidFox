// Thin wrappers over the Rust core (rust/src/engine.rs).
#include "core/engine.hpp"

#include <nlohmann/json.hpp>

#include "core/rust.hpp"

namespace kz {

Headers VideoSource::headers() const {
    Headers h;
    if (!referer.empty()) h["Referer"] = referer;
    h["User-Agent"] = userAgent.empty() ? kDefaultUA : userAgent;
    return h;
}

std::vector<SearchItem> Engine::search(const Rule& rule, const std::string& keyword, std::string* err) {
    std::vector<SearchItem> items;
    auto j = nlohmann::json::parse(take(kz_engine_search(rule.name.c_str(), keyword.c_str())), nullptr, false);
    if (!j.is_object()) return items;
    for (auto& i : j["items"]) items.push_back({i.value("name", ""), i.value("src", "")});
    std::string e = j.value("error", "");
    if (err && !e.empty()) *err = e;
    return items;
}

std::vector<Road> Engine::chapters(const Rule& rule, const std::string& detailUrl, std::string* err) {
    std::vector<Road> roads;
    auto j = nlohmann::json::parse(take(kz_engine_chapters(rule.name.c_str(), detailUrl.c_str())), nullptr, false);
    if (!j.is_object()) return roads;
    for (auto& r : j["roads"]) {
        Road road;
        road.name = r.value("name", "");
        road.names = r.value("names", std::vector<std::string>{});
        road.urls = r.value("urls", std::vector<std::string>{});
        roads.push_back(std::move(road));
    }
    std::string e = j.value("error", "");
    if (err && !e.empty()) *err = e;
    return roads;
}

bool Engine::resolve(const Rule& rule, const std::string& episodeUrl, VideoSource& out, std::string* err) {
    out = VideoSource{};
    auto j = nlohmann::json::parse(take(kz_engine_resolve(rule.name.c_str(), episodeUrl.c_str())), nullptr, false);
    if (!j.is_object() || !j.value("ok", false)) {
        if (err) *err = j.is_object() ? j.value("error", "") : "内部错误";
        return false;
    }
    auto& s = j["source"];
    out.url = s.value("url", "");
    out.referer = s.value("referer", "");
    out.userAgent = s.value("userAgent", "");
    out.hls = s.value("hls", false);
    return true;
}

std::string Engine::extractPlayerUrl(const std::string& html) { return take(kz_engine_extract_player_url(html.c_str())); }
std::string Engine::findMediaUrl(const std::string& text) { return take(kz_engine_find_media_url(text.c_str())); }
bool Engine::looksLikeMedia(const std::string& url) { return kz_engine_looks_like_media(url.c_str()); }

}  // namespace kz
