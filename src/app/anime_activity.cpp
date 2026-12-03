// 番剧页: one page per anime, modelled on Kazumi's info page. Left: cover + Bangumi info.
// Right: title, summary, actions, then three horizontal tabs: 剧集 (the episode grid of the
// chosen source: play / download), 播放源 (the sources that found this anime, searched in
// parallel) and 下载 (this anime's downloads). Focusing a tab, or ZL / ZR, switches it.
//
// All page state (search, automatic source choice and checking, episode lists, continue
// watching) lives in the Rust core (rust/src/page.rs). This view polls its snapshot, renders
// what changed and forwards input as commands.
#include "app/media.hpp"
#include <nlohmann/json.hpp>
#include <algorithm>
#include <map>
#include <set>

#include "app/activities.hpp"
#include "app/cards.hpp"
#include "core/rust.hpp"

using namespace brls;

namespace {


// Focusable tile in the episode grid: name + download status.
class EpisodeChip : public Box {
public:
    explicit EpisodeChip(const std::string& name) : Box(Axis::COLUMN) {
        setFocusable(true);
        setWidth(kWidth);
        setShrink(0);
        setHeight(kHeight);
        setMargins(0, ui::sp::m, ui::sp::m, 0);
        setPadding(ui::sp::s, ui::sp::m - 2, ui::sp::s, ui::sp::m - 2);
        setCornerRadius(6);
        setBackgroundColor(ui::clr::surface());
        setJustifyContent(JustifyContent::CENTER);
        title = ui::line(name, ui::fs::body, ui::clr::text());  // a focused long name scrolls
        addView(title);
        status = ui::line("", 13, ui::clr::ok());
        addView(status);
    }
    void setStatus(const std::string& s) {
        std::string v = ui::flat(s);
        if (v == statusText) return;  // polled every second; skip needless layouts
        status->setText(statusText = v);
    }

    static constexpr float kWidth = 160, kHeight = 62;
    static constexpr int kPerRow = 5;  // 5 x (160 + 12) fits the page next to the cover column

private:
    Label* title;
    Label* status;
    std::string statusText;
};

// A tab page of the detail page. Hidden pages stay in the tree (their rows keep their state), so
// they must refuse focus: borealis' Box hands out a focusable child even when the box itself is
// GONE, and D-pad navigation would land in an invisible page.
class Pane : public Box {
public:
    Pane() : Box(Axis::COLUMN) {}
    View* getDefaultFocus() override { return getVisibility() == Visibility::VISIBLE ? Box::getDefaultFocus() : nullptr; }
};

// One tab of the detail page's tab bar: name (+ count), accent underline when selected.
class PageTab : public Box {
public:
    explicit PageTab(const std::string& name) : Box(Axis::COLUMN), name(name) {
        setFocusable(true);
        setAlignItems(AlignItems::CENTER);
        setPadding(ui::sp::s, ui::sp::l + 2, ui::sp::xs, ui::sp::l + 2);
        setMarginRight(ui::sp::s);
        setHighlightCornerRadius(6);
        label = ui::line(name, ui::fs::heading, ui::clr::textDim());
        addView(label);
        underline = new Box(Axis::ROW);
        underline->setWidth(32);
        underline->setHeight(3);
        underline->setCornerRadius(1.5f);
        underline->setMarginTop(6);
        underline->setBackgroundColor(ui::clr::accent());
        underline->setVisibility(Visibility::INVISIBLE);  // keeps its height: tabs don't jump
        addView(underline);
    }
    void setSelected(bool on) {
        label->setTextColor(on ? ui::clr::text() : ui::clr::textDim());
        underline->setVisibility(on ? Visibility::VISIBLE : Visibility::INVISIBLE);
    }
    // "播放源 3"; 0 or less shows the name only.
    void setCount(int n) {
        std::string t = n > 0 ? name + " " + std::to_string(n) : name;
        if (t != shown) label->setText(shown = t);
    }

private:
    std::string name, shown;
    Label* label;
    Box* underline;
};

class AnimeActivity : public Activity {
public:
    AnimeActivity(AnimeInfo a, const std::string& ruleName, const std::string& detailUrl, const std::string& resultTitle)
        : anime(std::move(a)) {
        page = kz_page_open(anime.name.c_str(), anime.bangumiId, anime.cover.c_str(), ruleName.c_str(),
                            detailUrl.c_str(), resultTitle.c_str());
    }

