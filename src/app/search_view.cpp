#include "app/activities.hpp"
#include "app/media.hpp"
#include "app/session.hpp"

using namespace brls;

namespace {

// Renders SearchSession results incrementally (polled, so no callbacks outlive the view).
class SearchResultsView : public Box {
public:
    explicit SearchResultsView(bool withInput) : Box(Axis::COLUMN), withInput(withInput) {
        setGrow(1.0f);
        frame = ui::scrollList(&box);
        addView(frame);
        rebuild(false);
        timer.setPeriod(300);
        timer.setCallback([this] { poll(); });
        timer.start();
    }
    ~SearchResultsView() override { timer.stop(); }

private:
    // focusInput: only after a new search, never on construction (that would steal focus
    // from the sidebar while the user is just moving past this tab).
    void rebuild(bool focusInput) {
        // Rows are freed at the end of this frame; focus must not stay on one of them.
        bool hadFocus = ui::focusInside(box);
        box->clearViews();
        rendered = 0;
        hits = 0;
        failed.clear();
        failedCount = 0;
        failedNote = nullptr;
        lastKeyword = SearchSession::instance().keyword();
        if (withInput) {
            auto* in = ui::cell(std::string("搜索") + media::title(), lastKeyword.empty() ? "按 A 输入关键词" : lastKeyword);
            ui::onOpen(in, "输入关键词", [] {
                ui::openKeyboard(std::string("输入") + media::title() + "名称", SearchSession::instance().keyword(),
                                 [](std::string text) { SearchSession::instance().start(text); });
            });
            box->addView(in);
            if (focusInput || hadFocus) Application::giveFocus(in);
        }
        status = ui::statusNote("", 2);
        box->addView(status);
        lastVersion = UINT64_MAX;
        poll();
    }

    void poll() {
        auto& s = SearchSession::instance();
        uint64_t v = s.version();
        if (v == lastVersion) return;
        // Only the results this view has not drawn yet cross the C boundary.
        auto st = s.state(rendered);
        if (st.keyword != lastKeyword) {
            rebuild(true);
            return;
        }
        lastVersion = v;
        if (lastKeyword.empty()) {
            status->setText(enabledHint());
            return;
        }
        for (const auto& r : st.results) {
            if (r.items.empty()) {
                // Name and a short reason; the note shows the first few only.
                failedCount++;
                if (failedCount <= kFailedShown)
                    failed += (failed.empty() ? "" : "，") + ui::clip(r.rule, 24) +
                              (r.error.empty() ? "" : "（" + ui::clip(r.error, 36) + "）");
                continue;
            }
            hits++;
            Box* group = new Box(Axis::COLUMN);
            group->addView(ui::header(r.rule, std::to_string(r.items.size()) + " 个结果"));
            for (auto& it : r.items) {
                auto* c = ui::cell(it.name);
                std::string ruleName = r.rule;
                kz::SearchItem item = it;
                ui::onOpen(c, "打开", [ruleName, item] { openAnime({0, item.name, ""}, ruleName, item.src, item.name); });
                group->addView(c);
            }
            // Keep the failure summary last.
            if (failedNote) box->addView(group, box->getChildren().size() - 1);
            else box->addView(group);
        }
        rendered += st.results.size();
        int fin = st.finished, total = st.total;
        std::string kw = "「" + ui::clip(lastKeyword, 36) + "」";
        if (total == 0) status->setText(std::string("没有启用的") + media::sources() + "。到「设置」里开启后再搜索。");
        else if (fin < total) status->setText("正在搜索" + kw + " " + std::to_string(fin) + "/" + std::to_string(total) + " 个源…");
        else if (hits == 0) status->setText(kw + "没有找到结果（" + std::to_string(total) + " 个源）。换个关键词再试，或检查网络。");
        else status->setText(kw + "搜索完成：" + std::to_string(hits) + " 个源有结果");
        if (fin >= total && total > 0 && failedCount > 0) {
            if (!failedNote) {
                failedNote = ui::statusNote("", 4);
                box->addView(failedNote);
            }
            failedNote->setText(std::to_string(failedCount) + " 个源无结果或不可用：" + failed +
                                (failedCount > kFailedShown ? "…" : ""));
        }
    }

    static std::string enabledHint() {
        auto n = kz::RuleStore::instance().enabled().size();
        return "已启用 " + std::to_string(n) + " 个" + media::sources() + "。按 A 输入" + media::title() + "名称，结果会按源分组列出。";
    }

    bool withInput;
    ScrollingFrame* frame = nullptr;
    Box* box = nullptr;
    Label* status = nullptr;
    Label* failedNote = nullptr;
    size_t rendered = 0;
    int hits = 0, failedCount = 0;
    static constexpr int kFailedShown = 6;
    std::string failed;
    uint64_t lastVersion = UINT64_MAX;
    std::string lastKeyword;
    RepeatingTimer timer;
};

}  // namespace

View* createSearchTab() {
    auto* v = new SearchResultsView(true);
    v->registerAction("输入关键词", BUTTON_Y, [](View*) {
        ui::openKeyboard(std::string("输入") + media::title() + "名称", SearchSession::instance().keyword(),
                         [](std::string text) { SearchSession::instance().start(text); });
        return true;
    });
    return v;
}

View* SearchActivity::createContentView() {
    if (SearchSession::instance().keyword() != keyword) SearchSession::instance().start(keyword);
    auto* frame = new AppletFrame(new SearchResultsView(true));
    ui::setFrameTitle(frame, "搜索：" + keyword);
    return frame;
}
