#pragma once
// The three modes of the home screen, switched with ZL / ZR: 动漫 (Kazumi rules + Bangumi),
// 电影 and 电视剧 (采集站 + Douban). The current mode lives in the Rust core (settings.json),
// which picks the rules, search session, info source and store filters by it.
#include <string>

#include "core/rust.hpp"

namespace media {
enum { Anime = 0, Movie = 1, Tv = 2, Count = 3 };

inline int current() { return kz_media_get(); }
inline bool isAnime() { return current() == Anime; }

inline const char* name(int m) {
    switch (m) {
        case Movie: return "电影";
        case Tv: return "电视剧";
        default: return "动漫";
    }
}
inline const char* name() { return name(current()); }

// What one title is called: 番剧 / 电影 / 电视剧.
inline const char* title() {
    switch (current()) {
        case Movie: return "电影";
        case Tv: return "电视剧";
        default: return "番剧";
    }
}
// One-character measure word for "this title": 番 / 片 / 剧.
inline const char* measure() {
    switch (current()) {
        case Movie: return "片";
        case Tv: return "剧";
        default: return "番";
    }
}
// Where the info comes from.
inline const char* infoSource() { return isAnime() ? "Bangumi" : "豆瓣"; }
// What the sources are called.
inline const char* sources() { return isAnime() ? "规则源" : "采集站"; }
}  // namespace media
