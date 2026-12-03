// Thin wrappers over the Rust core (rust/src/bangumi.rs).
#include "core/bangumi.hpp"

#include <nlohmann/json.hpp>

#include "core/rust.hpp"

namespace kz {

BgmSubject bgmSubject(int id, const std::string& name) {
    BgmSubject s;
    auto j = nlohmann::json::parse(take(kz_bgm_subject(id, name.c_str())), nullptr, false);
    if (!j.is_object()) return s;
    s.id = j.value("id", 0);
    s.name = j.value("name", "");
    s.original = j.value("original", "");
    s.cover = j.value("cover", "");
    s.summary = j.value("summary", "");
    s.date = j.value("date", "");
    s.tags = j.value("tags", "");
    s.score = j.value("score", 0.0);
    s.rank = j.value("rank", 0);
    s.eps = j.value("eps", 0);
    return s;
}

static std::string withErr(char* text, char* e, std::string* err) {
    std::string msg = take(e);
    if (err) *err = msg;
    return take(text);
}

std::string bgmTrending(int offset, std::string* err) {
    char* e = nullptr;
    char* t = kz_bgm_trending(offset, &e);
    return withErr(t, e, err);
}

std::string bgmCalendar(std::string* err) {
    char* e = nullptr;
    char* t = kz_bgm_calendar(&e);
    return withErr(t, e, err);
}

bool bgmImage(const std::string& url, std::string& bytes) {
    size_t len = 0;
    uint8_t* p = kz_bgm_image(url.c_str(), &len);
    if (!p) return false;
    bytes = takeBytes(p, len);
    return true;
}

}  // namespace kz
