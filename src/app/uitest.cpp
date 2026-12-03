// UI tests for borealis hidden state. See uitest.hpp.
#include "app/uitest.hpp"

#include <borealis.hpp>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <deque>
#include <functional>
#include <cxxabi.h>
#include <map>
#include <random>
#include <typeinfo>

using namespace brls;

namespace uitest {
namespace {

struct Step {
    std::string what;
    std::function<void()> run;
    int wait = 30;  // frames to wait afterwards (animations are ~15-20 frames)
};

struct Scenario {
    std::string name;
    std::vector<Step> steps;
};

std::vector<Scenario> scenarios;
size_t scenarioIdx = 0, stepIdx = 0;
int waitFrames = 60;  // let the main activity settle first
size_t seenProblems = 0;
std::vector<std::string> failures;
std::string currentWhat = "startup";

void fail(const std::string& msg) {
    std::string where = scenarioIdx < scenarios.size() ? scenarios[scenarioIdx].name : "monkey";
    std::string line = "[" + where + " / " + currentWhat + "] " + msg;
    Logger::error("UITEST FAIL {}", line);
    failures.push_back(line);
}

void expect(bool ok, const std::string& msg) {
    if (!ok) fail(msg);
}

// Problems the per-frame checker recorded since the last look.
void collectProblems() {
    auto& list = Integrity::problems();
    size_t total = Integrity::problemCount();
    if (total <= seenProblems) return;
    for (size_t i = seenProblems; i < list.size() && i < total; i++) fail("integrity: " + list[i]);
    if (total > list.size()) fail("integrity: (more problems, " + std::to_string(total) + " in all)");
    seenProblems = total;
}

[[noreturn]] void finish() {
    collectProblems();
    std::string verdict = failures.empty() ? "PASS" : "FAIL";
    Logger::info("UITEST RESULT {} ({} failures, {} live views)", verdict, failures.size(), Integrity::liveViewCount());
    printf("UITEST RESULT %s (%zu failures)\n", verdict.c_str(), failures.size());
    for (auto& f : failures) printf("  %s\n", f.c_str());
    fflush(nullptr);
    _Exit(failures.empty() ? 0 : 1);
}

// ---- helpers ------------------------------------------------------------------------------

Activity* top() {
    auto s = Application::getActivitiesStack();
    return s.empty() ? nullptr : s.back();
}

size_t depth() { return Application::getActivitiesStack().size(); }

// Focus is on a live view inside the top activity.
bool focusOk() {
    View* f = Application::getCurrentFocus();
    if (!f || !Integrity::isLive(f)) return false;
    return f->getParentActivity() == top();
}

struct Page {
    Activity* activity = nullptr;
    Box* root = nullptr;
    Box* list = nullptr;
    std::vector<Button*> rows;
};

Button* makeRow(const std::string& text) {
    auto* b = new Button();
    b->setText(text);
    b->setMargins(4, 0, 4, 0);
    return b;
}

void fill(Page& p, int n, const std::string& prefix) {
    p.rows.clear();
    for (int i = 0; i < n; i++) {
        auto* b = makeRow(prefix + " " + std::to_string(i));
        p.list->addView(b);
        p.rows.push_back(b);
    }
}

// A page: a column with a header label and a list box of n rows.
void pushPage(Page& p, int n, const std::string& prefix) {
    p.root = new Box(Axis::COLUMN);
    p.root->setPadding(40, 80, 40, 80);
    p.root->setBackgroundColor(nvgRGB(30, 30, 40));
    auto* title = new Label();
    title->setText("uitest: " + prefix);
    p.root->addView(title);
    p.list = new Box(Axis::COLUMN);
    p.root->addView(p.list);
    fill(p, n, prefix);
    p.activity = new Activity(p.root);
    Application::pushActivity(p.activity);
}

void press(ControllerButton b) { Application::injectButton(b); }

Step popToMain() {
    return {"pop to main", [] {
                if (depth() > 1) Application::popActivity();
            },
            25};
}

void addPopsToMain(Scenario& s) {
    for (int i = 0; i < 12; i++) s.steps.push_back(popToMain());
    s.steps.push_back({"back on main", [] {
                           expect(depth() == 1, "activity stack is " + std::to_string(depth()) + " after popping");
                           expect(focusOk(), "focus lost after popping back to main");
                           expect(Application::getFocusStackSize() == 0,
                                  "focus stack has " + std::to_string(Application::getFocusStackSize()) + " entries on main");
                       },
                       5});
}

// ---- scenarios ----------------------------------------------------------------------------

Page A, B, C;

void buildScenarios() {
    // The crash of 2026-12-01: the page under a covering page rebuilt its list (a timer) while the
    // focus stack remembered a row in it; closing the cover restored focus to the freed row.
    {
        Scenario s{"rebuild list under a covering page"};
        s.steps.push_back({"push A", [] { pushPage(A, 5, "A"); }});
        s.steps.push_back({"focus A row 3", [] { Application::giveFocus(A.rows[3]); }, 2});
        s.steps.push_back({"push B", [] { pushPage(B, 3, "B"); }});
        s.steps.push_back({"A rebuilds its list", [] {
                               A.list->clearViews();
                               fill(A, 4, "A'");
                           },
                           2});
        s.steps.push_back({"pop B", [] { Application::popActivity(); }});
        s.steps.push_back({"focus is live in A", [] { expect(focusOk(), "focus not live in A after closing B"); }, 1});
        s.steps.push_back({"press A, DOWN", [] { press(BUTTON_A); }, 3});
        s.steps.push_back({"press DOWN", [] { press(BUTTON_DOWN); }, 3});
        addPopsToMain(s);
        scenarios.push_back(s);
    }
    {
        Scenario s{"remove the focused row"};
        s.steps.push_back({"push A", [] { pushPage(A, 4, "A"); }});
        s.steps.push_back({"focus row 1", [] { Application::giveFocus(A.rows[1]); }, 2});
        s.steps.push_back({"removeView(row 1)", [] { A.list->removeView(A.rows[1]); }, 3});
        s.steps.push_back({"focus recovered", [] { expect(focusOk(), "focus not recovered after removing the focused row"); }, 1});
        s.steps.push_back({"press A", [] { press(BUTTON_A); }, 3});
        s.steps.push_back({"press UP", [] { press(BUTTON_UP); }, 3});
        addPopsToMain(s);
        scenarios.push_back(s);
    }
    {
        Scenario s{"clearViews with focus inside, nothing parked"};
        s.steps.push_back({"push A", [] { pushPage(A, 4, "A"); }});
        s.steps.push_back({"focus row 2", [] { Application::giveFocus(A.rows[2]); }, 2});
        s.steps.push_back({"clearViews + refill", [] {
                               A.list->clearViews();
                               fill(A, 2, "A'");
                           },
                           3});
        s.steps.push_back({"focus recovered", [] { expect(focusOk(), "focus not recovered after clearViews"); }, 1});
        s.steps.push_back({"press DOWN", [] { press(BUTTON_DOWN); }, 3});
        s.steps.push_back({"press A", [] { press(BUTTON_A); }, 3});
        addPopsToMain(s);
        scenarios.push_back(s);
    }
    // Focus deleted and a page pushed in the same frame: the focus stack gets a null entry and
    // must stay paired with the activity stack.
    {
        Scenario s{"push while the focused view is gone"};
        s.steps.push_back({"push A (one row)", [] { pushPage(A, 1, "A"); }});
        s.steps.push_back({"focus the row", [] { Application::giveFocus(A.rows[0]); }, 2});
        s.steps.push_back({"clear A + push B at once", [] {
                               A.list->clearViews();
                               pushPage(B, 2, "B");
                           }});
        s.steps.push_back({"pop B", [] { Application::popActivity(); }});
        s.steps.push_back({"on A", [] {
                               expect(depth() == 2, "expected A on top");
                               expect(Application::getFocusStackSize() == depth() - 1, "focus stack not paired");
                           },
                           1});
        s.steps.push_back({"press B", [] { press(BUTTON_B); }, 25});
        addPopsToMain(s);
        scenarios.push_back(s);
    }
    {
        Scenario s{"pop right after the focused row is cleared"};
        s.steps.push_back({"push A", [] { pushPage(A, 3, "A"); }});
        s.steps.push_back({"push B", [] { pushPage(B, 3, "B"); }});
        s.steps.push_back({"focus B row 1", [] { Application::giveFocus(B.rows[1]); }, 2});
        s.steps.push_back({"clear B + pop B at once", [] {
                               B.list->clearViews();
                               Application::popActivity();
                           }});
        s.steps.push_back({"focus live in A", [] { expect(focusOk(), "focus not live in A"); }, 1});
        s.steps.push_back({"press A", [] { press(BUTTON_A); }, 3});
        addPopsToMain(s);
        scenarios.push_back(s);
    }
    // A Dropdown whose callback rebuilds the list under it (VidFox: 选择线路 / 分页 re-render the
    // episode chips); the Dropdown then restores focus to a freed row.
    {
        Scenario s{"dropdown callback rebuilds the list beneath"};
        s.steps.push_back({"push A", [] { pushPage(A, 4, "A"); }});
        s.steps.push_back({"focus row 2", [] { Application::giveFocus(A.rows[2]); }, 2});
        s.steps.push_back({"open dropdown", [] {
                               auto* dd = new Dropdown("uitest", {"one", "two", "three"}, [](int) {
                                   A.list->clearViews();
                                   fill(A, 3, "A'");
                               });
                               Application::pushActivity(new Activity(dd));
                           }});
        s.steps.push_back({"DOWN", [] { press(BUTTON_DOWN); }, 3});
        s.steps.push_back({"A (select)", [] { press(BUTTON_A); }, 40});
        s.steps.push_back({"focus live in A", [] {
                               expect(depth() == 2, "dropdown still open");
                               expect(focusOk(), "focus not live in A after the dropdown");
                           },
                           1});
        s.steps.push_back({"press A", [] { press(BUTTON_A); }, 3});
        addPopsToMain(s);
        scenarios.push_back(s);
    }
    // borealis quirk: Dropdown pops the *top* activity after its callback, so a dialog opened
    // from the callback is the one popped. Stacks must stay consistent anyway.
    {
        Scenario s{"dropdown callback opens a dialog"};
        s.steps.push_back({"push A", [] { pushPage(A, 2, "A"); }});
        s.steps.push_back({"focus row 0", [] { Application::giveFocus(A.rows[0]); }, 2});
        s.steps.push_back({"open dropdown", [] {
                               auto* dd = new Dropdown("uitest", {"dialog"}, [](int) {
                                   auto* d = new Dialog("uitest dialog");
                                   d->addButton("OK", [] {});
                                   d->open();
                               });
                               Application::pushActivity(new Activity(dd));
                           }});
        s.steps.push_back({"A (select)", [] { press(BUTTON_A); }, 40});
        s.steps.push_back({"press B", [] { press(BUTTON_B); }, 30});
        s.steps.push_back({"press B", [] { press(BUTTON_B); }, 30});
        s.steps.push_back({"press A", [] { press(BUTTON_A); }, 30});
        s.steps.push_back({"stacks paired", [] {
                               expect(Application::getFocusStackSize() <= depth() - 1, "focus stack longer than the activity stack");
                           },
                           1});
        addPopsToMain(s);
        scenarios.push_back(s);
    }
    // Activity::setContentView deletes the old tree immediately (VidFox's mode switch).
    {
        Scenario s{"replace the content view with focus inside"};
        s.steps.push_back({"push A", [] { pushPage(A, 3, "A"); }});
        s.steps.push_back({"focus row 1", [] { Application::giveFocus(A.rows[1]); }, 2});
        s.steps.push_back({"setContentView(new)", [] {
                               auto* box = new Box(Axis::COLUMN);
                               box->setPadding(40, 80, 40, 80);
                               box->addView(makeRow("new 0"));
                               box->addView(makeRow("new 1"));
                               A.activity->setContentView(box);
                               box->willAppear(true);
                           },
                           3});
        s.steps.push_back({"focus recovered", [] { expect(focusOk(), "focus not recovered after setContentView"); }, 1});
        s.steps.push_back({"press DOWN", [] { press(BUTTON_DOWN); }, 3});
        addPopsToMain(s);
        scenarios.push_back(s);
    }
    {
        Scenario s{"free a detached view twice"};
        s.steps.push_back({"push A", [] { pushPage(A, 3, "A"); }});
        s.steps.push_back({"detach row 2, freeView twice", [] {
                               Button* r = A.rows[2];
                               A.list->removeView(r, false);
                               r->freeView();
                               r->freeView();
                           },
                           3});
        addPopsToMain(s);
        scenarios.push_back(s);
    }
    // An action listener that deletes the view it runs on right away.
    {
        Scenario s{"action listener deletes its own view"};
        s.steps.push_back({"push A", [] { pushPage(A, 3, "A"); }});
        s.steps.push_back({"row 0: A replaces the page", [] {
                               A.rows[0]->registerAction("replace", BUTTON_A, [](View*) {
                                   auto* box = new Box(Axis::COLUMN);
                                   box->setPadding(40, 80, 40, 80);
                                   box->addView(makeRow("replaced"));
                                   A.activity->setContentView(box);
                                   box->willAppear(true);
                                   return true;
                               });
                               Application::giveFocus(A.rows[0]);
                           },
                           2});
        s.steps.push_back({"press A", [] { press(BUTTON_A); }, 3});
        s.steps.push_back({"focus recovered", [] { expect(focusOk(), "focus not recovered after the listener"); }, 1});
        addPopsToMain(s);
        scenarios.push_back(s);
    }
    {
        Scenario s{"action listener adds actions to its own view"};
        s.steps.push_back({"push A", [] { pushPage(A, 2, "A"); }});
        s.steps.push_back({"row 0: X registers 64 actions", [] {
                               A.rows[0]->registerAction("grow", BUTTON_X, [](View* v) {
                                   for (int i = 0; i < 64; i++) v->registerAction("x", BUTTON_X, [](View*) { return false; }, true);
                                   return false;
                               });
                               Application::giveFocus(A.rows[0]);
                           },
                           2});
        s.steps.push_back({"press X", [] { press(BUTTON_X); }, 3});
        s.steps.push_back({"press X", [] { press(BUTTON_X); }, 3});
        addPopsToMain(s);
        scenarios.push_back(s);
    }
    // Removing a whole branch (rows nested in a box) while a row in it has focus.
    {
        Scenario s{"remove the branch holding the focus"};
        s.steps.push_back({"push A with a nested box", [] {
                               pushPage(A, 2, "A");
                               auto* inner = new Box(Axis::ROW);
                               inner->addView(makeRow("inner 0"));
                               inner->addView(makeRow("inner 1"));
                               A.list->addView(inner);
                           }});
        s.steps.push_back({"focus inner 1", [] {
                               auto* inner = (Box*)A.list->getChildren().back();
                               Application::giveFocus(inner->getChildren()[1]);
                           },
                           2});
        s.steps.push_back({"remove the nested box", [] { A.list->removeView(A.list->getChildren().back()); }, 3});
        s.steps.push_back({"focus recovered", [] { expect(focusOk(), "focus not recovered after removing the branch"); }, 1});
        s.steps.push_back({"press UP", [] { press(BUTTON_UP); }, 3});
        addPopsToMain(s);
        scenarios.push_back(s);
    }
    // Pushes, pops and presses landing during transition animations.
    {
        Scenario s{"push / pop storm"};
        for (int round = 0; round < 6; round++) {
            s.steps.push_back({"push A", [] { pushPage(A, 3, "A"); }, round % 3});
            s.steps.push_back({"push B", [] { pushPage(B, 3, "B"); }, 1});
            s.steps.push_back({"press B", [] { press(BUTTON_B); }, round % 2});
            s.steps.push_back({"pop", [] { Application::popActivity(); }, 1});
            s.steps.push_back({"clear whatever is on top", [] {
                                   Activity* t = top();
                                   if (t == A.activity && Integrity::isLive(A.list)) A.list->clearViews();
                               },
                               1});
            s.steps.push_back({"press A", [] { press(BUTTON_A); }, 2});
            s.steps.push_back({"push C", [] { pushPage(C, 2, "C"); }, 0});
            s.steps.push_back({"pop", [] { Application::popActivity(); }, 0});
        }
        s.steps.push_back({"settle", [] {}, 60});
        addPopsToMain(s);
        scenarios.push_back(s);
    }
}

void scenarioFrame() {
    collectProblems();
    if (waitFrames > 0) {
        waitFrames--;
        return;
    }
    if (Application::inputsBlocked()) return;  // a transition is running
    if (scenarioIdx >= scenarios.size()) finish();
    auto& sc = scenarios[scenarioIdx];
    if (stepIdx == 0) Logger::info("UITEST scenario: {}", sc.name);
    if (stepIdx >= sc.steps.size()) {
        scenarioIdx++;
        stepIdx = 0;
        waitFrames = 10;
        return;
    }
    auto& st = sc.steps[stepIdx++];
    currentWhat = st.what;
    Logger::info("UITEST   step: {}", st.what);
    st.run();
    waitFrames = st.wait;
}

// ---- monkey -------------------------------------------------------------------------------

std::mt19937 rng;
int monkeySteps = 0, monkeyDone = 0;
std::deque<std::string> trail;
// Coverage: which pages (activity types / content types) were on top, deepest stack, focus moves.
std::map<std::string, int> pagesSeen;
size_t maxDepth = 0;
int focusMoves = 0;
View* lastFocus = nullptr;

std::string typeName(const void* obj, const std::type_info& t) {
    (void)obj;
    int st = 0;
    char* d = abi::__cxa_demangle(t.name(), nullptr, nullptr, &st);
    std::string r = d ? d : t.name();
    free(d);
    return r;
}

void noteCoverage() {
    Activity* t = top();
    if (!t) return;
    maxDepth = std::max(maxDepth, depth());
    std::string page = typeName(t, typeid(*t));
    if (View* c = t->getContentView()) {
        page += " / " + typeName(c, typeid(*c));
        if (auto* f = dynamic_cast<AppletFrame*>(c))
            (void)f;
    }
    pagesSeen[page]++;
    View* f = Application::getCurrentFocus();
    if (f != lastFocus) {
        focusMoves++;
        lastFocus = f;
    }
}

void reportCoverage() {
    Logger::info("UITEST coverage: max depth {}, {} focus moves, pages:", maxDepth, focusMoves);
    printf("UITEST coverage: max depth %zu, %d focus moves\n", maxDepth, focusMoves);
    for (auto& [k, v] : pagesSeen) printf("  page %-60s %d frames\n", k.c_str(), v);
}

const char* buttonName(ControllerButton b) {
    switch (b) {
        case BUTTON_UP: return "UP";
        case BUTTON_DOWN: return "DOWN";
        case BUTTON_LEFT: return "LEFT";
        case BUTTON_RIGHT: return "RIGHT";
        case BUTTON_A: return "A";
        case BUTTON_B: return "B";
        case BUTTON_X: return "X";
        case BUTTON_Y: return "Y";
        case BUTTON_LB: return "L";
        case BUTTON_RB: return "R";
        case BUTTON_LT: return "ZL";
        case BUTTON_RT: return "ZR";
        case BUTTON_BACK: return "-";
        default: return "?";
    }
}

void monkeyFrame() {
    noteCoverage();
    size_t before = Integrity::problemCount();
    collectProblems();
    if (Integrity::problemCount() > before) {
        std::string t;
        for (auto& s : trail) t += s + " ";
        fail("after: " + t);
    }
    if (waitFrames > 0) {
        waitFrames--;
        return;
    }
    if (monkeyDone >= monkeySteps) {
        reportCoverage();
        finish();
    }
    // Weighted: mostly moving, often A / B, sometimes the rest. Never + (quits the app).
    static const std::pair<ControllerButton, int> weights[] = {
        {BUTTON_UP, 14}, {BUTTON_DOWN, 18}, {BUTTON_LEFT, 10}, {BUTTON_RIGHT, 12}, {BUTTON_A, 16},
        {BUTTON_B, 12},  {BUTTON_X, 4},     {BUTTON_Y, 4},     {BUTTON_LB, 2},     {BUTTON_RB, 3},
        {BUTTON_LT, 2},  {BUTTON_RT, 3},    {BUTTON_BACK, 1},
    };
    int total = 0;
    for (auto& w : weights) total += w.second;
    int r = (int)(rng() % total);
    ControllerButton b = BUTTON_A;
    for (auto& w : weights) {
        if (r < w.second) {
            b = w.first;
            break;
        }
        r -= w.second;
    }
    press(b);
    monkeyDone++;
    trail.push_back(std::to_string(monkeyDone) + ":" + buttonName(b));
    if (trail.size() > 40) trail.pop_front();
    currentWhat = "step " + std::to_string(monkeyDone);
    if (monkeyDone % 500 == 0)
        Logger::info("UITEST monkey {}/{}: depth {}, {} live views", monkeyDone, monkeySteps, depth(), Integrity::liveViewCount());
    // Mostly quick presses (some land mid-animation), sometimes a pause for loading.
    int k = (int)(rng() % 100);
    waitFrames = k < 50 ? (int)(rng() % 4) : k < 90 ? 4 + (int)(rng() % 20) : 30 + (int)(rng() % 90);
}

}  // namespace

bool wanted(int argc, char* argv[]) {
    for (int i = 1; i < argc; i++)
        if (strcmp(argv[i], "--uitest") == 0) return true;
    return false;
}

void start(int argc, char* argv[]) {
    std::string mode;
    unsigned seed = 1;
    int steps = 2000;
    for (int i = 1; i < argc; i++) {
        if (strcmp(argv[i], "--uitest") == 0 && i + 1 < argc) {
            mode = argv[++i];
            if (mode == "monkey" && i + 1 < argc && argv[i + 1][0] != '-') seed = (unsigned)atoi(argv[++i]);
            if (mode == "monkey" && i + 1 < argc && argv[i + 1][0] != '-') steps = atoi(argv[++i]);
        } else if (strcmp(argv[i], "--uitest-noscrub") == 0) {
            Integrity::setScrub(false);
        }
    }
    Integrity::setMode(Integrity::Mode::REPAIR);  // record and repair, so one run lists everything
    Integrity::clearProblems();
    Logger::info("UITEST start: {} (seed {}, steps {})", mode, seed, steps);
    if (mode == "scenarios") {
        buildScenarios();
        Application::setFrameHook(scenarioFrame);
    } else if (mode == "monkey") {
        rng.seed(seed);
        monkeySteps = steps;
        waitFrames = 120;
        Application::setFrameHook(monkeyFrame);
    } else {
        Logger::error("UITEST: unknown mode '{}'", mode);
        _Exit(2);
    }
}

}  // namespace uitest
