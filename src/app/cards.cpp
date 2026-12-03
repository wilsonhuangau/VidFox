#include "app/cards.hpp"

#include <algorithm>
#include <condition_variable>
#include <deque>
#include <mutex>
#include <thread>

#include "core/bangumi.hpp"
#include "core/threads.hpp"

using namespace brls;

namespace covers {

namespace {

struct Job {
    std::string url;
    std::weak_ptr<bool> alive;
    std::function<void(const std::string&)> done;
};

std::mutex mtx;
std::condition_variable cv;
std::deque<Job> queue;
bool started = false;

void worker() {
    for (;;) {
        Job job;
        {
            std::unique_lock<std::mutex> lk(mtx);
            cv.wait(lk, [] { return !queue.empty(); });
            // Newest requests first: those are the cards on screen now.
            job = std::move(queue.back());
            queue.pop_back();
        }
        if (job.alive.expired()) continue;
        std::string bytes;
        if (!kz::bgmImage(job.url, bytes)) continue;  // disk cache, else download (Rust core)
        auto alive = job.alive;
        auto done = job.done;
        auto data = std::make_shared<std::string>(std::move(bytes));
        brls::sync([alive, done, data] {
            auto a = alive.lock();
            if (a && *a) done(*data);
        });
    }
}

}  // namespace

void load(const std::string& url, std::weak_ptr<bool> alive, std::function<void(const std::string&)> done) {
    if (url.empty()) return;
    std::lock_guard<std::mutex> lk(mtx);
    if (!started) {
        started = true;
        for (int i = 0, n = kz::lowResourceMode() ? 1 : 3; i < n; i++) kz::runAsync(worker);
    }
    queue.push_back({url, alive, done});
    cv.notify_one();
}

}  // namespace covers

CoverCard::CoverCard(const std::string& t, const std::string& subtitle, const std::string& coverUrl)
    : Box(Axis::COLUMN) {
    setFocusable(true);
    setWidth(kWidth);
    setShrink(0);  // a row of cards that does not fit clips; it never squeezes the covers
    setMargins(0, kMarginX, ui::sp::xl - 2, kMarginX);
    setPadding(kPadding, kPadding, kPadding, kPadding);
    setCornerRadius(6);

    // Cover with overlays; the overlays are absolutely placed inside this box.
    auto* coverBox = new Box(Axis::COLUMN);
    coverBox->setWidth(kImageWidth);
    coverBox->setHeight(kImageHeight);
    image = new Image();
    image->setWidth(kImageWidth);
    image->setHeight(kImageHeight);
    image->setScalingType(ImageScalingType::FILL);
    image->setCornerRadius(4);
    image->setBackgroundColor(ui::clr::cover());
    coverBox->addView(image);

    centerText = ui::line("", ui::fs::heading, ui::clr::textSecondary());
    centerText->setHorizontalAlign(HorizontalAlign::CENTER);
    centerText->setPositionType(PositionType::ABSOLUTE);
    centerText->setPositionLeft(ui::sp::s);
    centerText->setPositionRight(ui::sp::s);
    centerText->setPositionTop(kImageHeight / 2 - 16);
    centerText->setVisibility(Visibility::GONE);
    coverBox->addView(centerText);

    badgeBox = new Box(Axis::ROW);
    badgeBox->setPositionType(PositionType::ABSOLUTE);
    badgeBox->setPositionTop(ui::sp::s);
    badgeBox->setPositionLeft(ui::sp::s);
    badgeBox->setMaxWidth(kImageWidth - 2 * ui::sp::s);
    badgeBox->setPadding(2, 8, 2, 8);
    badgeBox->setCornerRadius(4);
    badgeBox->setBackgroundColor(ui::clr::scrim());
    badgeBox->setVisibility(Visibility::GONE);
    badge = ui::line("", ui::fs::caption, nvgRGB(255, 255, 255));
    badgeBox->addView(badge);
    coverBox->addView(badgeBox);

    updateBox = new Box(Axis::ROW);
    updateBox->setPositionType(PositionType::ABSOLUTE);
    updateBox->setPositionTop(ui::sp::s);
    updateBox->setPositionRight(ui::sp::s);
    updateBox->setPadding(2, 7, 2, 7);
    updateBox->setCornerRadius(4);
    updateBox->setBackgroundColor(nvgRGB(230, 70, 70));
    updateBox->setVisibility(Visibility::GONE);
    updateLabel = ui::line("", ui::fs::caption, nvgRGB(255, 255, 255));
    updateBox->addView(updateLabel);
    coverBox->addView(updateBox);

    progressBox = new Box(Axis::ROW);
    progressBox->setPositionType(PositionType::ABSOLUTE);
    progressBox->setPositionBottom(ui::sp::s);
    progressBox->setPositionLeft(ui::sp::s);
    progressBox->setPositionRight(ui::sp::s);
    progressBox->setHeight(4);
    progressBox->setCornerRadius(2);
    progressBox->setBackgroundColor(nvgRGBA(0, 0, 0, 150));
    progressBox->setVisibility(Visibility::GONE);
    progressFill = new Box(Axis::ROW);
    progressFill->setHeight(4);
    progressFill->setCornerRadius(2);
    progressFill->setBackgroundColor(ui::clr::accent());
    progressBox->addView(progressFill);
    coverBox->addView(progressBox);
    addView(coverBox);

    title = ui::para(t, ui::fs::body - 1, ui::clr::text(), 2, true);
    title->setLineHeight(1.0f);
    title->setMarginTop(ui::sp::s);
    addView(title);

    sub = ui::line(subtitle, ui::fs::caption, ui::clr::textDim());
    sub->setHeight(ui::fs::caption * 1.5f);  // keeps rows aligned when there is no sub-line
    addView(sub);

    Image* img = image;
    covers::load(coverUrl, alive, [img](const std::string& bytes) {
        img->setImageFromMem((const unsigned char*)bytes.data(), (int)bytes.size());
    });
}

