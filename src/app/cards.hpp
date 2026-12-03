#pragma once

#include <borealis.hpp>
#include <functional>
#include <memory>
#include <string>
#include <vector>

#include "app/ui.hpp"

// Downloads (and caches on the SD card) cover images on a small worker pool.
namespace covers {
void load(const std::string& url, std::weak_ptr<bool> alive, std::function<void(const std::string& bytes)> done);
}

// Focusable poster card, wiliwili style: fixed-ratio cover with overlays (a badge top-left, a
// progress bar at the bottom), a title clamped to two lines (always two lines high, so a row of
// cards lines up) and one dim line below. A / X actions are set by the caller.
class CoverCard : public brls::Box {
public:
    CoverCard(const std::string& title, const std::string& subtitle, const std::string& coverUrl);
    ~CoverCard() override { *alive = false; }
    void setTitle(const std::string& t);
    void setSubtitle(const std::string& t);
    // Pill on the cover's top-left corner ("已收藏"); empty hides it.
    void setBadge(const std::string& text);
    // Red pill on the cover's top-right corner for a favourite with new episodes: "N 集未看"
    // (the caller passes the unwatched count; 0 hides it).
    void setUnwatched(int count);
    // Watched fraction 0..1 as a bar along the cover's bottom edge; <= 0 hides it.
    void setProgress(float fraction);
    // Text centred on the cover (for the "load more" tile, which has no picture).
    void setCenterText(const std::string& text);

    static constexpr float kWidth = 156;
    static constexpr float kPadding = 6;
    static constexpr float kImageWidth = kWidth - 2 * kPadding;
    static constexpr float kImageHeight = kImageWidth * 1.5f;  // 2:3 posters
    static constexpr float kMarginX = 12;
    // Outer width of one card: five fit a tab page (see ui::kSidebarWidth).
    static constexpr float kSlot = kWidth + 2 * kMarginX;

private:
    brls::Image* image = nullptr;
    ui::ClampedLabel* title = nullptr;
    brls::Label* sub = nullptr;
    brls::Box *updateBox = nullptr;
    brls::Label* updateLabel = nullptr;
    brls::Box *badgeBox = nullptr, *progressBox = nullptr, *progressFill = nullptr;
    brls::Label *badge = nullptr, *centerText = nullptr;
    std::shared_ptr<bool> alive = std::make_shared<bool>(true);
};

// Lays cards out in rows (borealis Box has no wrapping).
class CardGrid : public brls::Box {
public:
    explicit CardGrid(int perRow = 5);
    void addCard(brls::View* card);
    // Removes the card added last (`card`). Focus must not be on it (see ui::parkFocus).
    void removeLast(brls::View* card);
    void clearCards();
    size_t count() const { return items.size(); }
    brls::View* cardAt(size_t i) const { return items[i]; }
    int columns() const { return perRow; }

private:
    int perRow;
    std::vector<brls::View*> items;  // the cards in order (owned by the rows)
    brls::Box* row = nullptr;
};
