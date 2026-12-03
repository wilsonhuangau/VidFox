#include <algorithm>
#include <cctype>
#include <ctime>
#include <map>
#include <set>
#include <nlohmann/json.hpp>

#include "app/activities.hpp"
#include "app/cards.hpp"
#include "app/media.hpp"
#include "app/session.hpp"
#include "app/version.hpp"
#include "core/anime.hpp"
#include "core/bangumi.hpp"
#include "core/favorites.hpp"
#include "core/history.hpp"
#include "core/rust.hpp"
#include "core/storage.hpp"
#include "nxzoo/nxzoo.hpp"

using namespace brls;

namespace {

// Kazumi's official rule repository: the default when nothing was saved, and what a blank
// answer in the repository field falls back to. Kept in sync with rule::DEFAULT_REPO in Rust.
const char* const DEFAULT_REPO = "https://github.com/Predidit/KazumiRules";

std::string repoLabel(const std::string& url) {
    return url == DEFAULT_REPO ? url + "（默认）" : url;
}

std::string trimmed(std::string s) {
    auto notSpace = [](unsigned char c) { return !std::isspace(c); };
    s.erase(s.begin(), std::find_if(s.begin(), s.end(), notSpace));
    s.erase(std::find_if(s.rbegin(), s.rend(), notSpace).base(), s.end());
    return s;
}

// Base for tabs that load data off-thread.
class TabBox : public Box {
public:
    TabBox() : Box(Axis::COLUMN) {
        setGrow(1.0f);
        addView(ui::scrollList(&box));
    }
    ~TabBox() override { *alive = false; }

protected:
    Box* box = nullptr;
    std::shared_ptr<bool> alive = std::make_shared<bool>(true);
};

// ---- 每日放送 (Bangumi calendar) -------------------------------------------------------------
class CalendarTab : public TabBox {
public:
    CalendarTab() {
        panel = new ui::StatePanel("重试", [this] { load(); });
        box->addView(panel);
        list = new Box(Axis::COLUMN);
        box->addView(list);
        load();
    }

private:
    void load() {
        if (loading) return;
        loading = true;
        panel->set("正在获取 Bangumi 每日放送…", ui::focusInside(panel));  // a focused retry button stays
        auto data = std::make_shared<std::string>();
        auto err = std::make_shared<std::string>();
        ui::background(
            alive,
            [data, err] {
                *data = kz::bgmCalendar(err.get());  // last good copy when offline
            },
            [this, data, err] { render(*data, *err); });
    }

    void render(const std::string& text, const std::string& err) {
        loading = false;
        auto j = nlohmann::json::parse(text, nullptr, false);
        if (!j.is_array()) {
            panel->set("获取失败：" + err, true);
            return;
        }
        bool panelFocused = ui::focusInside(panel);
        list->clearViews();
        if (!err.empty()) list->addView(ui::statusNote("网络不可用，显示的是上次缓存。"));
        time_t now = time(nullptr);
        int today = localtime(&now)->tm_wday;  // 0 = Sunday
        if (today == 0) today = 7;
        // Today first, then the following days.
        std::vector<nlohmann::json> days(j.begin(), j.end());
        std::stable_sort(days.begin(), days.end(), [today](auto& a, auto& b) {
            int x = (a["weekday"].value("id", 0) - today + 7) % 7;
            int y = (b["weekday"].value("id", 0) - today + 7) % 7;
            return x < y;
        });
        View* first = nullptr;
        for (auto& d : days) {
            std::string wd = d["weekday"].value("cn", "");
            int id = d["weekday"].value("id", 0);
            auto items = d.value("items", nlohmann::json::array());
            list->addView(ui::header(wd + (id == today ? "（今天）" : ""), std::to_string(items.size()) + " 部"));
            std::vector<nlohmann::json> sorted(items.begin(), items.end());
            std::sort(sorted.begin(), sorted.end(), [](auto& a, auto& b) {
                return a.value("rank", 1 << 30) < b.value("rank", 1 << 30);
            });
            for (auto& it : sorted) {
                std::string name = it.value("name_cn", "");
                if (name.empty()) name = it.value("name", "");
                std::string score;
                if (it.contains("rating") && it["rating"].is_object()) {
                    char buf[32];
                    snprintf(buf, sizeof buf, "★ %.1f", it["rating"].value("score", 0.0));
                    score = buf;
                }
                kz::Favorite fav;
                fav.bangumiId = it.value("id", 0);
                fav.name = name;
                if (it.contains("images") && it["images"].is_object()) fav.cover = it["images"].value("common", "");
                bool isFav = kz::Favorites::instance().contains(fav.key());
                auto* c = ui::cell(name, detail(isFav, score));
                AnimeInfo info{fav.bangumiId, name, fav.cover};
                ui::onOpen(c, "打开", [info] { openAnime(info); });
                c->registerAction("收藏", BUTTON_X, [c, fav, score](View*) {
                    bool now = kz::Favorites::instance().toggle(fav);
                    c->setDetailText(detail(now, score));
                    Application::notify(now ? "已收藏：" + ui::clip(fav.name, 60) : "已取消收藏：" + ui::clip(fav.name, 60));
                    return true;
                });
                list->addView(c);
                if (!first) first = c;
            }
        }
        if (panelFocused && first) Application::giveFocus(first);
        panel->setVisibility(Visibility::GONE);
    }