void CoverCard::setTitle(const std::string& t) { title->setText(t); }
void CoverCard::setSubtitle(const std::string& t) { sub->setText(ui::flat(t)); }

void CoverCard::setBadge(const std::string& text) {
    badge->setText(ui::flat(text));
    badgeBox->setVisibility(text.empty() ? Visibility::GONE : Visibility::VISIBLE);
}

void CoverCard::setUnwatched(int count) {
    if (count > 0) updateLabel->setText(std::to_string(count) + " 集未看");
    updateBox->setVisibility(count > 0 ? Visibility::VISIBLE : Visibility::GONE);
    // Both pills share the top edge: the left one gives way.
    badgeBox->setMaxWidth(kImageWidth - 2 * ui::sp::s - (count > 0 ? 70 : 0));
}

void CoverCard::setProgress(float fraction) {
    bool show = fraction > 0;
    progressBox->setVisibility(show ? Visibility::VISIBLE : Visibility::GONE);
    if (show) progressFill->setWidth((kImageWidth - 2 * ui::sp::s) * std::min(1.0f, fraction));
}

void CoverCard::setCenterText(const std::string& text) {
    centerText->setText(ui::flat(text));
    centerText->setVisibility(text.empty() ? Visibility::GONE : Visibility::VISIBLE);
}

CardGrid::CardGrid(int perRow) : Box(Axis::COLUMN), perRow(perRow) {}

void CardGrid::addCard(View* card) {
    if (!row || items.size() % perRow == 0) {
        row = new Box(Axis::ROW);
        addView(row);
    }
    row->addView(card);
    items.push_back(card);
}

void CardGrid::removeLast(View* card) {
    if (!row || items.empty() || items.back() != card) return;
    row->removeView(card);
    items.pop_back();
    if (row->getChildren().empty()) {  // the last row held only this card
        removeView(row);
        row = nullptr;
        if (!getChildren().empty()) row = dynamic_cast<Box*>(getChildren().back());
    }
}

void CardGrid::clearCards() {
    clearViews();
    row = nullptr;
    items.clear();
}