    ~AnimeActivity() override {
        *alive = false;
        timer.stop();
        kz_page_free(page);
    }

    View* createContentView() override {
        auto* root = new Box(Axis::ROW);
        root->setGrow(1.0f);
        buildLeft(root);
        buildRight(root);
        auto* frame = new AppletFrame(root);
        ui::setFrameTitle(frame, anime.name);
        frame->registerAction("上一栏", BUTTON_LT, [this](View*) {
            stepTab(-1);
            return true;
        }, true);
        frame->registerAction("切换栏目", BUTTON_RT, [this](View*) {
            stepTab(1);
            return true;
        });

        poll();
        refreshDownloads();
        timer.setPeriod(400);
        timer.setCallback([this] { tick(); });
        timer.start();
        return frame;
    }

    void onResume() override {
        seenVersion = 0;  // history / favourites may have changed while the player was open
        poll();
        refreshDownloads();
    }

private:
    // ---- layout -----------------------------------------------------------------------------
    void buildLeft(Box* root) {
        auto* left = new Box(Axis::COLUMN);
        left->setWidth(kLeftWidth);
        left->setPadding(30, 20, 30, 40);
        cover = new Image();
        cover->setWidth(240);
        cover->setHeight(336);
        cover->setScalingType(ImageScalingType::FILL);
        cover->setCornerRadius(8);
        cover->setBackgroundColor(ui::clr::cover());
        left->addView(cover);
        // Score / rank / date / episode count: a few short lines.
        meta = ui::para("", ui::fs::body - 1, ui::clr::text(), 4);
        meta->keepBreaks(true);
        meta->setMarginTop(ui::sp::l);
        left->addView(meta);
        tags = ui::para("", ui::fs::caption, ui::clr::textDim(), 4);
        tags->setMarginTop(ui::sp::s);
        left->addView(tags);
        root->addView(left);
    }

