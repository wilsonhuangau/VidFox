// Thin wrappers over the Rust core (rust/src/stores.rs).
#include "core/history.hpp"

#include <nlohmann/json.hpp>

#include "core/rust.hpp"

namespace kz {

History& History::instance() {
    static History h;
    return h;
}

void History::load() { kz_history_load(); }

void History::record(const HistoryEntry& e) {
    nlohmann::json j = {{"rule", e.ruleName},     {"title", e.title},        {"detail", e.detailUrl},
                        {"episode", e.episodeName}, {"url", e.episodeUrl},   {"road", e.roadIndex},
                        {"index", e.episodeIndex}, {"pos", e.position},      {"dur", e.duration}};
    kz_history_record(j.dump().c_str());
}

double History::positionFor(const std::string& episodeUrl) { return kz_history_position_for(episodeUrl.c_str()); }

std::vector<HistoryEntry> History::entries() {
    std::vector<HistoryEntry> out;
    auto arr = nlohmann::json::parse(take(kz_history_entries()), nullptr, false);
    if (!arr.is_array()) return out;
    for (auto& j : arr) {
        HistoryEntry e;
        e.ruleName = j.value("rule", "");
        e.title = j.value("title", "");
        e.detailUrl = j.value("detail", "");
        e.episodeName = j.value("episode", "");
        e.episodeUrl = j.value("url", "");
        e.roadIndex = j.value("road", 0);
        e.episodeIndex = j.value("index", 0);
        e.position = j.value("pos", 0.0);
        e.duration = j.value("dur", 0.0);
        e.updatedAt = j.value("t", 0LL);
        e.media = j.value("media", 0);
        out.push_back(std::move(e));
    }
    return out;
}

void History::remove(const std::string& ruleName, const std::string& detailUrl) {
    kz_history_remove(ruleName.c_str(), detailUrl.c_str());
}

void History::clear() { kz_history_clear(); }

}  // namespace kz