    static std::string detail(bool fav, const std::string& score) {
        return fav ? (score.empty() ? "已收藏" : "已收藏 · " + score) : score;
    }

    ui::StatePanel* panel = nullptr;
    Box* list = nullptr;
    bool loading = false;
};

// ---- 历史 --------------------------------------------------------------------------------
class HistoryTab : public TabBox {
public:
    HistoryTab() {
        for (auto& e : kz::History::instance().entries())
            if (e.media == media::current()) entries.push_back(e);
        if (entries.empty()) {
            auto* p = new ui::StatePanel();
            p->set(std::string("还没有") + media::name() + "的观看记录。\n看过的内容会出现在这里，可以接着看。");
            box->addView(p);
            return;
        }
        head = ui::header("观看历史", "");
        box->addView(head);
        // Always-present row: A clears everything, and focus has somewhere to go afterwards.
        clearCell = ui::cell("清空观看历史", "动漫、电影、电视剧");
        ui::onOpen(clearCell, "清空", [this] { askClear(); });
        box->addView(clearCell);
        grid = new CardGrid();
        box->addView(grid);
        fill();
    }

private:
    // (Re)builds the cards from `entries`. Focus must not be inside the grid.
    void fill() {
        head->setSubtitle(std::to_string(entries.size()) + " 条");
        auto unwatched = kz::Favorites::instance().unwatched();
        for (size_t i = 0; i < entries.size(); i++) {
            const auto& e = entries[i];
            auto rec = kz::AnimeStore::instance().get(e.title);
            auto* card = new CoverCard(e.title, e.episodeName + " · " + clock(e.position), rec.cover);
            card->setBadge(e.ruleName);
            auto u = unwatched.find(e.title);
            if (u != unwatched.end()) card->setUnwatched(u->second);
            card->setProgress(e.duration > 0 ? (float)(e.position / e.duration) : 0.0f);
            ui::onOpen(card, "继续观看", [e] {
                auto rec = kz::AnimeStore::instance().get(e.title);
                // Open on the source that was being watched, unless the page already remembers one.
                openAnime({rec.bangumiId, e.title, rec.cover}, rec.ruleName.empty() ? e.ruleName : "",
                          rec.ruleName.empty() ? e.detailUrl : "");
            });
            card->registerAction("删除", BUTTON_X, [this, i](View*) {
                askRemove(i);
                return true;
            });
            card->registerAction("清空", BUTTON_Y, [this](View*) {
                askClear();
                return true;
            });
            grid->addCard(card);
        }
    }

    void askRemove(size_t i) {
        if (i >= entries.size()) return;
        auto e = entries[i];
        ui::confirm("删除这条观看记录？\n" + ui::clip(e.title, 60), [this, e] {
            // Runs after the dialog is gone and focus is back on the card that opened it.
            auto it = std::find_if(entries.begin(), entries.end(), [&](const kz::HistoryEntry& x) {
                return x.ruleName == e.ruleName && x.detailUrl == e.detailUrl;
            });
            if (it == entries.end()) return;
            size_t idx = it - entries.begin();
            kz::History::instance().remove(e.ruleName, e.detailUrl);
            entries.erase(it);
            // Cards after it shift left across rows, so rebuild the grid (it is at most 200 cards).
            ui::parkFocus(grid, clearCell);
            grid->clearCards();
            fill();
            if (grid->count() > 0) Application::giveFocus(grid->cardAt(std::min(idx, grid->count() - 1)));
            Application::notify("已删除：" + ui::clip(e.title, 60));
        });
    }

    static std::string clock(double seconds) {
        int s = seconds > 0 ? (int)seconds : 0;
        char buf[24];
        if (s >= 3600) snprintf(buf, sizeof buf, "%d:%02d:%02d", s / 3600, s / 60 % 60, s % 60);
        else snprintf(buf, sizeof buf, "%02d:%02d", s / 60, s % 60);
        return buf;
    }

    void askClear() {
        ui::confirm("清空全部观看历史（动漫、电影、电视剧）？", [this] {
            // Runs after the dialog is gone and focus is back on the card / row that opened it.
            kz::History::instance().clear();
            entries.clear();
            ui::parkFocus(grid, clearCell);
            grid->clearCards();
            head->setSubtitle("0 条");
            clearCell->setText("观看历史已清空");
            clearCell->setDetailText("");
            Application::notify("已清空观看历史");
        });
    }