    void buildRight(Box* root) {
        Box* c;
        auto* frame = ui::scrollList(&c);
        c->setPadding(30, 40, 40, 10);
        root->addView(frame);

        titleLabel = ui::para(anime.name, ui::fs::title, nvgRGB(255, 255, 255), 2);
        c->addView(titleLabel);
        originalLabel = ui::line("", ui::fs::small, ui::clr::textDim());
        originalLabel->setMarginTop(ui::sp::xs);
        originalLabel->setVisibility(Visibility::GONE);
        c->addView(originalLabel);

        // Summary: four lines at most; A opens the full text (scrolling dialog).
        summaryBox = new Box(Axis::COLUMN);
        summaryBox->setFocusable(true);
        summaryBox->setMarginTop(ui::sp::m);
        summaryBox->setPadding(ui::sp::s, ui::sp::s, ui::sp::s, ui::sp::s);
        summaryBox->setCornerRadius(6);
        summary = ui::para("正在获取简介…", ui::fs::small, ui::clr::textSecondary(), 4);
        summaryBox->addView(summary);
        ui::onOpen(summaryBox, "查看简介", [this] {
            if (!fullSummary.empty()) ui::textDialog(fullSummary);
        });
        c->addView(summaryBox);

        // Action buttons.
        auto* actions = new Box(Axis::ROW);
        actions->setMarginTop(ui::sp::l);
        playButton = ui::button("▶ 开始观看", &BUTTONSTYLE_PRIMARY, [this] { playContinue(); });
        playButton->setMaxWidth(420);
        actions->addView(playButton);
        favButton = ui::button("☆ 收藏", &BUTTONSTYLE_BORDERED, [this] {
            bool now = kz_page_toggle_favorite(page);
            Application::notify(now ? "已收藏：" + ui::clip(anime.name, 60) : "已取消收藏：" + ui::clip(anime.name, 60));
            poll();
        });
        actions->addView(favButton);
        actions->addView(ui::button("换关键词搜索", &BUTTONSTYLE_BORDERED, [this] {
            ui::openKeyboard("搜索关键词", keyword.empty() ? anime.name : keyword, [this](std::string kw) {
                kz_page_search(page, kw.c_str());
                poll();
            });
        }));
        c->addView(actions);

        // Tab bar: 剧集 / 播放源 / 下载.
        auto* bar = new Box(Axis::ROW);
        bar->setMarginTop(ui::sp::xl);
        bar->setMarginBottom(ui::sp::s);
        bar->setLineColor(ui::clr::divider());
        bar->setLineBottom(1);
        const char* names[kTabs] = {"剧集", "播放源", "下载"};
        for (int i = 0; i < kTabs; i++) {
            tabs[i] = new PageTab(names[i]);
            tabs[i]->getFocusEvent()->subscribe([this, i](View*) { selectTab(i); });
            bar->addView(tabs[i]);
            panes[i] = new Pane();
            panes[i]->setVisibility(i == curTab ? Visibility::VISIBLE : Visibility::GONE);
        }
        tabs[curTab]->setSelected(true);
        c->addView(bar);
        for (auto* p : panes) c->addView(p);

        // 剧集: which source / entry, line and page pickers, the chips.
        Box* ep = panes[TabEpisodes];
        episodesInfo = ui::line("", ui::fs::small, ui::clr::textDim());
        episodesInfo->setMargins(ui::sp::s, ui::sp::s, ui::sp::xs, ui::sp::s);
        ep->addView(episodesInfo);
        roadCell = ui::cell("线路", "", 560);
        roadCell->setVisibility(Visibility::GONE);
        ui::onOpen(roadCell, "切换线路", [this] {
            if (roadTitles.size() < 2) return;
            auto* dd = new Dropdown("选择线路", roadTitles, [this](int i) {
                if (i < 0) return;
                epPage = 0;
                kz_page_set_road(page, (size_t)i);
                poll();
            }, selRoad);
            Application::pushActivity(new Activity(dd));
        });
        ep->addView(roadCell);
        pageCell = ui::cell("分页", "");
        pageCell->setVisibility(Visibility::GONE);
        ui::onOpen(pageCell, "选择分页", [this] {
            if (selRoad < 0 || selRoad >= (int)roadNames.size()) return;
            const auto& names = roadNames[selRoad];
            std::vector<std::string> items;
            for (int p = 0; p < pageCount(); p++) {
                size_t a = (size_t)p * PER_PAGE, b = std::min(names.size(), a + PER_PAGE);
                items.push_back(std::to_string(a + 1) + "–" + std::to_string(b) + "：" + ui::clip(names[a], 30) + " ~ " +
                                ui::clip(names[b - 1], 30));
            }
            auto* dd = new Dropdown("选择分页", items, [this](int p) {
                if (p >= 0) goToPage(p, false);
            }, epPage);
            Application::pushActivity(new Activity(dd));
        });
        ep->addView(pageCell);
        episodesBox = new Box(Axis::COLUMN);
        ep->addView(episodesBox);

        // 播放源: search progress, one row per source with results, the failures.
        Box* src = panes[TabSources];
        sourcesInfo = ui::line("搜索中…", ui::fs::small, ui::clr::textDim());
        sourcesInfo->setMargins(ui::sp::s, ui::sp::s, ui::sp::xs, ui::sp::s);
        src->addView(sourcesInfo);
        sourcesBox = new Box(Axis::COLUMN);
        src->addView(sourcesBox);
        failNote = ui::statusNote("", 3);
        failNote->setVisibility(Visibility::GONE);
        src->addView(failNote);

        // 下载: batch menu + one row per episode task, or a hint when there are none.
        Box* dl = panes[TabDownloads];
        manageCell = ui::cell("批量管理", "暂停 / 继续 / 删除");
        manageCell->setVisibility(Visibility::GONE);
        ui::onOpen(manageCell, "批量管理", [this] { openBatchMenu(); });
        dl->addView(manageCell);
        downloadsBox = new Box(Axis::COLUMN);
        dl->addView(downloadsBox);
        downloadsEmpty = ui::statusNote(std::string("还没有下载这部") + media::measure() +
                                        "。在「剧集」里按 X 下载单集，按 Y 批量下载。", 2);
        dl->addView(downloadsEmpty);
    }

