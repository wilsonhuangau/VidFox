#pragma once

#include <mpv/client.h>
#include <mpv/render_gl.h>

#include <atomic>
#include <borealis.hpp>
#include <functional>
#include <memory>
#include <string>
#include <utility>
#include <vector>

#include "core/engine.hpp"

// Fullscreen mpv video surface with a NanoVG on-screen display.
// Rendering: mpv draws into an OpenGL FBO each frame; the FBO texture is shown as a NanoVG image.
class VideoView : public brls::Box {
public:
    VideoView();
    ~VideoView() override;

    void load(const kz::VideoSource& src, double startSeconds = 0, const std::string& fallbackUrl = "");
    void stopPlayback();

    void togglePause();
    void seekRelative(double seconds);
    void setSpeed(double speed);
    void stepSpeed(int dir);
    void cycleAspect();
    void changeVolume(int delta);
    void showOsd(const std::string& message = "");

    double position() const { return pos; }
    double duration() const { return dur; }
    double speed() const { return spd; }
    bool paused() const { return isPaused; }
    bool ended() const { return isEnded; }
    // True while any player is playing or loading (not paused, ended or stopped): keeps the
    // screen from dimming / auto-sleeping (main.cpp polls this).
    static bool anyPlaying() { return activeCount.load() > 0; }
    // A player is open (paused, ended or loading included). UI thread only.
    static bool anyOpen() { return !live.empty(); }

    void setTitle(const std::string& t) { title = t; }
    void setStatus(const std::string& s) { status = s; }
    // Ads still inside a local file: [from, to) seconds, jumped over while playing.

    // Called on the UI thread when the file ends (not on user stop).
    std::function<void()> onEnded;
    std::function<void(const std::string&)> onError;

    void draw(NVGcontext* vg, float x, float y, float w, float h, brls::Style style,
              brls::FrameContext* ctx) override;

    static constexpr double kSpeeds[] = {0.5, 0.75, 1.0, 1.25, 1.5, 2.0, 3.0};

private:
    void initMpv();
    // Frees the player completely: render context (GL objects, hardware-decoder interop) and
    // the mpv core (decoder, frame pools, demuxer cache). The next load() makes a new one.
    void releaseMpv();
    void applyUserSettings();
    void outOfMemory(const std::string& why);
    void handleEvents();       // drains mpv's events; draws a frame only if the OSD changed
    void handleEventsInner();
    std::string screenState() const;
    void ensureFbo(int w, int h);
    void drawOsd(NVGcontext* vg, float x, float y, float w, float h);
    void syncActive();

    mpv_handle* mpv = nullptr;
    mpv_render_context* render = nullptr;
    std::shared_ptr<bool> alive = std::make_shared<bool>(true);
    std::atomic<bool> redraw{false};
    std::atomic<bool> eventsPending{false};  // set by mpv's wakeup callback (any thread)
    static inline std::vector<VideoView*> live;  // players whose events the run loop drains (UI thread)

    unsigned int fbo = 0, tex = 0;
    int fboW = 0, fboH = 0;
    int nvgImage = -1;

    double pos = 0, dur = 0, spd = 1.0, cachedSecs = 0, seekTarget = -1;
    // Ad-free local playlist: the original source, played instead if mpv cannot open the playlist.
    kz::VideoSource fallback;
    double fallbackStart = 0;
    bool isPaused = false, isEnded = false, buffering = true, loaded = false;
    bool started = false, counted = false;  // started: a file was loaded and not stopped
    bool holding = false;                   // counted in startedCount
    bool mpvUsed = false;                   // a file was loaded into the current mpv
    bool oomStopped = false;
    static inline std::atomic<int> activeCount{0};
    static inline int startedCount = 0;     // players with a file loaded (UI thread only)
    brls::Time lastMemLog = 0;
    int aspectMode = 0;
    bool allocErrorShown = false;
    double volume = 100;
    std::string title, status, osdMessage;
    // OSD text layout caches (measured when the text or window changes, not every frame).
    std::string shownTitle, shownTitleSrc;
    float shownTitleWidth = -1, timeSlotShort = -1, timeSlotLong = -1;
    static constexpr float kSpeedSlot = 90;
    brls::Time osdUntil = 0;
};
