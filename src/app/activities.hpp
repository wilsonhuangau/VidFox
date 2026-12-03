#pragma once

#include <borealis.hpp>
#include <memory>
#include <string>
#include <vector>

#include "app/ui.hpp"
#include "core/download.hpp"
#include "core/engine.hpp"

class VideoView;

// ---- activities ---------------------------------------------------------------------------
class MainActivity : public brls::Activity {
public:
    brls::View* createContentView() override;

private:
    void switchMode(int media);  // ZL / ZR: 动漫 / 电影 / 电视剧
    bool switching = false;
};

// Search results for a keyword (pushed from the calendar / history, or the Search tab).
class SearchActivity : public brls::Activity {
public:
    explicit SearchActivity(std::string keyword) : keyword(std::move(keyword)) {}
    brls::View* createContentView() override;

private:
    std::string keyword;
};

// 番剧页. Opened from every list (recommend, calendar, favourites, history, search results).
struct AnimeInfo {
    int bangumiId = 0;
    std::string name;   // display name, also the key for history / downloads / remembered source
    std::string cover;
};
// ruleName / detailUrl preselect a source (search results, old favourites, history).
void openAnime(const AnimeInfo& anime, const std::string& ruleName = "", const std::string& detailUrl = "",
               const std::string& resultTitle = "");

// Player. The playlist, resume positions, next / previous and where the video comes from
// (download or resolved URL) are managed by the Rust core (rust/src/player.rs); this activity
// owns the mpv view and applies the commands the core returns.
class PlayerActivity : public brls::Activity {
public:
    // `request`: a PlayRequest as JSON (from kz_page_playlist / kz_offline_playlist).
    explicit PlayerActivity(const std::string& request);
    ~PlayerActivity() override;
    brls::View* createContentView() override;
    void onContentAvailable() override;

private:
    void apply(char* command);  // takes ownership of the core's JSON
    void close();
    uint64_t id;
    VideoView* video = nullptr;
    brls::RepeatingTimer saver, poller;
};

// Opens the player for a request returned by the core (ignores null / empty).
void openPlayer(const std::string& request);

// Tab views
brls::View* createRecommendTab();
brls::View* createFavoritesTab();
brls::View* createSearchTab();
brls::View* createCalendarTab();
brls::View* createHistoryTab();
brls::View* createDownloadsTab();
brls::View* createRulesTab();