    // Shows tab `i`. Called from a tab's focus event, so normally the cursor is on the tab bar;
    // if it is inside the page being hidden (ZL / ZR), it moves to the new tab first.
    void selectTab(int i) {
        if (i == curTab || i < 0 || i >= kTabs) return;
        int old = curTab;
        curTab = i;  // set first: giveFocus below fires the tab's focus event again
        if (ui::focusInside(panes[old])) Application::giveFocus(tabs[i]);
        panes[old]->setVisibility(Visibility::GONE);
        panes[i]->setVisibility(Visibility::VISIBLE);
        tabs[old]->setSelected(false);
        tabs[i]->setSelected(true);
    }

    // ZL / ZR: previous / next tab, the cursor goes onto it.
    void stepTab(int d) {
        int i = (curTab + d + kTabs) % kTabs;
        Application::giveFocus(tabs[i]);  // its focus event selects it
        selectTab(i);
    }

    static void setLine(Label* l, std::string& shown, const std::string& text) {
        std::string t = ui::flat(text);
        if (t != shown) l->setText(shown = t);
    }

    void loadCover(const std::string& url) {
        if (url.empty() || url == coverUrl) return;
        coverUrl = url;
        Image* img = cover;
        covers::load(url, alive, [img](const std::string& bytes) {
            img->setImageFromMem((const unsigned char*)bytes.data(), (int)bytes.size());
        });
    }

    void showSubject(const nlohmann::json& s) {
        if (!s.value("id", 0)) {
            summary->setText(std::string("没有在 ") + media::infoSource() + " 找到这部" + media::measure() + "的信息。");
            return;
        }
        std::string original = s.value("original", "");
        if (!original.empty() && original != anime.name) {
            originalLabel->setText(ui::flat(original));
            originalLabel->setVisibility(Visibility::VISIBLE);
        }
        std::string m;
        double score = s.value("score", 0.0);
        int rank = s.value("rank", 0), eps = s.value("eps", 0);
        if (score > 0) {
            char buf[48];
            snprintf(buf, sizeof buf, "★ %.1f", score);
            m += buf;
            if (rank) m += "   排名 #" + std::to_string(rank);
        }
        std::string date = s.value("date", "");
        if (!date.empty()) m += (m.empty() ? "" : "\n") + date + (media::current() == media::Movie ? " 上映" : " 开播");
        if (eps) m += (m.empty() ? "" : "\n") + std::string("全 ") + std::to_string(eps) + " 集";
        meta->setText(m);
        tags->setText(s.value("tags", ""));
        fullSummary = s.value("summary", "");
        summary->setText(fullSummary.empty() ? "暂无简介" : fullSummary);
    }

    // ---- rendering the core's snapshot --------------------------------------------------------
    void tick() {
        poll();
        if (++tickCount % 3 == 0) refreshDownloads();  // ~1.2 s
    }

    // Whether no other activity (dropdown, player, dialog) sits above this page; also true
    // while createContentView runs, before the page is pushed.
    bool onTop() {
        auto st = Application::getActivitiesStack();
        return st.empty() || st.back() == this || std::find(st.begin(), st.end(), this) == st.end();
    }