    std::vector<kz::HistoryEntry> entries;  // this mode's entries, in grid order
    Header* head = nullptr;
    DetailCell* clearCell = nullptr;
    CardGrid* grid = nullptr;
};

// ---- 下载 --------------------------------------------------------------------------------
// One row per anime; its page is where single episodes are played, re-sourced and deleted.
class DownloadsTab : public TabBox {
public:
    DownloadsTab() {
        build();
        timer.setPeriod(1000);
        timer.setCallback([this] { refresh(); });
        timer.start();
    }
    ~DownloadsTab() override { timer.stop(); }

private:
    struct Summary {
        int done = 0, active = 0, paused = 0, failed = 0;
        std::string current;  // state text of the episode being downloaded
    };

    static std::map<std::string, Summary> summarize() {
        std::map<std::string, Summary> out;
        std::map<std::string, bool> mine;  // title -> belongs to the current mode
        int cur = media::current();
        for (auto& t : kz::DownloadManager::instance().tasks()) {
            auto it = mine.find(t.title);
            if (it == mine.end()) it = mine.emplace(t.title, kz::AnimeStore::instance().get(t.title).media == cur).first;
            if (!it->second) continue;
            auto& s = out[t.title];
            switch (t.state) {
                case kz::DownloadState::Done: s.done++; break;
                case kz::DownloadState::Paused: s.paused++; break;
                case kz::DownloadState::Failed: s.failed++; break;
                default:
                    s.active++;
                    if (t.state == kz::DownloadState::Running) s.current = t.episodeName + " " + t.stateLabel;
            }
            if (t.state == kz::DownloadState::Done && t.stateLabel.rfind("整理中", 0) == 0)
                s.current = t.episodeName + " " + t.stateLabel;
        }
        return out;
    }

    static std::string describe(const Summary& s) {
        std::string r = std::to_string(s.done) + " 集已下载";
        if (s.active) r += " · " + std::to_string(s.active) + " 下载中";
        if (s.paused) r += " · " + std::to_string(s.paused) + " 暂停";
        if (s.failed) r += " · " + std::to_string(s.failed) + " 失败";
        if (!s.current.empty()) r += " · " + s.current;
        return r;
    }

    static std::string total(const Summary& s) {
        return std::to_string(s.done + s.active + s.paused + s.failed) + " 集";
    }

    void build() {
        auto all = summarize();
        std::string what = media::title();
        box->addView(ui::header("下载", media::name()));
        emptyText = "下载列表为空。\n在" + what + "的剧集上按 X 下载单集，按 Y 批量下载。";
        // Focusable, outside `rows`: focus parks here while the rows are rebuilt.
        pathRow = new ui::ItemRow("保存位置", kz::dataPath("downloads"));
        box->addView(pathRow);
        rows = new Box(Axis::COLUMN);
        box->addView(rows);
        buildRows(all);
    }

    // One row per title; rebuilt (refresh) when the set of titles changes.
    void buildRows(const std::map<std::string, Summary>& all) {
        cells.clear();
        shown.clear();
        if (all.empty()) {
            auto* p = new ui::StatePanel();
            p->set(emptyText);
            rows->addView(p);
        }
        for (auto& [title, sum] : all) {
            auto* c = new ui::ItemRow(title, describe(sum), total(sum));
            std::string t = title;
            ui::onOpen(c, "管理", [t] {
                auto rec = kz::AnimeStore::instance().get(t);
                openAnime({rec.bangumiId, t, rec.cover});
            });
            c->registerAction("全部暂停/继续", BUTTON_X, [t](View*) {
                auto s = summarize()[t];
                int n = s.active ? kz_dl_batch(t.c_str(), "pause") : kz_dl_batch(t.c_str(), "resume");
                Application::notify((s.active ? "已暂停 " : "已继续 ") + std::to_string(n) + " 集");
                return true;
            });
            c->registerAction("删除", BUTTON_Y, [t](View*) {
                ui::confirm("删除「" + ui::clip(t, 60) + "」的全部下载和文件？", [t] {
                    Application::notify("已删除 " + std::to_string(kz_dl_batch(t.c_str(), "delete_all")) + " 集");
                });
                return true;
            });
            rows->addView(c);
            cells[title] = c;
            shown.push_back(title);
        }
    }

    void refresh() {
        if (!pathRow) return;
        auto all = summarize();
        // A title appeared or vanished (queued from a detail page, deleted): rebuild the rows,
        // but only while nothing sits on top of the home screen (a dialog or page would hold a
        // focus-stack pointer to a row about to be freed).
        std::vector<std::string> now;
        for (auto& [title, sum] : all) now.push_back(title);
        if (now != shown && Application::getActivitiesStack().size() <= 1) {
            // Keep the cursor on the same title when it is still listed.
            std::string focused;
            for (auto& [title, c] : cells)
                if (ui::focusInside(c)) focused = title;
            ui::parkFocus(rows, pathRow);
            rows->clearViews();
            buildRows(all);
            if (!focused.empty() && cells.count(focused)) Application::giveFocus(cells[focused]);
            return;
        }
        for (auto& [title, c] : cells) {
            auto it = all.find(title);
            if (it == all.end()) continue;
            c->setSub(describe(it->second));
            c->setTrailing(total(it->second));
        }
    }

