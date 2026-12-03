// Thin wrappers over the Rust core (rust/src/rule.rs).
#include "core/rule.hpp"

#include <nlohmann/json.hpp>

#include "core/rust.hpp"

namespace kz {

namespace {

std::vector<Rule> parseRules(const std::string& text) {
    std::vector<Rule> out;
    auto arr = nlohmann::json::parse(text, nullptr, false);
    if (!arr.is_array()) return out;
    for (auto& j : arr) {
        Rule r;
        r.name = j.value("name", "");
        r.version = j.value("version", "");
        r.baseUrl = j.value("baseUrl", "");
        r.searchUrl = j.value("searchUrl", "");
        r.searchList = j.value("searchList", "");
        r.searchName = j.value("searchName", "");
        r.searchResult = j.value("searchResult", "");
        r.chapterRoads = j.value("chapterRoads", "");
        r.chapterResult = j.value("chapterResult", "");
        r.userAgent = j.value("userAgent", "");
        r.referer = j.value("referer", "");
        r.searchMode = j.value("searchMode", "xpath");
        r.chapterMode = j.value("chapterMode", "xpath");
        r.usePost = j.value("usePost", false);
        r.isSupported = j.value("supported", false);
        out.push_back(std::move(r));
    }
    return out;
}

}  // namespace

RuleStore& RuleStore::instance() {
    static RuleStore s;
    return s;
}

void RuleStore::load(const std::string& bundledDir, const std::string& userDir) {
    kz_rules_load(bundledDir.c_str(), userDir.c_str());
}

std::vector<Rule> RuleStore::all() const { return parseRules(take(kz_rules_all())); }
std::vector<Rule> RuleStore::enabled() const { return parseRules(take(kz_rules_enabled())); }
int RuleStore::playableRank(const std::string& name) { return kz_rules_playable_rank(name.c_str()); }
bool RuleStore::isEnabled(const std::string& name) const { return kz_rules_is_enabled(name.c_str()); }
void RuleStore::setEnabled(const std::string& name, bool on) { kz_rules_set_enabled(name.c_str(), on); }

std::string RuleStore::repo() const { return take(kz_rules_repo()); }

int RuleStore::updateFromRepo(const std::string& url, std::string* err) {
    char* e = nullptr;
    int n = kz_rules_update(url.c_str(), &e);
    std::string msg = take(e);
    if (n < 0 && err) *err = msg;
    return n;
}

int RuleStore::updateFromRepoAll(const std::string& url, std::string* err) {
    char* e = nullptr;
    int n = kz_rules_update_all(url.c_str(), &e);
    std::string msg = take(e);
    if (n < 0 && err) *err = msg;
    return n;
}

}  // namespace kz