    void poll() {
        // poll() rebuilds the source and episode lists. With another activity on top, the
        // focus stack may still hold a row of those lists and popping would hand focus back to
        // a freed view, so wait (tick() polls again once this page is on top).
        if (!onTop()) return;
        char* raw = kz_page_poll(page, seenVersion, roadsVersion);
        if (!raw) return;
        auto j = nlohmann::json::parse(kz::take(raw), nullptr, false);
        if (!j.is_object()) return;
        seenVersion = j.value("version", (uint64_t)0);
        keyword = j.value("keyword", "");

        if (!subjectShown && j.contains("subject")) {
            subjectShown = true;
            showSubject(j["subject"]);
        }
        loadCover(j.value("cover", ""));
        playButton->setText(j.value("continueLabel", "▶ 开始观看"));
        favButton->setText(j.value("favorite", false) ? "★ 已收藏" : "☆ 收藏");

        // Sources: rows are appended as results arrive and only rebuilt for a new search.
        uint64_t gen = j.value("searchGen", (uint64_t)0);
        if (gen != searchGen) {
            searchGen = gen;
            ui::parkFocus(sourcesBox, tabs[TabSources]);
            sourcesBox->clearViews();
            sourceCells.clear();
            sourceNames.clear();
            sourcePicks.clear();
        }
        auto& sources = j["sources"];
        for (size_t i = 0; i < sources.size(); i++) {
            auto& s = sources[i];
            if (i >= sourceCells.size()) addSourceCell(i, s.value("rule", ""));
            sourceNames[i] = s.value("names", std::vector<std::string>{});
            sourcePicks[i] = s.value("pick", 0);
            sourceCells[i]->setSub(s.value("status", ""));
        }
        setLine(sourcesInfo, sourcesInfoText, j.value("sourcesSubtitle", ""));
        tabs[TabSources]->setCount((int)sources.size());
        std::string fail = j.value("failNote", "");
        failNote->setText(fail);
        failNote->setVisibility(fail.empty() ? Visibility::GONE : Visibility::VISIBLE);

        // Episodes.
        {
            std::string rule = j["sel"].value("rule", ""), title = j.value("episodesSubtitle", "");
            std::string info = rule.empty() ? "还没有选定播放源" : "来源：" + rule + (title.empty() ? "" : " · " + title);
            setLine(episodesInfo, episodesInfoText, info);
        }
        bool ready = j.value("roadsReady", false);
        int road = j["sel"].value("road", 0);
        if (j.contains("roads")) {
            roadsVersion = j.value("roadsVersion", (uint64_t)0);
            roadNames.clear();
            roadTitles.clear();
            epPage = 0;
            for (auto& r : j["roads"]) {
                auto names = r.value("names", std::vector<std::string>{});
                roadTitles.push_back(ui::clip(r.value("name", ""), 40) + "（" + std::to_string(names.size()) + " 集）");
                roadNames.push_back(std::move(names));
            }
            renderedRoad = -1;
        }
        if (ready && !roadNames.empty()) {
            if (road != renderedRoad) {
                selRoad = road;
                renderEpisodes();
            }
            roadCell->setDetailText(ui::flat(j.value("roadLabel", "")));
            roadCell->setVisibility(roadNames.size() > 1 ? Visibility::VISIBLE : Visibility::GONE);
        } else {
            if (Application::getCurrentFocus() == roadCell) Application::giveFocus(tabs[TabEpisodes]);
            roadCell->setVisibility(Visibility::GONE);
            std::string note = j.value("note", "");
            if (renderedRoad != -2 || note != shownNote) episodesNote(note);
        }

        for (auto& e : j["events"]) {
            std::string type = e.value("type", "");
            if (type == "notify") Application::notify(e.value("text", ""));
            else if (type == "play") openPlayer(e["request"].dump());
            else if (type == "focusEpisodes" && !chips.empty()) {
                selectTab(TabEpisodes);  // a source was picked on 播放源: show its episodes
                Application::giveFocus(chips[0]);
            }
        }
    }

    void addSourceCell(size_t index, const std::string& rule) {
        auto* c = new ui::ItemRow(rule, "");
        ui::onOpen(c, "使用", [this, index] {
            kz_page_pick(page, index, -1);
            poll();
        });
        c->registerAction("换条目", BUTTON_X, [this, index, rule](View*) {
            if (index >= sourceNames.size()) return true;
            std::vector<std::string> labels;
            for (auto& n : sourceNames[index]) labels.push_back(ui::clip(ui::flat(n), 90));
            auto* dd = new Dropdown(ui::clip(rule, 30) + " 的搜索结果", labels, [this, index](int i) {
                if (i < 0) return;
                kz_page_pick(page, index, i);
                poll();
            }, sourcePicks[index]);
            Application::pushActivity(new Activity(dd));
            return true;
        });
        sourceCells.push_back(c);
        sourceNames.emplace_back();
        sourcePicks.push_back(0);
        sourcesBox->addView(c);
    }

    // The poll timer can run these while focus is on an episode chip (the user moved down
    // before the sources finished), so focus is parked outside episodesBox first.
    void episodesNote(const std::string& msg) {
        ui::parkFocus(episodesBox, tabs[TabEpisodes]);
        episodesBox->clearViews();
        chips.clear();
        tabs[TabEpisodes]->setCount(0);
        shownNote = msg;
        renderedRoad = -2;
        pageCell->setVisibility(Visibility::GONE);
        if (!msg.empty()) episodesBox->addView(ui::statusNote(msg, 4));
    }

