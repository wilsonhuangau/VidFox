// 首页推荐 (Bangumi trending) and 收藏 (favourites) tabs.
#include <nlohmann/json.hpp>

#include "app/activities.hpp"
#include "app/cards.hpp"
#include "app/media.hpp"
#include "core/bangumi.hpp"
#include "core/favorites.hpp"
#include "core/rust.hpp"
#include "core/storage.hpp"

using namespace brls;

namespace {

struct Subject {
    int id = 0;
    std::string name, cover, score;
};

std::vector<Subject> parseTrending(const std::string& text) {
    std::vector<Subject> out;
    auto j = nlohmann::json::parse(text, nullptr, false);
    if (!j.is_object() || !j.contains("data") || !j["data"].is_array()) return out;
    for (auto& e : j["data"]) {
        if (!e.contains("subject") || !e["subject"].is_object()) continue;
        auto& s = e["subject"];
        Subject x;
        x.id = s.value("id", 0);
        x.name = s.value("nameCN", "");
        if (x.name.empty()) x.name = s.value("name", "");
        if (s.contains("images") && s["images"].is_object()) x.cover = s["images"].value("common", "");
        if (s.contains("rating") && s["rating"].is_object()) {
            double score = s["rating"].value("score", 0.0);
            if (score > 0) {
                char buf[16];
                snprintf(buf, sizeof buf, "★ %.1f", score);
                x.score = buf;
            }
        }
        if (!x.name.empty()) out.push_back(x);
    }
    return out;
}

constexpr const char* kFavBadge = "已收藏";

// Adds the shared A (open) / X (favourite) actions to a Bangumi / Douban card.
void bindSubject(CoverCard* card, const Subject& s) {
    AnimeInfo info{s.id, s.name, s.cover};
    ui::onOpen(card, "打开", [info] { openAnime(info); });
    kz::Favorite f;
    f.bangumiId = s.id;
    f.name = s.name;
    f.cover = s.cover;
    card->registerAction("收藏", BUTTON_X, [card, f](View*) {
        bool now = kz::Favorites::instance().toggle(f);
        card->setBadge(now ? kFavBadge : "");
        Application::notify(now ? "已收藏：" + ui::clip(f.name, 60) : "已取消收藏：" + ui::clip(f.name, 60));
        return true;
    });
}

// A paged grid of posters (Bangumi trending, Douban lists). The next page loads when the cursor
// reaches the last row. Offline, the core hands back the last cached page; with nothing cached
// a panel explains why and offers a retry.
class FeedTab : public Box {
public:
    ~FeedTab() override { *alive = false; }

protected:
    FeedTab() : Box(Axis::COLUMN) {
        setGrow(1.0f);
        addView(ui::scrollList(&content));
    }

    // Called by the subclass once everything above the grid (picker) is in place.
    void buildBody(const std::string& title) {
        head = ui::header(title);
        content->addView(head);
        panel = new ui::StatePanel("重试", [this] { retry(); });
        content->addView(panel);
        grid = new CardGrid();
        content->addView(grid);
    }

    // Subclass hooks. fetcher() runs on a worker thread, so it captures what it needs by value.
    virtual std::function<std::string(int offset, std::string* err)> fetcher() = 0;
    virtual std::vector<Subject> parse(const std::string& text) = 0;
    virtual std::string loadingText() = 0;
    virtual std::string sourceText() = 0;

    void restart() {
        if (parkOn) ui::parkFocus(grid, parkOn);  // cards are about to be freed
        grid->clearCards();
        more = nullptr;
        offset = 0;
        loading = done = false;
        gen++;
        panel->setVisibility(Visibility::VISIBLE);
        panel->set(loadingText(), false);
        head->setSubtitle(sourceText());
        loadPage();
    }

    Box* content = nullptr;
    Header* head = nullptr;
    ui::StatePanel* panel = nullptr;
    CardGrid* grid = nullptr;
    View* parkOn = nullptr;  // focus goes here while the grid is rebuilt (a focusable view above it)
    std::shared_ptr<bool> alive = std::make_shared<bool>(true);

private:
    void retry() {
        if (loading) return;
        if (offset == 0) {
            panel->set(loadingText(), true);  // the focused button stays until the page arrives
            loadPage();
        }
    }

