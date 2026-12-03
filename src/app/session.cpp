#include "app/session.hpp"

#include <nlohmann/json.hpp>

#include "core/rust.hpp"

uint64_t SearchSession::global() { return 1 + (uint64_t)kz_media_get(); }

SearchSession& SearchSession::instance() {
    static SearchSession s;
    return s;
}

void SearchSession::start(const std::string& keyword) { kz_search_start(global(), keyword.c_str()); }

uint64_t SearchSession::version() const { return kz_search_version(global()); }

SearchSession::State SearchSession::state(size_t from) const {
    State st;
    auto j = nlohmann::json::parse(kz::take(kz_search_state(global(), from)), nullptr, false);
    if (!j.is_object()) return st;
    st.keyword = j.value("keyword", "");
    st.finished = j.value("finished", 0);
    st.total = j.value("total", 0);
    for (auto& r : j["results"]) {
        SourceResult sr;
        sr.rule = r.value("rule", "");
        sr.error = r.value("error", "");
        for (auto& it : r["items"]) sr.items.push_back({it.value("name", ""), it.value("src", "")});
        st.results.push_back(std::move(sr));
    }
    return st;
}
