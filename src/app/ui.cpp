#include "app/ui.hpp"

#include <yoga/Yoga.h>

#include <algorithm>
#include <cmath>
#include <thread>

#include "core/threads.hpp"

using namespace brls;

namespace ui {

// ---- text ---------------------------------------------------------------------------------

std::string clip(const std::string& s, size_t maxBytes) {
    if (s.size() <= maxBytes) return s;
    size_t n = maxBytes;
    while (n > 0 && (static_cast<unsigned char>(s[n]) & 0xC0) == 0x80) n--;  // keep UTF-8 whole
    return s.substr(0, n) + "…";
}

std::string flat(const std::string& s) {
    std::string r;
    r.reserve(s.size());
    for (char c : s) r += (c == '\n' || c == '\r' || c == '\t') ? ' ' : c;
    size_t a = r.find_first_not_of(' ');
    if (a == std::string::npos) return "";
    return r.substr(a, r.find_last_not_of(' ') - a + 1);
}

namespace {
// Drops the last UTF-8 character of `s`.
void popChar(std::string& s) {
    if (s.empty()) return;
    size_t n = s.size() - 1;
    while (n > 0 && (static_cast<unsigned char>(s[n]) & 0xC0) == 0x80) n--;
    s.erase(n);
}

float textWidth(NVGcontext* vg, const std::string& s) {
    float b[4];
    nvgTextBounds(vg, 0, 0, s.c_str(), nullptr, b);
    return b[2] - b[0];
}

// `s` + "…" cut back until it fits.
std::string withEllipsis(NVGcontext* vg, std::string s, float maxWidth) {
    while (!s.empty() && textWidth(vg, s + "…") > maxWidth) popChar(s);
    return s + "…";
}
}  // namespace

std::string ellipsize(NVGcontext* vg, const std::string& s, float maxWidth) {
    if (s.empty() || textWidth(vg, s) <= maxWidth) return s;
    return withEllipsis(vg, s, maxWidth);
}

std::vector<std::string> breakLines(NVGcontext* vg, const std::string& text, float width, int maxLines,
                                    float* widest) {
    std::vector<std::string> lines;
    float lineWidth = 0;
    if (widest) *widest = 0;
    if (text.empty() || width < 1) return lines;
    const char* start = text.c_str();
    const char* end = start + text.size();
    bool more = false;
    while (start < end) {
        NVGtextRow row;
        if (nvgTextBreakLines(vg, start, end, width, &row, 1) <= 0) break;
        if ((int)lines.size() == maxLines) {
            more = true;
            break;
        }
        lines.emplace_back(row.start, row.end);
        lineWidth = std::max(lineWidth, std::min(row.width, width));
        if (row.next <= start) break;  // no progress (a glyph wider than the line)
        start = row.next;
    }
    if (more && !lines.empty()) {
        lines.back() = withEllipsis(vg, lines.back(), width);
        lineWidth = width;
    }
    if (widest) *widest = lineWidth;
    return lines;
}

// ---- ClampedLabel -------------------------------------------------------------------------

static YGSize clampedMeasure(YGNodeRef node, float width, YGMeasureMode widthMode, float height,
                             YGMeasureMode heightMode) {
    auto* l = static_cast<ClampedLabel*>(YGNodeGetContext(node));
    // Same Yoga workaround as borealis' Label: "at most 0 / NaN" means "undefined".
    if (widthMode == YGMeasureModeAtMost && (width == 0 || std::isnan(width))) widthMode = YGMeasureModeUndefined;
    float avail = (widthMode == YGMeasureModeUndefined || std::isnan(width)) ? 100000.0f : width;
    l->layoutLines(Application::getNVGContext(), avail);
    YGSize size;
    float w = l->contentWidth(), h = l->contentHeight();
    size.width = widthMode == YGMeasureModeExactly ? width : widthMode == YGMeasureModeAtMost ? std::min(w, width) : w;
    size.height = heightMode == YGMeasureModeExactly ? height : heightMode == YGMeasureModeAtMost ? std::min(h, height) : h;
    return size;
}

ClampedLabel::ClampedLabel(int maxLines, bool reserve) : maxLines(std::max(1, maxLines)), reserve(reserve) {
    YGNodeSetMeasureFunc(ygNode, clampedMeasure);
    setAutoAnimate(false);  // no marquee: this label is clamped, and must not request frames
    setLineHeight(1.15f);
}

void ClampedLabel::setText(const std::string& text) {
    // Mark dirty first: Label::setText invalidates, and borealis re-runs the layout right there,
    // calling the measure function. Marked afterwards, the measure reused the old lines (the
    // one-line "loading" text), the label kept that height and the real text drew over the
    // views below it.
    dirty = true;
    Label::setText(text);
}

float ClampedLabel::contentHeight() const {
    return step * (reserve ? maxLines : (int)lines.size());
}

void ClampedLabel::layoutLines(NVGcontext* vg, float width) {
    nvgFontSize(vg, fontSize);
    nvgFontFaceId(vg, font);
    nvgTextAlign(vg, NVG_ALIGN_LEFT | NVG_ALIGN_TOP);
    nvgTextLineHeight(vg, lineHeight);
    float lineh = 0;
    nvgTextMetrics(vg, nullptr, nullptr, &lineh);
    step = lineh * lineHeight;
    if (!dirty && width == laidWidth) return;
    dirty = false;
    laidWidth = width;
    std::string text = breaks ? fullText : flat(fullText);
    if (breaks) text.erase(std::remove(text.begin(), text.end(), '\r'), text.end());
    lines = breakLines(vg, text, width, maxLines, &lineWidth);
}

void ClampedLabel::draw(NVGcontext* vg, float x, float y, float width, float height, Style style,
                        FrameContext* ctx) {
    if (width < 1) return;
    layoutLines(vg, width);
    nvgFontSize(vg, fontSize);
    nvgFontFaceId(vg, font);
    nvgFontQuality(vg, fontQuality);
    nvgTextAlign(vg, NVG_ALIGN_LEFT | NVG_ALIGN_TOP);
    nvgTextLineHeight(vg, lineHeight);
    nvgFillColor(vg, a(textColor));
    for (size_t i = 0; i < lines.size(); i++) nvgText(vg, x, y + step * i, lines[i].c_str(), nullptr);
}

Label* line(const std::string& text, float size, NVGcolor color) {
    auto* l = new Label();
    l->setSingleLine(true);
    l->setFontSize(size);
    l->setTextColor(color);
    l->setText(flat(text));
    return l;
}

ClampedLabel* para(const std::string& text, float size, NVGcolor color, int maxLines, bool reserve) {
    auto* l = new ClampedLabel(maxLines, reserve);
    l->setFontSize(size);
    l->setTextColor(color);
    l->setText(text);
    return l;
}

// ---- building blocks ----------------------------------------------------------------------

ScrollingFrame* scrollList(Box** content) {
    auto* frame = new ScrollingFrame();
    frame->setGrow(1.0f);
    // CENTERED: borealis' default (NATURAL) parks focus on the frame itself, which draws no
    // highlight, whenever the next item is not fully on screen; with tall cover cards that
    // left the cursor invisible after scrolling down and back up until the page was re-entered.
    frame->setScrollingBehavior(ScrollingBehavior::CENTERED);
    auto* box = new Box(Axis::COLUMN);
    box->setPadding(kPageTop, kPageSide, kPageBottom, kPageSide);
    frame->setContentView(box);
    *content = box;
    return frame;
}

Label* note(const std::string& text) {
    auto* l = new Label();
    l->setText(text);
    l->setFontSize(fs::small + 2);
    l->setMargins(sp::l, sp::s + 2, sp::l, sp::s + 2);
    l->setTextColor(clr::textDim());
    l->setIsWrapping(true);
    return l;
}

Label* statusNote(const std::string& text, int maxLines) {
    auto* l = para(text, fs::small + 2, clr::textDim(), maxLines);
    l->setMargins(sp::l, sp::s + 2, sp::l, sp::s + 2);
    return l;
}

Header* header(const std::string& title, const std::string& subtitle) {
    auto* h = new Header();
    // The header's labels are private to borealis: reach them by id. Both stay on one line.
    if (auto* t = dynamic_cast<Label*>(h->getView("brls/header/title"))) {
        t->setSingleLine(true);
        t->setMaxWidth(kHeaderTitleMax);
    }
    if (auto* t = dynamic_cast<Label*>(h->getView("brls/header/subtitle"))) {
        t->setSingleLine(true);
        t->setMaxWidth(kHeaderSubtitleMax);
    }
    h->setTitle(flat(title));
    if (!subtitle.empty()) h->setSubtitle(flat(subtitle));
    return h;
}

DetailCell* cell(const std::string& title, const std::string& detail, float detailMax) {
    auto* c = new DetailCell();
    // Fixed-height row: both texts stay on one line (a focused long title scrolls).
    c->title->setSingleLine(true);
    c->detail->setSingleLine(true);
    c->detail->setMaxWidth(detailMax);
    c->setText(flat(title));
    c->setDetailText(flat(detail));
    return c;
}

ItemRow::ItemRow(const std::string& t, const std::string& s, const std::string& r) : Box(Axis::ROW) {
    setFocusable(true);
    setHeight(kRowHeight);
    setAlignItems(AlignItems::CENTER);
    setPadding(sp::s, sp::xl, sp::s, sp::xl);
    setLineColor(clr::divider());
    setLineBottom(1);

    auto* col = new Box(Axis::COLUMN);
    col->setGrow(1.0f);
    col->setShrink(1.0f);
    title = line(t, fs::heading, clr::text());
    titleText = flat(t);
    col->addView(title);
    sub = line(s, fs::small, clr::textDim());
    subText = flat(s);
    col->addView(sub);
    addView(col);

    trailing = line(r, fs::small + 2, clr::textDim());
    trailingText = flat(r);
    trailing->setHorizontalAlign(HorizontalAlign::RIGHT);
    trailing->setShrink(0.0f);
    trailing->setMaxWidth(260);
    trailing->setMarginLeft(sp::l);
    addView(trailing);
}

// The setters skip unchanged text: polled screens call them every second, and every setText
// re-lays out the row and wakes the idle renderer.
void ItemRow::setTitle(const std::string& t) {
    std::string v = flat(t);
    if (v != titleText) title->setText(titleText = v);
}
void ItemRow::setSub(const std::string& s) {
    std::string v = flat(s);
    if (v != subText) sub->setText(subText = v);
}
void ItemRow::setTrailing(const std::string& t) {
    std::string v = flat(t);
    if (v != trailingText) trailing->setText(trailingText = v);
}

Button* button(const std::string& label, const ButtonStyle* style, std::function<void()> fn) {
    auto* b = new Button();
    b->setText(label);
    b->setStyle(style);
    b->setMarginRight(sp::l);
    b->setPadding(10, 22, 10, 22);
    if (auto* l = dynamic_cast<Label*>(b->getView("brls/button/label"))) l->setSingleLine(true);
    b->registerClickAction([fn](View*) {
        fn();
        return true;
    });
    return b;
}

StatePanel::StatePanel(const std::string& actionLabel, std::function<void()> fn) : Box(Axis::COLUMN) {
    setAlignItems(AlignItems::CENTER);
    setPadding(sp::xxl + sp::xl, sp::xl, sp::xl, sp::xl);
    label = para("", fs::body + 2, clr::textDim(), 4);
    label->keepBreaks(true);
    label->setMaxWidth(620);
    addView(label);
    if (!actionLabel.empty() && fn) {
        action = button(actionLabel, &BUTTONSTYLE_BORDERED, std::move(fn));
        action->setMarginRight(0);
        action->setMarginTop(sp::xl);
        action->setVisibility(Visibility::GONE);
        addView(action);
    }
}

void StatePanel::set(const std::string& message, bool showAction) {
    label->setText(message);
    if (action) action->setVisibility(showAction ? Visibility::VISIBLE : Visibility::GONE);
}

void onOpen(View* v, const std::string& hint, std::function<void()> fn) {
    v->registerAction(hint, BUTTON_A, [fn](View*) {
        fn();
        return true;
    }, false, false, SOUND_CLICK);
}

void setFrameTitle(AppletFrame* frame, const std::string& title) {
    frame->setTitle(flat(title));
    if (auto* l = dynamic_cast<Label*>(frame->getView("brls/applet_frame/title_label"))) {
        l->setSingleLine(true);
        l->setMaxWidth(kTitleMaxWidth);
    }
}

void applyStyle() {
    // A narrower sidebar (borealis: 410 px) leaves room for five poster columns, and tighter
    // padding fits the seven tabs of 动漫 mode on a 720 px screen.
    Style st = Application::getStyle();
    st.addMetric("brls/tab_frame/sidebar_width", kSidebarWidth);
    st.addMetric("brls/sidebar/padding_left", 36);
    st.addMetric("brls/sidebar/padding_right", 20);
    st.addMetric("brls/sidebar/padding_top", 16);
    st.addMetric("brls/sidebar/padding_bottom", 16);
}

namespace {
// Splits long text into paragraph-sized pieces (about `limit` characters, cut after a sentence
// end where possible): each one is a focus stop in textDialog, so D-pad scrolling can reach
// all of it.
std::vector<std::string> paragraphs(const std::string& text, size_t limit) {
    std::vector<std::string> out;
    std::string cur;
    size_t count = 0;
    auto flush = [&] {
        std::string t = flat(cur);
        if (!t.empty()) out.push_back(t);
        cur.clear();
        count = 0;
    };
    for (size_t i = 0; i < text.size();) {
        unsigned char c = text[i];
        size_t len = c < 0x80 ? 1 : c < 0xE0 ? 2 : c < 0xF0 ? 3 : 4;
        std::string ch = text.substr(i, len);
        i += len;
        if (ch == "\n") {
            flush();
            continue;
        }
        cur += ch;
        count++;
        bool stop = ch == "。" || ch == "！" || ch == "？" || ch == "；" || ch == "!" || ch == "?" || ch == ".";
        if ((stop && count >= limit * 2 / 3) || count >= limit) flush();
    }
    flush();
    return out;
}
}  // namespace

void textDialog(const std::string& text) {
    auto* body = new Box(Axis::COLUMN);
    body->setHeight(400);
    auto* frame = new ScrollingFrame();
    frame->setGrow(1.0f);
    frame->setScrollingBehavior(ScrollingBehavior::CENTERED);
    auto* col = new Box(Axis::COLUMN);
    col->setPadding(sp::l, sp::xl, sp::l, sp::xl);
    for (auto& p : paragraphs(text, 140)) {
        auto* block = new Box(Axis::COLUMN);
        block->setFocusable(true);
        block->setPadding(sp::s, sp::m, sp::s, sp::m);
        block->setHighlightCornerRadius(6);
        auto* l = new Label();
        l->setText(p);
        l->setFontSize(fs::body + 2);
        l->setLineHeight(1.2f);
        block->addView(l);
        col->addView(block);
    }
    frame->setContentView(col);
    body->addView(frame);
    auto* d = new Dialog(body);
    // The button holds the initial focus (A closes); up / down move through the text.
    d->addButton("关闭", [] {});
    d->open();
}

void openKeyboard(const std::string& header, const std::string& initial, std::function<void(std::string)> cb,
                  bool allowEmpty, int maxLength) {
    Application::getImeManager()->openForText(
        [cb, allowEmpty](std::string text) {
            if (allowEmpty || !text.empty()) cb(std::move(text));
        },
        header, "", maxLength, initial);
}

void confirm(const std::string& text, std::function<void()> onYes) {
    auto* d = new Dialog(text);
    d->addButton("取消", [] {});
    d->addButton("确定", [onYes] { onYes(); });
    d->open();
}

void background(std::weak_ptr<bool> alive, std::function<void()> work, std::function<void()> done) {
    kz::runAsync([alive, work, done] {
        work();
        brls::sync([alive, done] {
            auto a = alive.lock();
            if (a && *a) done();
        });
    });
}

bool focusInside(View* container) {
    if (!container) return false;
    for (View* v = Application::getCurrentFocus(); v; v = v->hasParent() ? v->getParent() : nullptr)
        if (v == container) return true;
    return false;
}

bool parkFocus(View* container, View* fallback) {
    if (!focusInside(container)) return false;
    Application::giveFocus(fallback);
    return true;
}

}  // namespace ui