    std::map<std::string, ui::ItemRow*> cells;
    std::vector<std::string> shown;
    std::string emptyText;
    ui::ItemRow* pathRow = nullptr;
    Box* rows = nullptr;
    RepeatingTimer timer;
};

// ---- 设置 (the tab is still called RulesTab: it started as the 规则 page) ----------------------
class RulesTab : public TabBox {
public:
    RulesTab() { build(); }

private:
    // A settings switch: title left, 开 / 关 right.
    DetailCell* toggleCell(const std::string& title, bool on, std::function<void(bool)> set) {
        auto* c = ui::cell(title, on ? "开" : "关");
        c->registerClickAction([c, on, set](View*) mutable {
            on = !on;
            set(on);
            c->setDetailText(on ? "开" : "关");
            return true;
        });
        return c;
    }

    void build() {
        auto& store = kz::RuleStore::instance();
        auto rules = store.all();
        int supported = 0;
        for (auto& r : rules) supported += r.supported();

        box->addView(ui::header("播放"));
        box->addView(toggleCell("省电画面缩放", kz_settings_fast_scale(), [](bool on) { kz_settings_set_fast_scale(on); }));
        box->addView(ui::note("开：用简单的双线性缩放，GPU 负担小、更省电，掌机屏幕上画质差别很小。"
                              "关：用 mpv 默认的高质量缩放。从下一集开始生效。"));

        box->addView(ui::header("下载"));
        auto* workers = ui::cell("同时下载的分片数", std::to_string(kz_settings_download_workers()));
        workers->registerClickAction([workers](View*) {
            std::vector<std::string> items;
            for (int n = 1; n <= 16; n++)
                items.push_back(std::to_string(n) + (n == 10 ? "（默认）" : n > 12 ? "（源站可能限流）" : ""));
            auto* dd = new Dropdown("同时下载的分片数", items, [workers](int i) {
                if (i < 0) return;
                kz_settings_set_download_workers(i + 1);
                workers->setDetailText(std::to_string(i + 1));
            }, kz_settings_download_workers() - 1);
            Application::pushActivity(new Activity(dd));
            return true;
        });
        box->addView(workers);
        box->addView(ui::note("越多越快，最多 16。太多时有些源站会拒绝连接或限速，"
                              "连接被拒时会自动减少。从下一集开始生效。"));

        box->addView(ui::header("广告"));
        box->addView(toggleCell("跳过视频里插入的广告", kz_settings_skip_ads(), [](bool on) { kz_settings_set_skip_ads(on); }));
        box->addView(ui::note("有些源在 m3u8 里插入广告片段。播放和下载前会检查：夹在分段标记之间、时长很短、"
                              "且地址、分辨率、流结构或码率和正片不一样的片段会被去掉。从下一集开始生效。"));

        if (!media::isAnime()) buildVodSettings();
        addAbout();

        if (media::isAnime()) {
            box->addView(ui::header("规则"));
            box->addView(ui::note("影狐不内置任何规则。和 Kazumi 一样，默认从 Kazumi 官方规则仓库（github.com/Predidit/KazumiRules）"
                                  "下载规则，按「更新规则」获取；也可以换成别的 Kazumi 规则格式仓库（含 index.json 的目录或 GitHub 仓库地址），"
                                  "规则由第三方维护，请只使用你有权访问的内容来源。"
                                  "本机版不运行网页，只有能直接在页面里找到 m3u8/mp4 的源可以播放；需要验证码或 JS 解析的源会在搜索时显示原因。"));
        }
        checkRow = new ui::ItemRow("检测并测速所有规则源", "");
        ui::onOpen(checkRow, "检测", [this] {
            if (checking) {
                kz_check_cancel();
                checkRow->setSub("正在停止…");
                return;
            }
            if (!kz_check_start()) return;
            checking = true;
            checkRow->setSub("开始检测…");
            timer.setPeriod(500);
            timer.setCallback([this] { pollCheck(); });
            timer.start();
        });
        box->addView(checkRow);
        // A check started earlier keeps running in the core while the tab is closed.
        auto st = nlohmann::json::parse(kz::take(kz_check_status()), nullptr, false);
        if (st.is_object() && st.value("running", false)) {
            checking = true;
            timer.setPeriod(500);
            timer.setCallback([this] { pollCheck(); });
            timer.start();
        }
        box->addView(ui::note(std::string("逐个搜索热门") + media::title() + "、解析第 1 集并真正下载开头一段来测速（约 1–3 分钟）。"
                              "搜不到热门片时会改用当季新番、常见词（采集站用最新更新）和别的源测通的片再试。"
                              "完成后开启能下载且最快的 10 个源，失效的关闭；什么都搜不到的源无法判断，保持原状。列表按速度排序。每条线路都会测，"
                              "不能下载的线路自动屏蔽（在源上按 Y 查看和恢复）。检测中再按 A 停止。"
                              + (media::isAnime() ? "" : "电影和电视剧共用同一组采集站。")));
        blacklistRow = new ui::ItemRow("失效源黑名单", "");
        refreshBlacklistRow();
        ui::onOpen(blacklistRow, "管理", [this] { openBlacklist(); });
        box->addView(blacklistRow);
        box->addView(ui::note("检测时域名解析不到、停放或出售、搜索页 404 的源会加入黑名单，之后的检测直接跳过。"
                              "有些网站只是在你所在的国家或网络打不开，换了网络或代理后可以清空黑名单再检测。"
                              "规则更新到新版本后会自动重新检测。"));
        if (media::isAnime()) {
            // repo() is the saved address, or KazumiRules when none was saved.
            std::string repo = kz::RuleStore::instance().repo();
            auto* repoRow = new ui::ItemRow("规则仓库地址", repoLabel(repo));
            auto* allRules = toggleCell("下载全部规则（含已弃用）", kz_settings_rule_all(), [](bool on) {
                kz_settings_set_rule_all(on);
            });
            auto* update = new ui::ItemRow("更新规则", std::to_string(rules.size()) + " 个规则，" +
                                                           std::to_string(supported) + " 个可用于本机");
            ui::onOpen(repoRow, "输入地址", [this, repoRow, update] {
                // Pre-fill with the saved address so it can be edited instead of retyped.
                ui::openKeyboard("输入规则仓库地址（留空用默认 KazumiRules）", kz::RuleStore::instance().repo(),
                                 [this, repoRow, update](std::string url) {
                                     url = trimmed(std::move(url));
                                     if (url.empty()) url = DEFAULT_REPO;  // blank answer = official default
                                     repoRow->setSub(repoLabel(url));
                                     updateRules(url, update, repoRow);
                                 }, true, 240);  // erased answer = default; URLs need more than 48 chars
            });
            ui::onOpen(update, "更新", [this, update, repoRow] { updateRules("", update, repoRow); });
            box->addView(repoRow);
            box->addView(allRules);
            box->addView(ui::note("开：更新规则时列出 GitHub 仓库里的全部 .json（包括上游标记已弃用、没写进 index.json 的规则），"
                                  "尽量恢复更多源。这些规则不少已失效，更新后建议再跑一次「检测并测速」。只支持 GitHub 仓库地址；"
                                  "自建仓库仍按 index.json 下载。关：只下载 index.json 里的规则。"));
            box->addView(update);
            auto* reset = new ui::ItemRow("恢复默认规则仓库", "github.com/Predidit/KazumiRules");
            ui::onOpen(reset, "恢复", [this, repoRow, update] {
                repoRow->setSub(repoLabel(DEFAULT_REPO));
                updateRules(DEFAULT_REPO, update, repoRow);
            });
            box->addView(reset);
        }
        rulesBox = new Box(Axis::COLUMN);
        box->addView(rulesBox);
        buildRuleList();
    }