    int pageCount() const {
        if (selRoad < 0 || selRoad >= (int)roadNames.size()) return 1;
        return std::max<int>(1, (int)((roadNames[selRoad].size() + PER_PAGE - 1) / PER_PAGE));
    }

    // From a chip's own action the chips cannot be rebuilt right away (the chip running the
    // action would be deleted), so focus parks on the page cell and the rebuild waits a frame.
    void goToPage(int p, bool fromChip) {
        if (p < 0 || p >= pageCount() || p == epPage) return;
        epPage = p;
        if (!fromChip) {
            renderEpisodes();
            return;
        }
        Application::giveFocus(pageCell);
        auto a = alive;
        brls::sync([this, a] {
            if (!*a) return;
            renderEpisodes();
            if (!chips.empty()) Application::giveFocus(chips[0]);
        });
    }

    // Shows one page (PER_PAGE episodes) of the current line; long series would otherwise
    // build a thousand tiles at once and stall the UI.
    void renderEpisodes() {
        // If focus was on a chip, put it back on the chip at the same position afterwards.
        int refocus = -1;
        bool onPageCell = Application::getCurrentFocus() == pageCell;
        if (ui::focusInside(episodesBox)) {
            refocus = 0;
            for (size_t i = 0; i < chips.size(); i++)
                if (ui::focusInside(chips[i])) refocus = (int)i;
            Application::giveFocus(tabs[TabEpisodes]);
        }
        episodesBox->clearViews();
        chips.clear();
        renderedRoad = selRoad;
        shownNote.clear();
        pageCell->setVisibility(Visibility::GONE);
        if (selRoad < 0 || selRoad >= (int)roadNames.size()) return;
        const auto& names = roadNames[selRoad];
        tabs[TabEpisodes]->setCount((int)names.size());
        int pages = pageCount();
        epPage = std::clamp(epPage, 0, pages - 1);
        chipBase = (size_t)epPage * PER_PAGE;
        size_t end = std::min(names.size(), chipBase + PER_PAGE);
        std::string hint = "共 " + std::to_string(names.size()) + " 集";
        if (pages > 1) {
            hint += " · L / R 翻页";
            pageCell->setDetailText("第 " + std::to_string(epPage + 1) + "/" + std::to_string(pages) + " 页（" +
                                    std::to_string(chipBase + 1) + "–" + std::to_string(end) + " 集）");
            pageCell->setVisibility(Visibility::VISIBLE);
        }
        episodesBox->addView(ui::statusNote(hint, 1));
        Box* row = nullptr;
        for (size_t i = chipBase; i < end; i++) {
            if ((i - chipBase) % EpisodeChip::kPerRow == 0) {
                row = new Box(Axis::ROW);
                episodesBox->addView(row);
            }
            auto* chip = new EpisodeChip(names[i]);
            size_t e = i;
            ui::onOpen(chip, "播放", [this, e] {
                char* req = kz_page_playlist(page, (size_t)selRoad, e);
                if (req) openPlayer(kz::take(req));
            });
            chip->registerAction("下载", BUTTON_X, [this, e](View*) {
                auto r = nlohmann::json::parse(kz::take(kz_page_download(page, e)), nullptr, false);
                if (r.is_object() && r.value("ok", false))
                    Application::notify(r.value("added", false) ? "已加入下载：" + r.value("name", "") : "已在下载列表中");
                refreshDownloads();
                return true;
            });
            chip->registerAction("批量下载", BUTTON_Y, [this, e](View*) {
                openBulkDownload(e);
                return true;
            });
            if (pages > 1) {
                chip->registerAction("上一页", BUTTON_LB, [this](View*) {
                    goToPage(epPage - 1, true);
                    return true;
                });
                chip->registerAction("下一页", BUTTON_RB, [this](View*) {
                    goToPage(epPage + 1, true);
                    return true;
                });
            }
            row->addView(chip);
            chips.push_back(chip);
        }
        if (onPageCell && pages <= 1) refocus = 0;  // the page cell just went away under the cursor
        if (refocus >= 0 && !chips.empty())
            Application::giveFocus(chips[std::min<size_t>((size_t)refocus, chips.size() - 1)]);
        refreshDownloads();
    }

