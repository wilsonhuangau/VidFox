// Desktop test driver for the VidFox core (no UI).
//   kazumi_cli <rulesDir> probe <keyword>            search -> episodes -> resolve, every rule
//   kazumi_cli <rulesDir> search <rule> <keyword>
//   kazumi_cli <rulesDir> download <rule> <keyword>  downloads episode 1 of the first result
//   kazumi_cli <rulesDir> check x                     rule check: download + speed, keeps the top 10
#include <libxml/parser.h>

#include <atomic>
#include <chrono>
#include <cstdio>
#include <cstdlib>
#include <mutex>
#include <thread>

#include <nlohmann/json.hpp>

#include "core/anime.hpp"
#include "core/rust.hpp"
#include "core/bangumi.hpp"
#include "core/download.hpp"
#include "core/favorites.hpp"
#include "core/history.hpp"
#include "core/engine.hpp"
#include "core/rule.hpp"
#include "core/storage.hpp"

using namespace kz;

static const Rule* findRule(const std::vector<Rule>& rules, const std::string& name) {
    for (auto& r : rules)
        if (r.name == name) return &r;
    return nullptr;
}

int main(int argc, char** argv) {
    if (argc < 4) {
        fprintf(stderr, "usage: %s <rulesDir> probe|search|download ...\n", argv[0]);
        return 2;
    }
    xmlInitParser();
    httpGlobalInit();
    if (const char* m = getenv("KAZUMI_MEDIA")) kz_media_set(atoi(m));  // 0 动漫, 1 电影, 2 电视剧
    RuleStore::instance().load(argv[1], dataPath("rules"));
    auto rules = RuleStore::instance().all();
    std::string cmd = argv[2];

    if (cmd == "probe") {
        std::string kw = argv[3];
        std::vector<Rule> todo;
        for (auto& r : rules)
            if (r.supported()) todo.push_back(r);
        std::mutex m;
        std::atomic<size_t> next{0};
        int ok = 0;
        std::vector<std::thread> th;
        for (int i = 0; i < 12; i++)
            th.emplace_back([&] {
                for (size_t k; (k = next++) < todo.size();) {
                    const Rule& r = todo[k];
                    std::string err, stage = "search";
                    std::string detail;
                    auto items = Engine::search(r, kw, &err);
                    if (!items.empty()) {
                        stage = "chapters";
                        auto roads = Engine::chapters(r, items[0].src, &err);
                        if (!roads.empty()) {
                            stage = "resolve";
                            VideoSource v;
                            if (Engine::resolve(r, roads[0].urls[0], v, &err)) {
                                stage = "OK";
                                detail = std::to_string(items.size()) + " results, " +
                                         std::to_string(roads[0].urls.size()) + " eps, " + v.url;
                            }
                        }
                    }
                    std::lock_guard<std::mutex> lk(m);
                    if (stage == "OK") ok++;
                    printf("%-9s %-14s %s\n", stage.c_str(), r.name.c_str(), stage == "OK" ? detail.c_str() : err.c_str());
                    fflush(stdout);
                }
            });
        for (auto& t : th) t.join();
        printf("== %d/%zu rules fully playable\n", ok, todo.size());
        return 0;
    }

    if (cmd == "check") {
        kz_check_start();
        nlohmann::json st;
        do {
            std::this_thread::sleep_for(std::chrono::milliseconds(500));
            st = nlohmann::json::parse(kz::take(kz_check_status()));
        } while (st.value("running", false));
        for (auto& o : st["results"]) {
            double mb = o.value("speed", 0) / 1048576.0;
            printf("%-8s %-14s %6.2f MB/s  %s %s\n", o.value("status", "").c_str(), o.value("name", "").c_str(), mb,
                   o.value("stage", "").c_str(), o.value("detail", "").c_str());
        }
        printf("== applied: %s\n", st["applied"].dump().c_str());
        return 0;
    }

    if (cmd == "selftest") {  // Bangumi, cover cache and the JSON stores through the Rust core
        auto sub = bgmSubject(0, argv[3]);
        printf("subject %d %s / %s, %d eps, score %.1f, tags %s\n  cover %s\n  summary %.60s\n", sub.id,
               sub.name.c_str(), sub.original.c_str(), sub.eps, sub.score, sub.tags.c_str(), sub.cover.c_str(),
               sub.summary.c_str());
        std::string e1, e2, img;
        printf("trending %zu bytes err='%s'\n", bgmTrending(0, &e1).size(), e1.c_str());
        printf("calendar %zu bytes err='%s'\n", bgmCalendar(&e2).size(), e2.c_str());
        printf("image %d %zu bytes\n", bgmImage(sub.cover, img), img.size());
        History::instance().load();
        HistoryEntry he;
        he.ruleName = "Birch"; he.title = sub.name; he.detailUrl = "d"; he.episodeUrl = "e1"; he.position = 42; he.duration = 1400;
        History::instance().record(he);
        printf("history n=%zu pos=%.0f t=%lld\n", History::instance().entries().size(), History::instance().positionFor("e1"),
               History::instance().entries()[0].updatedAt);
        Favorites::instance().load();
        Favorite f; f.bangumiId = sub.id; f.name = sub.name;
        bool on = Favorites::instance().toggle(f);
        printf("favorite on=%d contains=%d list=%zu key=%s\n", on, Favorites::instance().contains(f.key()),
               Favorites::instance().list().size(), f.key().c_str());
        AnimeStore::instance().load();
        AnimeStore::instance().rememberInfo(sub.name, sub.id, sub.cover);
        AnimeStore::instance().rememberSource(sub.name, "Birch", "https://x/1", "res");
        AnimeStore::instance().rememberRoad(sub.name, 2);
        auto rec = AnimeStore::instance().get(sub.name);
        printf("anime bgm=%d rule=%s road=%d\n", rec.bangumiId, rec.ruleName.c_str(), rec.road);
        printf("enabled rules: %zu (first %s), rank(Birch)=%d\n", RuleStore::instance().enabled().size(),
               RuleStore::instance().enabled()[0].name.c_str(), RuleStore::playableRank("Birch"));
        return 0;
    }

    if (cmd == "page") {  // the anime page + player state machines, live: kazumi_cli <rulesDir> page <name>
        uint64_t page = kz_page_open(argv[3], 0, "", "", "", "");
        auto t0 = std::chrono::steady_clock::now();
        nlohmann::json snap;
        for (;;) {
            if (char* raw = kz_page_poll(page, 0, 0)) snap = nlohmann::json::parse(take(raw));
            for (auto& e : snap["events"]) printf("  event %s\n", e.dump().c_str());
            if (snap.value("roadsReady", false)) break;
            if (std::chrono::steady_clock::now() - t0 > std::chrono::seconds(60)) {
                printf("page: no source after 60 s: %s\n", snap.dump().substr(0, 600).c_str());
                return 1;
            }
            std::this_thread::sleep_for(std::chrono::milliseconds(400));
        }
        double secs = std::chrono::duration<double>(std::chrono::steady_clock::now() - t0).count();
        printf("page: %.1fs %s | %s | %s\n", secs, snap["episodesTitle"].get<std::string>().c_str(),
               snap["sourcesSubtitle"].get<std::string>().c_str(), snap["roadLabel"].get<std::string>().c_str());
        // Let the background checks finish, then list what the page shows.
        for (int i = 0; i < 150; i++) {
            if (char* raw = kz_page_poll(page, 0, 0)) snap = nlohmann::json::parse(take(raw));
            std::string sub = snap.value("sourcesSubtitle", "");
            if (sub.find("已搜索") != std::string::npos && sub.find("检测中") == std::string::npos) break;
            std::this_thread::sleep_for(std::chrono::milliseconds(400));
        }
        printf("page: %.1fs checks done | %s\n", std::chrono::duration<double>(std::chrono::steady_clock::now() - t0).count(),
               snap["sourcesSubtitle"].get<std::string>().c_str());
        for (auto& s : snap["sources"]) printf("  %-10s %s\n", s.value("rule", "").c_str(), s.value("status", "").c_str());
        printf("  %s\n", snap.value("failNote", "").c_str());
        auto act = nlohmann::json::parse(take(kz_page_play_continue(page)));
        printf("continue -> %s\n", act.value("action", "").c_str());
        if (act.value("action", "") != "play") return 1;
        uint64_t pl = kz_player_create(act["request"].dump().c_str());
        printf("player: %s\n", take(kz_player_play(pl, 0, 0, 0)).c_str());
        for (int i = 0; i < 150; i++) {
            if (char* c = kz_player_poll(pl)) {
                printf("player: %s\n", take(c).c_str());
                break;
            }
            std::this_thread::sleep_for(std::chrono::milliseconds(100));
        }
        kz_player_free(pl);
        kz_page_free(page);
        return 0;
    }

    if (cmd == "ads") {  // ad check of an m3u8: kazumi_cli <rulesDir> ads <m3u8 url> [referer]
        printf("%s", take(kz_debug_ads(argv[3], argc > 4 ? argv[4] : "")).c_str());
        return 0;
    }


    if (cmd == "url") {  // download a media URL directly: kazumi_cli <rulesDir> url <m3u8|mp4 url>
        VideoSource v;
        v.url = argv[3];
        v.hls = v.url.find(".m3u8") != std::string::npos;
        DownloadTask t;
        t.id = DownloadManager::makeId("url", v.url);
        t.ruleName = "url";
        t.title = "测试下载";
        t.episodeName = "第1集";
        t.episodeUrl = v.url;
        std::string err;
        bool ok = DownloadManager::instance().downloadSource(t, v, &err);
        printf("download %s: %s, %d/%d segments, %llu bytes -> %s\n", ok ? "OK" : "FAILED", err.c_str(),
               t.segmentsDone, t.segmentsTotal, (unsigned long long)t.bytes, t.localFile.c_str());
        return ok ? 0 : 1;
    }

    if (argc < 5) return 2;
    const Rule* r = findRule(rules, argv[3]);
    if (!r) {
        fprintf(stderr, "no rule %s\n", argv[3]);
        return 1;
    }
    std::string err;
    auto items = Engine::search(*r, argv[4], &err);
    printf("%zu results %s\n", items.size(), err.c_str());
    for (auto& i : items) printf("  %s -> %s\n", i.name.c_str(), i.src.c_str());
    if (items.empty()) return 1;
    auto roads = Engine::chapters(*r, items[0].src, &err);
    for (auto& rd : roads) printf("  [%s] %zu eps, first %s %s\n", rd.name.c_str(), rd.urls.size(), rd.names[0].c_str(), rd.urls[0].c_str());
    if (roads.empty()) return 1;
    VideoSource v;
    if (!Engine::resolve(*r, roads[0].urls[0], v, &err)) {
        printf("resolve failed: %s\n", err.c_str());
        return 1;
    }
    printf("video: %s (hls=%d, referer=%s)\n", v.url.c_str(), v.hls, v.referer.c_str());

    if (cmd == "download") {
        DownloadTask t;
        t.id = DownloadManager::makeId(r->name, roads[0].urls[0]);
        t.ruleName = r->name;
        t.title = items[0].name;
        t.episodeName = roads[0].names[0];
        t.episodeUrl = roads[0].urls[0];
        auto start = std::chrono::steady_clock::now();
        bool ok = DownloadManager::instance().downloadSource(t, v, &err);
        double secs = std::chrono::duration<double>(std::chrono::steady_clock::now() - start).count();
        printf("download %s: %s, %d/%d segments, %.1f MB in %.0fs -> %s\n", ok ? "OK" : "FAILED", err.c_str(),
               t.segmentsDone, t.segmentsTotal, t.bytes / 1048576.0, secs, t.localFile.c_str());
        return ok ? 0 : 1;
    }
    return 0;
}