    void updateRules(const std::string& url, ui::ItemRow* row, ui::ItemRow* repoRow = nullptr) {
        row->setSub("正在下载规则…");
        auto n = std::make_shared<int>(0);
        auto err = std::make_shared<std::string>();
        bool all = kz_settings_rule_all();
        ui::background(
            alive, [url, n, err, all] {
                *n = all ? kz::RuleStore::instance().updateFromRepoAll(url, err.get())
                         : kz::RuleStore::instance().updateFromRepo(url, err.get());
            },
            [row, repoRow, n, err] {
                // Show what was actually saved, so a failed download does not leave a new
                // address on screen that the app will not use the next time either.
                if (repoRow) repoRow->setSub(repoLabel(kz::RuleStore::instance().repo()));
                row->setSub(*n >= 0 ? "已更新 " + std::to_string(*n) + " 个规则（切换标签后刷新列表）" : "更新失败：" + *err);
            });
    }

    // 关于: version, project, upstream, licence. (The version used to be in the title bar.)
    void addAbout() {
        box->addView(ui::header("关于"));
        box->addView(ui::cell("版本", kz::versionLabel()));
        box->addView(ui::cell("项目", "影狐 VidFox · Kazumi 的 Switch 移植 · NX Zoo 系列", 520));
        box->addView(ui::cell("GitHub", nxzoo::repoLabel(), 520));
        box->addView(ui::cell("上游", "github.com/Predidit/Kazumi", 520));
        box->addView(ui::cell("信息来源", media::isAnime() ? "Bangumi" : "豆瓣"));
        box->addView(ui::cell("许可证", "GPL-3.0"));
        box->addView(ui::cell("数据目录", kz::dataRoot(), 520));
        box->addView(ui::header("更新与反馈"));
        for (auto* v : nxzoo::settingsCells()) box->addView(v);
    }