    // Y on an episode: this one through the newest (the end of the list), or the whole line.
    void openBulkDownload(size_t e) {
        if (selRoad < 0 || selRoad >= (int)roadNames.size()) return;
        const auto& names = roadNames[selRoad];
        if (e >= names.size()) return;
        size_t rest = names.size() - e;
        std::vector<std::string> items = {
            "从「" + ui::clip(ui::flat(names[e]), 40) + "」下载到最新一集（" + std::to_string(rest) + " 集）",
            "下载全部（" + std::to_string(names.size()) + " 集）",
        };
        auto* dd = new Dropdown("批量下载", items, [this, e](int i) {
            if (i < 0) return;
            int n = i == 0 ? kz_page_download_from(page, e) : kz_page_download_all(page);
            Application::notify("已加入 " + std::to_string(n) + " 集到下载");
            refreshDownloads();
        });
        Application::pushActivity(new Activity(dd));
    }

    void playContinue() {
        auto a = nlohmann::json::parse(kz::take(kz_page_play_continue(page)), nullptr, false);
        if (!a.is_object()) return;
        std::string action = a.value("action", "");
        if (action == "play") openPlayer(a["request"].dump());
        else if (action == "notify") Application::notify(a.value("text", ""));
        poll();
    }

    // ---- downloads --------------------------------------------------------------------------
    // Episode chip statuses plus this anime's download rows. Rows of deleted tasks are removed
    // once no dialog is open and focus has been moved off them.
    void refreshDownloads() {
        auto st = nlohmann::json::parse(kz::take(kz_page_episode_status(page)), nullptr, false);
        if (st.is_array())
            for (size_t i = 0; i < chips.size() && chipBase + i < st.size(); i++)
                chips[i]->setStatus(st[chipBase + i].get<std::string>());

        auto list = nlohmann::json::parse(kz::take(kz_page_downloads(page)), nullptr, false);
        if (!list.is_array()) return;
        std::map<std::string, std::string> status;
        for (auto& t : list) {
            std::string id = t.value("id", "");
            status[id] = t.value("status", "");
            if (downloadCells.count(id)) continue;
            auto* c = new ui::ItemRow(t.value("label", ""), "");
            ui::onOpen(c, "离线播放", [id] {
                auto j = nlohmann::json::parse(kz::take(kz_offline_playlist(id.c_str(), false)), nullptr, false);
                if (!j.is_object()) return;
                if (j.value("ok", false)) openPlayer(j["request"].dump());
                else Application::notify(j.value("message", ""));
            });
            c->registerAction("暂停/继续", BUTTON_X, [id](View*) {
                kz_dl_toggle(id.c_str());
                return true;
            });
            c->registerAction("换源下载", BUTTON_Y, [this, id](View*) {
                openAltSources(id);
                return true;
            });
            c->registerAction("删除", BUTTON_BACK, [this, id](View*) {
                ui::confirm("删除这一集和已下载的文件？", [this, id] {
                    kz_dl_remove(id.c_str());
                    refreshDownloads();
                });
                return true;
            });
            downloadsBox->addView(c);
            downloadCells[id] = c;
        }

        bool topmost = Application::getActivitiesStack().back() == this;
        for (auto it = downloadCells.begin(); it != downloadCells.end();) {
            auto s = status.find(it->first);
            if (s != status.end()) {
                it->second->setSub(s->second);
                ++it;
                continue;
            }
            if (!topmost) {  // a dialog may still hand focus back to this row
                it->second->setSub("已删除");
                ++it;
                continue;
            }
            if (Application::getCurrentFocus() == it->second) Application::giveFocus(manageCell);
            downloadsBox->removeView(it->second);
            it = downloadCells.erase(it);
        }
        bool any = !downloadCells.empty();
        if (!any && Application::getCurrentFocus() == manageCell) Application::giveFocus(tabs[TabDownloads]);
        manageCell->setVisibility(any ? Visibility::VISIBLE : Visibility::GONE);
        downloadsEmpty->setVisibility(any ? Visibility::GONE : Visibility::VISIBLE);
        tabs[TabDownloads]->setCount((int)downloadCells.size());
    }