    void loadPage() {
        loading = true;
        auto text = std::make_shared<std::string>();
        auto err = std::make_shared<std::string>();
        auto fetch = fetcher();
        int off = offset, g = gen;
        ui::background(
            alive, [text, err, fetch, off] { *text = fetch(off, err.get()); },
            [this, text, err, g] {
                if (g == gen) render(parse(*text), *err);
            });
    }

    void render(const std::vector<Subject>& subjects, const std::string& err) {
        if (subjects.empty()) {
            loading = false;
            if (offset == 0) {
                panel->set(err.empty() ? "这里还没有内容。" : "获取失败：" + err, true);
                return;
            }
            done = true;  // no auto-load any more; A on the tile retries
            if (more) more->setCenterText(err.empty() ? "没有更多了" : "加载失败");
            return;
        }
        // Everything below frees or hides views; the cursor must not be on any of them.
        bool panelFocused = ui::focusInside(panel), moreFocused = more && Application::getCurrentFocus() == more;
        if (more) {
            CoverCard* old = more;
            more = nullptr;
            // Hand the cursor to the card before the tile, then drop the tile.
            if (moreFocused && grid->count() >= 2)
                Application::giveFocus(grid->cardAt(grid->count() - 2));
            grid->removeLast(old);
        }
        head->setSubtitle(err.empty() ? sourceText() : "离线 · 上次缓存");
        View* firstNew = nullptr;
        // `loading` stays set while the page is built: focus events must not start another load.
        for (size_t i = 0; i < subjects.size(); i++) {
            auto& s = subjects[i];
            bool fav = kz::Favorites::instance().contains(kz::Favorite::keyFor(s.id, s.name, "", ""));
            auto* card = new CoverCard(s.name, s.score, s.cover);
            if (fav) card->setBadge(kFavBadge);
            bindSubject(card, s);
            // Reaching the last row loads the next page.
            if (i + grid->columns() >= subjects.size()) card->getFocusEvent()->subscribe([this](View*) { loadMore(); });
            grid->addCard(card);
            if (!firstNew) firstNew = card;
        }
        offset += (int)subjects.size();
        more = new CoverCard("", "", "");
        more->setCenterText("加载更多");
        more->registerClickAction([this](View*) {
            done = false;
            loadMore();
            return true;
        });
        more->getFocusEvent()->subscribe([this](View*) { loadMore(); });
        grid->addCard(more);
        loading = false;
        if (panelFocused || moreFocused) {
            if (firstNew) Application::giveFocus(firstNew);
        }
        panel->setVisibility(Visibility::GONE);
    }

    void loadMore() {
        if (loading || done || offset == 0) return;
        if (more) more->setCenterText("加载中…");
        loadPage();
    }