    // 电影 / 电视剧: the 采集站 list is a subscription (LibreTV / MoonTV config.json, TVBox).
    void buildVodSettings() {
        box->addView(ui::header("采集站", "电影 / 电视剧的播放源"));
        box->addView(ui::note("采集站是 MacCMS 资源站的 JSON 接口（…/api.php/provide/vod），LibreTV、MoonTV、TVBox 用的也是它们，"
                              "直接给出 m3u8，不需要网页解析。影狐不内置任何采集站，请填入你自己选择的订阅地址："
                              "LibreTV / MoonTV 的 config.json（api_site）、TVBox 配置（type 1 的站点）、或它们的 Base58/Base64 编码。"
                              "也可以把这样的配置以任意名字的 txt 文件放到规则目录（" + kz::dataPath("rules") +
                              "），影狐会读取其中所有 txt（支持 JSON / Base58 / Base64，一行一个也行），和订阅合并并按接口地址去重；"
                              "应用自己的日志等 txt 会自动跳过。请只使用你有权访问的内容来源，订阅和内容与本项目无关。"));
        std::string sub = kz::take(kz_vod_subscription());
        auto* subRow = new ui::ItemRow("订阅地址", sub.empty() ? kNoSubscription : sub);
        ui::onOpen(subRow, "输入地址", [this, subRow] {
            ui::openKeyboard("输入订阅地址（http…）", kz::take(kz_vod_subscription()), [this, subRow](std::string url) {
                subRow->setSub("正在下载订阅…");
                subscribe(url, subRow);
            }, false, 240);  // subscription URLs are often long
        });
        box->addView(subRow);
        auto* refresh = new ui::ItemRow("更新订阅", "重新下载订阅地址里的采集站列表");
        ui::onOpen(refresh, "更新", [this, refresh] {
            refresh->setSub("正在更新…");
            subscribe("", refresh);
        });
        box->addView(refresh);
        auto* local = new ui::ItemRow("读取本地 TXT 源", "重新读取规则目录里所有 txt 并合并采集站");
        ui::onOpen(local, "读取", [local] {
            int n = kz_vod_reload_sources();
            local->setSub(n >= 0 ? "已读取，共 " + std::to_string(n) + " 个采集站（切换标签后刷新列表）" : "读取失败");
        });
        box->addView(local);
        auto* reset = new ui::ItemRow("清除订阅", "忘掉订阅地址；本地 TXT 源会保留");
        ui::onOpen(reset, "清除", [reset, subRow] {
            ui::confirm("清除订阅地址？本地 TXT 源会保留（删除文件才会移除）。", [reset, subRow] {
                kz_vod_reset();
                reset->setSub("已清除（切换标签后刷新列表）");
                subRow->setSub(kNoSubscription);
            });
        });
        box->addView(reset);
    }

    static constexpr const char* kNoSubscription = "未设置";

    void subscribe(const std::string& url, ui::ItemRow* row) {
        auto n = std::make_shared<int>(-1);
        auto err = std::make_shared<std::string>();
        ui::background(
            alive,
            [url, n, err] {
                char* e = nullptr;
                *n = kz_vod_subscribe(url.c_str(), &e);
                if (e) *err = kz::take(e);
            },
            [row, n, err] {
                row->setSub(*n >= 0 ? "已载入 " + std::to_string(*n) + " 个采集站（切换标签后刷新列表）" : *err);
            });
    }

    // Rule rows, fastest first (by the last check), then the other supported ones; each
    // title carries the check result. Rebuilt after a check while focus is on checkRow.
    void buildRuleList() {
        ui::parkFocus(rulesBox, checkRow);
        rulesBox->clearViews();
        blacklisted = blacklist();
        auto& store = kz::RuleStore::instance();
        std::vector<kz::Rule> list;
        for (auto& r : store.all())
            if (r.supported()) list.push_back(r);
        std::stable_sort(list.begin(), list.end(), [](const kz::Rule& a, const kz::Rule& b) {
            int ra = kz::RuleStore::playableRank(a.name), rb = kz::RuleStore::playableRank(b.name);
            if ((ra >= 0) != (rb >= 0)) return ra >= 0;
            return ra >= 0 && ra < rb;
        });
        rulesBox->addView(ui::header(media::sources(), std::to_string(list.size()) + " 个"));
        if (list.empty()) {
            auto* p = new ui::StatePanel();
            p->set(std::string("没有可用的") + media::sources() + "。");
            rulesBox->addView(p);
        }
        for (auto& r : list) {
            auto* c = new BooleanCell();
            std::string name = r.name;
            c->init(ruleTitle(r), store.isEnabled(r.name), [name](bool on) { kz::RuleStore::instance().setEnabled(name, on); });
            c->title->setSingleLine(true);
            kz::Rule rule = r;
            c->registerAction("线路", BUTTON_Y, [this, c, rule](View*) {
                openLines(c, rule);
                return true;
            });
            rulesBox->addView(c);
        }
        bool anyUnsupported = false;
        for (auto& r : store.all()) anyUnsupported |= !r.supported();
        if (anyUnsupported) rulesBox->addView(ui::header("暂不支持", "API 模式规则"));
        for (auto& r : store.all())
            if (!r.supported()) {
                auto* c = ui::cell(r.name, "API 模式");
                c->setTextColor(ui::clr::textFaint());
                rulesBox->addView(c);
            }
    }