    void openBatchMenu() {
        const std::vector<std::pair<std::string, std::string>> ops = {
            {"全部暂停", "pause"},          {"全部继续（含重试失败的）", "resume"},
            {"删除已下载完的", "delete_done"}, {"删除失败的", "delete_failed"},
            {std::string("删除本") + media::measure() + "全部下载", "delete_all"}};
        std::vector<std::string> labels;
        for (auto& o : ops) labels.push_back(o.first);
        auto* dd = new Dropdown(ui::clip(anime.name, 60) + " · 批量管理", labels, [this, ops](int i) {
            if (i < 0 || i >= (int)ops.size()) return;
            std::string label = ops[i].first, op = ops[i].second;
            auto run = [this, label, op] {
                int n = kz_page_downloads_batch(page, op.c_str());
                Application::notify(label + "：" + std::to_string(n) + " 集");
                refreshDownloads();
            };
            if (op.rfind("delete", 0) == 0) {
                // The Dropdown pops the top activity right after this callback: a dialog opened
                // here would be the one popped. Open it once the menu is gone.
                std::weak_ptr<bool> a = alive;
                brls::delay(350, [a, label, run] {
                    auto p = a.lock();
                    if (p && *p) ui::confirm(label + "？已下载的文件也会删除。", run);
                });
            } else {
                run();
            }
        });
        Application::pushActivity(new Activity(dd));
    }

    // Re-download one episode from another source found by this page's search.
    void openAltSources(const std::string& id) {
        auto alt = nlohmann::json::parse(kz::take(kz_page_alt_sources(page, id.c_str())), nullptr, false);
        if (!alt.is_array() || alt.empty()) {
            Application::notify("没有其他来源（搜索还没完成，或其他来源都没结果）");
            return;
        }
        std::vector<std::string> labels;
        std::vector<size_t> indexes;
        for (auto& a : alt) {
            labels.push_back(a.value("label", ""));
            indexes.push_back(a.value("index", (size_t)0));
        }
        auto* dd = new Dropdown("换源下载：选择来源", labels, [this, id, indexes](int i) {
            if (i < 0 || i >= (int)indexes.size()) return;
            kz_page_redownload(page, id.c_str(), indexes[i]);
            Application::notify("正在从新来源查找这一集…");
        });
        Application::pushActivity(new Activity(dd));
    }

    AnimeInfo anime;
    uint64_t page = 0;
    uint64_t seenVersion = 0, roadsVersion = 0, searchGen = 0;
    std::string coverUrl, fullSummary, keyword, shownNote;
    bool subjectShown = false;
    int selRoad = 0, renderedRoad = -1, tickCount = 0, epPage = 0;
    size_t chipBase = 0;  // episode index of chips[0]
    static constexpr size_t PER_PAGE = 50;
    static constexpr float kLeftWidth = 300;
    std::vector<ui::ItemRow*> sourceCells;
    std::vector<std::vector<std::string>> sourceNames, roadNames;
    std::vector<int> sourcePicks;
    std::vector<std::string> roadTitles;
    std::vector<EpisodeChip*> chips;
    std::map<std::string, ui::ItemRow*> downloadCells;

    Image* cover = nullptr;
    ui::ClampedLabel *meta = nullptr, *tags = nullptr, *titleLabel = nullptr, *summary = nullptr;
    Label* originalLabel = nullptr;
    Box *summaryBox = nullptr, *sourcesBox = nullptr, *episodesBox = nullptr, *downloadsBox = nullptr;
    Button *playButton = nullptr, *favButton = nullptr;
    enum { TabEpisodes, TabSources, TabDownloads, kTabs };
    PageTab* tabs[kTabs] = {};
    Pane* panes[kTabs] = {};
    int curTab = TabEpisodes;
    Label *episodesInfo = nullptr, *sourcesInfo = nullptr, *downloadsEmpty = nullptr;
    std::string episodesInfoText, sourcesInfoText;
    DetailCell* manageCell = nullptr;
    Label* failNote = nullptr;
    DetailCell* roadCell = nullptr;
    DetailCell* pageCell = nullptr;
    RepeatingTimer timer;
    std::shared_ptr<bool> alive = std::make_shared<bool>(true);
};

}  // namespace

void openAnime(const AnimeInfo& anime, const std::string& ruleName, const std::string& detailUrl,
               const std::string& resultTitle) {
    if (anime.name.empty()) return;
    Application::pushActivity(new AnimeActivity(anime, ruleName, detailUrl, resultTitle));
}
