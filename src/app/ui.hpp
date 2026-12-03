#pragma once
// Shared UI metrics, colours and small widgets. Every screen takes its spacing, font sizes and
// colours from here so they stay consistent (the metrics follow wiliwili's: 8-based spacing,
// 17-22 px text in lists, 14-16 px dim secondary lines).
#include <borealis.hpp>
#include <functional>
#include <memory>
#include <string>
#include <vector>

namespace ui {

// ---- metrics ------------------------------------------------------------------------------
// Spacing scale (px at 1280x720).
namespace sp {
inline constexpr float xs = 4, s = 8, m = 12, l = 16, xl = 24, xxl = 32;
}
// Font sizes.
namespace fs {
inline constexpr float title = 28;    // page / detail titles
inline constexpr float heading = 22;  // list rows, sidebar
inline constexpr float body = 18;     // paragraphs, card titles (17 on cards)
inline constexpr float small = 16;    // secondary lines, notes
inline constexpr float caption = 14;  // card sub-lines, badges
}  // namespace fs
// Page frame: padding of every scrolling tab page, and the tab sidebar.
inline constexpr float kPageTop = 16, kPageSide = 28, kPageBottom = 32;
inline constexpr float kSidebarWidth = 300;
inline constexpr float kRowHeight = 76;        // ItemRow
inline constexpr float kTitleMaxWidth = 1000;  // title bar text
inline constexpr float kHeaderTitleMax = 360, kHeaderSubtitleMax = 540;  // Header labels
inline constexpr float kCellDetailMax = 360;   // right-hand text of a DetailCell

// Colours (functions: nvgRGB is not constexpr).
namespace clr {
inline NVGcolor text() { return nvgRGB(235, 235, 235); }
inline NVGcolor textSecondary() { return nvgRGB(190, 190, 190); }
inline NVGcolor textDim() { return nvgRGB(150, 150, 150); }
inline NVGcolor textFaint() { return nvgRGB(120, 120, 120); }
inline NVGcolor surface() { return nvgRGB(50, 53, 61); }  // chips, tiles
inline NVGcolor cover() { return nvgRGB(55, 58, 66); }    // cover placeholder
inline NVGcolor ok() { return nvgRGB(120, 200, 140); }
inline NVGcolor accent() { return nvgRGB(0, 190, 200); }
inline NVGcolor scrim() { return nvgRGBA(0, 0, 0, 170); }  // pills over covers / video
inline NVGcolor divider() { return nvgRGBA(255, 255, 255, 22); }
}  // namespace clr

// ---- text ---------------------------------------------------------------------------------
// Cuts at a UTF-8 boundary after `maxBytes` and appends "…".
std::string clip(const std::string& s, size_t maxBytes);
// Newlines / tabs become spaces, ends trimmed: for text that must stay on one line.
std::string flat(const std::string& s);
// `s` shortened with "…" until it is at most `maxWidth` wide in the font currently set on `vg`.
std::string ellipsize(NVGcontext* vg, const std::string& s, float maxWidth);

// Breaks `text` into at most `maxLines` lines no wider than `width` in the font currently set on
// `vg`; the last line ends with "…" when text was left over. `widest` receives the widest line.
std::vector<std::string> breakLines(NVGcontext* vg, const std::string& text, float width, int maxLines,
                                    float* widest = nullptr);

// A wrapping label that shows at most `maxLines` lines and ends the last one with "…" (borealis'
// Label either wraps without limit or truncates to a single line). The width must be bounded by
// the parent. With `reserve` it always takes `maxLines` lines of height, so cards in a row line up.
// It never animates (no marquee), so it costs no frames while focused.
class ClampedLabel : public brls::Label {
public:
    explicit ClampedLabel(int maxLines, bool reserve = false);
    void setText(const std::string& text) override;
    // Keep the text's own line breaks (default: the text is flattened to one paragraph).
    void keepBreaks(bool keep) {
        breaks = keep;
        dirty = true;
        invalidate();
    }
    void draw(NVGcontext* vg, float x, float y, float width, float height, brls::Style style,
              brls::FrameContext* ctx) override;
    // Measure support (called by the layout function).
    void layoutLines(NVGcontext* vg, float width);
    float contentWidth() const { return lineWidth; }
    float contentHeight() const;

private:
    int maxLines;
    bool reserve;
    bool dirty = true, breaks = false;
    float laidWidth = -1, lineWidth = 0, step = 0;
    std::vector<std::string> lines;
};

// Single-line label with an ellipsis (a marquee while its row is focused).
brls::Label* line(const std::string& text, float size, NVGcolor color);
// Wrapping label clamped to `maxLines` lines.
ClampedLabel* para(const std::string& text, float size, NVGcolor color, int maxLines, bool reserve = false);

// ---- building blocks ----------------------------------------------------------------------
brls::ScrollingFrame* scrollList(brls::Box** content);
// Static dim paragraph (wraps without limit: for fixed texts only).
brls::Label* note(const std::string& text);
// Dim paragraph for dynamic text (errors, hints): at most `maxLines` lines.
brls::Label* statusNote(const std::string& text, int maxLines = 3);
brls::Header* header(const std::string& title, const std::string& subtitle = "");
// A settings-style row: title left, value right (both on one line, ellipsised). `detailMax`
// bounds the value's width so a long value cannot squeeze the title away.
brls::DetailCell* cell(const std::string& title, const std::string& detail = "", float detailMax = kCellDetailMax);
// Two-line list row: title, dim secondary line, optional right-hand text.
class ItemRow : public brls::Box {
public:
    ItemRow(const std::string& title, const std::string& sub = "", const std::string& trailing = "");
    void setTitle(const std::string& t);
    void setSub(const std::string& s);
    void setTrailing(const std::string& t);

private:
    brls::Label *title, *sub, *trailing;
    std::string titleText, subText, trailingText;
};
// Pill-shaped button for dialogs / empty states / the detail page.
brls::Button* button(const std::string& label, const brls::ButtonStyle* style, std::function<void()> fn);
// Message with an optional action button: for empty / loading / error states (a blank area is
// never left). The button, when shown, is focusable, so a retry is always reachable.
class StatePanel : public brls::Box {
public:
    explicit StatePanel(const std::string& actionLabel = "", std::function<void()> action = nullptr);
    // `showAction`: the button is visible. Hide it by setting this panel GONE only when focus is
    // not inside it (see ui::focusInside).
    void set(const std::string& message, bool showAction = false);
    brls::Button* actionButton() const { return action; }

private:
    ClampedLabel* label;
    brls::Button* action = nullptr;
};
// Registers `fn` on A with `hint` shown in the bottom bar (instead of the generic "确定").
void onOpen(brls::View* v, const std::string& hint, std::function<void()> fn);
// Title bar text of an AppletFrame, kept to one line.
void setFrameTitle(brls::AppletFrame* frame, const std::string& title);
// Applies the tab sidebar metrics (call once before the first TabFrame is made).
void applyStyle();

// `allowEmpty` passes an erased answer to the callback instead of ignoring it (used where an
// empty input has a meaning, e.g. the rule repository's "blank = official default").
// `maxLength` is in characters; keep the default low for CJK search text (the Switch keyboard
// returns UTF-8 into a 256-byte buffer), and raise it only for ASCII URLs.
void openKeyboard(const std::string& header, const std::string& initial, std::function<void(std::string)> cb,
                  bool allowEmpty = false, int maxLength = 48);
void confirm(const std::string& text, std::function<void()> onYes);
// Long text (a summary): scrolls inside the dialog, so it can never grow past the screen.
void textDialog(const std::string& text);

// ---- background / focus -------------------------------------------------------------------
// Runs `work` on a background thread, then `done` on the UI thread if `alive` still holds.
void background(std::weak_ptr<bool> alive, std::function<void()> work, std::function<void()> done);
// True when the current focus is `container` or one of its descendants.
bool focusInside(brls::View* container);
// Call before clearing / removing `container`: freed views are deleted at the end of the
// frame, so focus must not be left on one (the next giveFocus would call onFocusLost on
// freed memory). Moves focus to `fallback` if it is inside `container`; returns whether it did.
bool parkFocus(brls::View* container, brls::View* fallback);

}  // namespace ui