    std::map<std::string, std::string> blacklist() {
        std::map<std::string, std::string> m;
        auto j = nlohmann::json::parse(kz::take(kz_rules_blacklist()), nullptr, false);
        if (j.is_array())
            for (auto& e : j) m[e.value("name", "")] = e.value("reason", "");
        return m;
    }

    void refreshBlacklistRow() {
        if (!blacklistRow) return;
        auto m = blacklist();
        std::string names;
        for (auto& [n, _] : m) names += (names.empty() ? "" : "、") + n;
        blacklistRow->setSub(m.empty() ? "空" : std::to_string(m.size()) + " 个：" + ui::clip(names, 60));
    }

    // First entry clears the list; the others remove one source each.
    void openBlacklist() {
        auto m = blacklist();
        if (m.empty()) {
            Application::notify("黑名单是空的");
            return;
        }
        std::vector<std::string> names{""}, labels{"清空黑名单（" + std::to_string(m.size()) + " 个）"};
        for (auto& [n, why] : m) {
            names.push_back(n);
            labels.push_back(ui::clip(n, 24) + "  " + ui::clip(why, 60));
        }
        auto* dd = new Dropdown("失效源黑名单（A 移出）", labels, [this, names](int i) {
            if (i < 0 || i >= (int)names.size()) return;
            int n = kz_rules_blacklist_remove(names[i].c_str());
            Application::notify(i == 0 ? "已清空黑名单（" + std::to_string(n) + " 个），下次检测会重新测试"
                                       : "已移出黑名单：" + names[i]);
            refreshBlacklistRow();
            buildRuleList();
        });
        Application::pushActivity(new Activity(dd));
    }

    // Name, version, check result and how many lines are blocked.
    std::string ruleTitle(const kz::Rule& r) {
        std::string title = ui::clip(media::isAnime() ? r.name + "  v" + r.version : r.name, 48);
        auto it = checkNotes.find(r.name);
        int64_t speed = kz_rules_speed(r.name.c_str());
        if (it != checkNotes.end()) title += "  " + it->second;
        else if (blacklisted.count(r.name)) title += "  ⛔ 黑名单：" + blacklisted[r.name];
        else if (speed > 0) title += "  ✓ " + speedText(speed);
        else if (speed == 0) title += "  ✗ 无法下载";
        auto lines = nlohmann::json::parse(kz::take(kz_rules_lines(r.name.c_str())), nullptr, false);
        size_t blocked = lines.is_object() && lines["blocked"].is_array() ? lines["blocked"].size() : 0;
        if (blocked) title += "  · 屏蔽 " + std::to_string(blocked) + " 条线路";
        return title;
    }

    // The lines of a source from the last check; A blocks / unblocks one. Blocked lines are
    // left out of episode lists (all are shown when every line of a title is blocked).
    void openLines(BooleanCell* cell, const kz::Rule& rule) {
        auto j = nlohmann::json::parse(kz::take(kz_rules_lines(rule.name.c_str())), nullptr, false);
        if (!j.is_object()) return;
        std::vector<std::string> names, labels;
        std::set<std::string> blocked;
        for (auto& b : j["blocked"]) blocked.insert(b.get<std::string>());
        auto add = [&](const std::string& n, const std::string& state) {
            names.push_back(n);
            labels.push_back((blocked.count(n) ? "【已屏蔽】" : "") + ui::clip(n, 40) + "  " + state);
        };
        for (auto& l : j["checked"]) {
            std::string n = l.value("name", "");
            add(n, l.value("ok", false) ? "✓ 可下载" : ui::clip("✗ " + l.value("detail", ""), 50));
        }
        for (auto& b : blocked)
            if (std::find(names.begin(), names.end(), b) == names.end()) add(b, "");
        if (names.empty()) {
            Application::notify("还没有线路信息：先运行「检测并测速所有规则源」");
            return;
        }
        auto* dd = new Dropdown(ui::clip(rule.name, 30) + " · 线路（A 屏蔽/恢复）", labels, [this, cell, rule, names, blocked](int i) {
            if (i < 0 || i >= (int)names.size()) return;
            bool block = !blocked.count(names[i]);
            kz_rules_set_line_blocked(rule.name.c_str(), names[i].c_str(), block);
            cell->title->setText(ruleTitle(rule));
            Application::notify((block ? "已屏蔽线路：" : "已恢复线路：") + ui::clip(names[i], 40));
        });
        Application::pushActivity(new Activity(dd));
    }