    bool loading = false;  // a page is being fetched
    bool done = false;     // the last fetch came back empty
    int offset = 0, gen = 0;
    CoverCard* more = nullptr;
};

// ---- 推荐 for 动漫: Bangumi trending ---------------------------------------------------------
class RecommendTab : public FeedTab {
public:
    RecommendTab() {
        buildBody("近期热门番剧");
        restart();
    }

protected:
    std::function<std::string(int, std::string*)> fetcher() override {
        return [](int off, std::string* err) { return kz::bgmTrending(off, err); };  // cached for offline use
    }
    std::vector<Subject> parse(const std::string& text) override { return parseTrending(text); }
    std::string loadingText() override { return "正在获取 Bangumi 热门番剧…"; }
    std::string sourceText() override { return "Bangumi"; }
};

// ---- 推荐 for 电影 / 电视剧: Douban hot lists (MoonTV-style), picker on top ----------------------
std::vector<Subject> parseDouban(const std::string& text) {
    std::vector<Subject> out;
    auto j = nlohmann::json::parse(text, nullptr, false);
    if (!j.is_object() || !j.contains("items") || !j["items"].is_array()) return out;
    for (auto& e : j["items"]) {
        if (!e.is_object()) continue;
        Subject x;
        std::string id = e.contains("id") && e["id"].is_string() ? e["id"].get<std::string>() : "";
        x.id = atoi(id.c_str());
        x.name = e.value("title", "");
        if (e.contains("pic") && e["pic"].is_object()) x.cover = e["pic"].value("normal", "");
        double score = 0;
        if (e.contains("rating") && e["rating"].is_object()) score = e["rating"].value("value", 0.0);
        std::string ep = e.value("episodes_info", "");
        if (score > 0) {
            char buf[16];
            snprintf(buf, sizeof buf, "★ %.1f", score);
            x.score = buf;
        }
        if (!ep.empty()) x.score += (x.score.empty() ? "" : " · ") + ep;
        if (x.score.empty()) {
            std::string sub = e.value("card_subtitle", "");
            x.score = sub.substr(0, sub.find(" / "));  // year
        }
        if (x.id && !x.name.empty()) out.push_back(x);
    }
    return out;
}

class DoubanTab : public FeedTab {
public:
    DoubanTab() {
        auto names = nlohmann::json::parse(kz::take(kz_douban_lists()), nullptr, false);
        if (names.is_array())
            for (auto& n : names) lists.push_back(n.get<std::string>());
        if (lists.empty()) lists.push_back("热门");
        picker = ui::cell("豆瓣榜单", lists[0]);
        ui::onOpen(picker, "切换榜单", [this] {
            auto* dd = new Dropdown("豆瓣榜单", lists, [this](int i) {
                if (i < 0 || i == list) return;
                list = i;
                picker->setDetailText(lists[i]);
                restart();
            }, list);
            Application::pushActivity(new Activity(dd));
        });
        content->addView(picker);
        parkOn = picker;
        buildBody(std::string("豆瓣") + media::name());
        restart();
    }

protected:
    std::function<std::string(int, std::string*)> fetcher() override {
        int l = list;
        return [l](int off, std::string* err) {
            char* e = nullptr;
            std::string text = kz::take(kz_douban_hot(l, off, &e));  // cached for offline use
            if (e) *err = kz::take(e);
            return text;
        };
    }
    std::vector<Subject> parse(const std::string& text) override { return parseDouban(text); }
    std::string loadingText() override {
        return std::string("正在获取豆瓣") + media::name() + "「" + lists[list] + "」…";
    }
    std::string sourceText() override { return lists[list]; }

private:
    std::vector<std::string> lists;
    int list = 0;
    DetailCell* picker = nullptr;
};

class FavoritesTab : public Box {
public:
    FavoritesTab() : Box(Axis::COLUMN) {
        setGrow(1.0f);
        Box* content;
        addView(ui::scrollList(&content));
        std::vector<kz::Favorite> list;
        for (auto& f : kz::Favorites::instance().list())
            if (f.media == media::current()) list.push_back(f);
        if (list.empty()) {
            auto* p = new ui::StatePanel();
            p->set(media::isAnime() ? "还没有收藏。\n在推荐、每日放送里按 X 收藏，或在番剧页点「收藏」。"
                                    : std::string("还没有收藏的") + media::name() + "。\n在推荐里按 X 收藏，或在详情页点「收藏」。");
            content->addView(p);
            return;
        }
        content->addView(ui::header("我的收藏", std::to_string(list.size()) + " 个"));
        auto* grid = new CardGrid();
        content->addView(grid);
        auto unwatched = kz::Favorites::instance().unwatched();
        for (auto& f : list) {
            std::string cover = f.cover;
            for (auto& o : list)
                if (cover.empty() && o.name == f.name && !o.cover.empty()) cover = o.cover;
            auto* card = new CoverCard(f.name, f.ruleName.empty() ? media::infoSource() : f.ruleName, cover);
            auto u = unwatched.find(f.name);
            if (u != unwatched.end()) card->setUnwatched(u->second);
            AnimeInfo info{f.bangumiId, f.name, cover};
            ui::onOpen(card, "打开", [info, f] { openAnime(info, f.ruleName, f.detailUrl); });
            card->registerAction("取消收藏", BUTTON_X, [card, f](View*) {
                bool now = kz::Favorites::instance().toggle(f);
                card->setBadge(now ? "" : "已取消");
                card->updateActionHint(BUTTON_X, now ? "取消收藏" : "重新收藏");
                return true;
            });
            grid->addCard(card);
        }
    }
};

}  // namespace

View* createRecommendTab() {
    if (media::isAnime()) return new RecommendTab();
    return new DoubanTab();
}
View* createFavoritesTab() { return new FavoritesTab(); }