    static std::string speedText(int64_t bps) {
        char buf[32];
        if (bps >= 1048576) snprintf(buf, sizeof buf, "%.1f MB/s", bps / 1048576.0);
        else snprintf(buf, sizeof buf, "%lld KB/s", (long long)(bps / 1024));
        return buf;
    }

    void pollCheck() {
        auto st = nlohmann::json::parse(kz::take(kz_check_status()), nullptr, false);
        if (!st.is_object()) return;
        int done = st.value("done", 0), total = st.value("total", 0), ok = 0;
        for (auto& o : st["results"]) ok += o.value("status", "") == "ok";
        if (st.value("running", false)) {
            checkRow->setSub("检测中 " + std::to_string(done) + "/" + std::to_string(total) + "，可下载 " +
                             std::to_string(ok) + " 个（A 停止）");
            return;
        }
        timer.stop();
        checking = false;
        checkNotes.clear();
        for (auto& o : st["results"]) {
            std::string status = o.value("status", "");
            std::string note = status == "ok"     ? "✓ " + speedText(o.value("speed", (int64_t)0))
                               : status == "fail" ? "✗ " + o.value("stage", "") + "：" + o.value("detail", "")
                                                  : "? 未验证（保持原状）：" + o.value("detail", "");
            checkNotes[o.value("name", "")] = ui::clip(note, 60);
        }
        if (st["applied"].is_object()) {
            int on = st["applied"].value("enabled", 0), unknown = 0, skipped = st.value("skipped", 0);
            for (auto& o : st["results"]) unknown += o.value("status", "") == "unknown";
            checkRow->setSub("完成：" + std::to_string(ok) + " 个可下载，已开启最快的 " + std::to_string(on) + " 个" +
                             (unknown ? "；" + std::to_string(unknown) + " 个没搜到可测的片，保持原状" : "") +
                             (skipped ? "；跳过黑名单 " + std::to_string(skipped) + " 个" : ""));
            refreshBlacklistRow();
        } else {
            checkRow->setSub("已停止（" + std::to_string(done) + "/" + std::to_string(total) + "），未更改");
        }
        buildRuleList();
    }

    ui::ItemRow* checkRow = nullptr;
    ui::ItemRow* blacklistRow = nullptr;
    std::map<std::string, std::string> blacklisted;
    Box* rulesBox = nullptr;
    bool checking = false;
    std::map<std::string, std::string> checkNotes;
    RepeatingTimer timer;
};

}  // namespace

View* createCalendarTab() { return new CalendarTab(); }
View* createHistoryTab() { return new HistoryTab(); }
View* createDownloadsTab() { return new DownloadsTab(); }
View* createRulesTab() { return new RulesTab(); }

// The home screen of one mode. ZL / ZR switch 动漫 → 电影 → 电视剧 (wrapping); the whole frame is
// rebuilt for the new mode.
View* MainActivity::createContentView() {
    int m = media::current();
    auto* tabs = new TabFrame();
    tabs->addTab("推荐", createRecommendTab);
    tabs->addTab("搜索", createSearchTab);
    if (m == media::Anime) tabs->addTab("每日放送", createCalendarTab);
    tabs->addTab("收藏", createFavoritesTab);
    tabs->addTab("历史", createHistoryTab);
    tabs->addTab("下载", createDownloadsTab);
    tabs->addSeparator();
    tabs->addTab("设置", createRulesTab);
    auto* frame = new AppletFrame(tabs);
    std::string bar;
    for (int i = 0; i < media::Count; i++) bar += i == m ? std::string("【") + media::name(i) + "】" : std::string(" ") + media::name(i) + " ";
    ui::setFrameTitle(frame, "影狐   " + bar);  // the version lives in 设置 → 关于
    int prev = (m + media::Count - 1) % media::Count, next = (m + 1) % media::Count;
    frame->registerAction(std::string("◀ ") + media::name(prev), BUTTON_LT, [this, prev](View*) {
        switchMode(prev);
        return true;
    });
    frame->registerAction(std::string(media::name(next)) + " ▶", BUTTON_RT, [this, next](View*) {
        switchMode(next);
        return true;
    });
    return frame;
}

void MainActivity::switchMode(int m) {
    if (switching) return;
    switching = true;
    // Rebuilt on the next frame, outside the action of a view that is about to be freed.
    brls::sync([this, m] {
        kz_media_set(m);
        View* fresh = createContentView();
        // Focus moves into the new tree first, so nothing focused is freed with the old one
        // (borealis would call onFocusLost on it later).
        Application::giveFocus(fresh);
        setContentView(fresh);  // deletes the old frame
        fresh->willAppear(true);
        Application::giveFocus(fresh);
        Application::notify(std::string("已切换到") + media::name(m));
        switching = false;
    });
}
