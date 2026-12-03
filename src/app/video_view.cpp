#include "app/video_view.hpp"
#include "app/ui.hpp"
#include "core/threads.hpp"

#ifdef __PSV__
// PS Vita: OpenGL ES 2 (PVR_PSP2) through SDL2, as in borealis' sdl_video.cpp.
#include <GLES2/gl2.h>
#include <SDL2/SDL.h>
#define NANOVG_GLES2
#include <nanovg_gl.h>
#define nvglCreateImageFromHandle nvglCreateImageFromHandleGLES2
#else
#include <glad/glad.h>
#define NANOVG_GL3
#include <nanovg_gl.h>
#define nvglCreateImageFromHandle nvglCreateImageFromHandleGL3
#include <GLFW/glfw3.h>
#endif

#ifdef __SWITCH__
#include <switch.h>
#endif

#ifdef __SWITCH__
#include <malloc.h>
#endif

#include <algorithm>
#include <atomic>
#include <clocale>
#include <cmath>

#include "core/rust.hpp"

using namespace brls;

void heapPoolLog();  // heap_pool.cpp

namespace {

#ifdef __PSV__
void* getProcAddress(void*, const char* name) { return SDL_GL_GetProcAddress(name); }
#else
void* getProcAddress(void*, const char* name) { return (void*)glfwGetProcAddress(name); }
#endif

std::string fmtSpeed(double v) {
    char buf[16];
    snprintf(buf, sizeof buf, "%.2f", v);
    std::string r = buf;
    while (r.back() == '0') r.pop_back();
    if (r.back() == '.') r.pop_back();
    return r + "x";
}

std::string fmtTime(double s) {
    if (s < 0 || std::isnan(s)) s = 0;
    int t = (int)s;
    char buf[32];
    if (t >= 3600)
        snprintf(buf, sizeof buf, "%d:%02d:%02d", t / 3600, (t / 60) % 60, t % 60);
    else
        snprintf(buf, sizeof buf, "%02d:%02d", t / 60, t % 60);
    return buf;
}

constexpr Time kOsdTime = 3500000;  // µs
constexpr Time kMemLogPeriod = 60000000;  // µs

// The malloc heap. libnx claims all of the process memory as heap at start, so the process
// counters stay flat; what matters is how far malloc has grown into it (arena) and how much of
// that is free but split into pieces (fragmentation: arena grows while in-use stays flat).
void logMemory(const char* why) {
#ifdef __SWITCH__
    struct mallinfo mi = mallinfo();
    u64 total = 0;
    svcGetInfo(&total, InfoType_TotalMemorySize, CUR_PROCESS_HANDLE, 0);
    Logger::info("mem[{}]: malloc in use {} MiB, heap grown to {} of {} MiB, free inside {} MiB in {} pieces", why,
                 (size_t)mi.uordblks >> 20, (size_t)mi.arena >> 20, total >> 20, (size_t)mi.fordblks >> 20,
                 (size_t)mi.ordblks);
    heapPoolLog();
#else
    (void)why;
#endif
}

}  // namespace

VideoView::VideoView() {
    setFocusable(true);
    setHideHighlight(true);
    setHideClickAnimation(true);
    setGrow(1.0f);
    // One run-loop subscription for all players, never removed: a player can be deleted while
    // the loop event is firing (onEnded closing it), and erasing from brls::Event's list then
    // would break its iteration.
    static bool subscribed = false;
    if (!subscribed) {
        subscribed = true;
        Application::getRunLoopEvent()->subscribe([] {
            std::vector<VideoView*> now = live;
            for (VideoView* v : now)
                if (std::find(live.begin(), live.end(), v) != live.end() && v->eventsPending.exchange(false))
                    v->handleEvents();
        });
    }
    live.push_back(this);
    initMpv();
}

VideoView::~VideoView() {
    *alive = false;
    live.erase(std::remove(live.begin(), live.end(), this), live.end());
    started = false;
    syncActive();
    releaseMpv();
    if (nvgImage >= 0) nvgDeleteImage(Application::getNVGContext(), nvgImage);
    if (fbo) glDeleteFramebuffers(1, &fbo);
    if (tex) glDeleteTextures(1, &tex);
}

void VideoView::initMpv() {
    setlocale(LC_NUMERIC, "C");  // required by libmpv
    mpv = mpv_create();
    if (!mpv) {
        Logger::error("mpv_create failed");
        return;
    }
    // An option this libmpv does not know is rejected without a sound: log it.
    auto opt = [this](const char* name, const char* value) {
        int r = mpv_set_option_string(mpv, name, value);
        if (r < 0) Logger::error("mpv: option {}={} rejected: {}", name, value, mpv_error_string(r));
    };
    opt("terminal", "no");
    opt("msg-level", "all=warn");
    opt("vo", "libmpv");
    #ifdef __SWITCH__
    // "auto-safe" leaves out nvtegra (the Switch's hardware decoder): software decoding then
    // keeps the CPU busy for the whole episode. NiuTV uses "auto" here too.
    opt("hwdec", "auto");
#elif defined(__PSV__)
    opt("hwdec", "vita-copy");  // the Vita's H.264 decoder
#else
    opt("hwdec", "auto-safe");
#endif
    opt("keep-open", "yes");  // keep last frame, report eof via property
    opt("idle", "yes");
    opt("cache", "yes");
    // Applet (album) mode has little memory: keep the demuxer cache small there.
    bool low = kz::lowResourceMode();
    opt("demuxer-max-bytes", low ? "16MiB" : "64MiB");
    opt("demuxer-max-back-bytes", low ? "2MiB" : "16MiB");
    opt("demuxer-readahead-secs", low ? "20" : "60");
    opt("network-timeout", "20");
    opt("audio-pitch-correction", "yes");
    opt("video-timing-offset", "0");
    // Settings > 省电画面缩放: the cheap filters of mpv's "fast" profile instead of the default
    // lanczos/hermite scalers, dithering and linear-light passes (less GPU work per frame).
    if (kz_settings_fast_scale()) {
        for (const char* o : {"scale", "dscale", "cscale"}) opt(o, "bilinear");
        opt("dither", "no");
        opt("correct-downscaling", "no");
        opt("linear-downscaling", "no");
        opt("sigmoid-upscaling", "no");
        opt("hdr-compute-peak", "no");
    }
    // Local HLS downloads reference sibling files and AES keys.
    opt("demuxer-lavf-o",
                          "protocol_whitelist=[file,http,https,tcp,tls,crypto,data,httpproxy]");
#ifdef __SWITCH__
    // Upload the copied-back frames through a reused pixel buffer. Without it each frame's
    // glTexSubImage2D gets a fresh staging buffer from Mesa; that churn of large aligned blocks
    // fragmented the heap until one episode filled it (2026-11-29). With a PBO bound Mesa still
    // makes a staging buffer per frame; heap_pool.cpp keeps those out of the main heap.
    opt("opengl-pbo", "yes");  // mpv 0.39 name ("gl-pbo" is rejected)
    // Options for testing without a rebuild: sdmc:/switch/VidFox/mpv.conf (read last, so it wins).
    opt("config-dir", "sdmc:/switch/VidFox");
    opt("config", "yes");
    opt("vd-lavc-threads", "4");
    opt("vd-lavc-skiploopfilter", "all");
    opt("vd-lavc-fast", "yes");
    opt("audio-channels", "stereo");
    opt("tls-verify", "no");
#elif defined(__PSV__)
    // After wiliwili's PSV settings.
    opt("config-dir", "ux0:data/VidFox");
    opt("config", "yes");
    opt("vd-lavc-threads", "4");
    opt("vd-lavc-skiploopfilter", "all");
    opt("vd-lavc-fast", "yes");
    opt("fbo-format", "rgba8");
    opt("video-latency-hacks", "yes");  // otherwise vo_wait_frame() is never woken up
    opt("audio-channels", "stereo");
    opt("tls-verify", "no");
#endif
    if (mpv_initialize(mpv) < 0) {
        Logger::error("mpv_initialize failed");
        mpv_terminate_destroy(mpv);
        mpv = nullptr;
        return;
    }

    Logger::info("mpv: initialized");
    mpv_request_log_messages(mpv, "warn");  // copied into the app log (log.txt on the Switch)
    mpv_opengl_init_params gl{getProcAddress, nullptr};
    int adv = 1;
    mpv_render_param params[] = {
        {MPV_RENDER_PARAM_API_TYPE, (void*)MPV_RENDER_API_TYPE_OPENGL},
        {MPV_RENDER_PARAM_OPENGL_INIT_PARAMS, &gl},
        {MPV_RENDER_PARAM_ADVANCED_CONTROL, &adv},
        {MPV_RENDER_PARAM_INVALID, nullptr},
    };
    if (mpv_render_context_create(&render, mpv, params) < 0) {
        Logger::error("mpv_render_context_create failed");
        render = nullptr;
    } else {
        Logger::info("mpv: render context created");
        // A new video frame (from mpv's thread): wake the idle main loop to draw it.
        mpv_render_context_set_update_callback(
            render,
            [](void* p) {
                static_cast<VideoView*>(p)->redraw = true;
                Application::requestFrame();
            },
            this);
    }

    mpv_observe_property(mpv, 1, "time-pos", MPV_FORMAT_DOUBLE);
    mpv_observe_property(mpv, 2, "duration", MPV_FORMAT_DOUBLE);
    mpv_observe_property(mpv, 3, "pause", MPV_FORMAT_FLAG);
    mpv_observe_property(mpv, 4, "speed", MPV_FORMAT_DOUBLE);
    mpv_observe_property(mpv, 5, "paused-for-cache", MPV_FORMAT_FLAG);
    mpv_observe_property(mpv, 6, "eof-reached", MPV_FORMAT_FLAG);
    mpv_observe_property(mpv, 7, "demuxer-cache-duration", MPV_FORMAT_DOUBLE);
    mpv_observe_property(mpv, 8, "seeking", MPV_FORMAT_FLAG);

    // Events (from mpv's thread) are picked up by the main loop, which checks for them about 60
    // times a second even while idle (see the run-loop subscription in the constructor). Not
    // brls::sync: that also draws a frame per call, and time-pos alone changes every video frame,
    // so the whole screen was drawn more often than the video itself (~37 fps for 24-30 fps video).
    mpv_set_wakeup_callback(
        mpv, [](void* p) { static_cast<VideoView*>(p)->eventsPending = true; }, this);
}

void VideoView::releaseMpv() {
    if (!mpv && !render) return;
    // The render context first: it owns the GL side (textures, the nvtegra interop) and must
    // go while the core still exists.
    if (render) {
        mpv_render_context_set_update_callback(render, nullptr, nullptr);
        mpv_render_context_free(render);
        render = nullptr;
    }
    if (mpv) {
        mpv_set_wakeup_callback(mpv, nullptr, nullptr);
        mpv_terminate_destroy(mpv);
        mpv = nullptr;
    }
    mpvUsed = false;
    redraw = false;
    Logger::info("mpv: released");
}

// Volume, speed and aspect survive a new player (one per episode).
void VideoView::applyUserSettings() {
    if (!mpv) return;
    mpv_set_property(mpv, "volume", MPV_FORMAT_DOUBLE, &volume);
    mpv_set_property(mpv, "speed", MPV_FORMAT_DOUBLE, &spd);
    const char* ratio[] = {"-1", "16:9", "4:3", "-1"};
    mpv_set_property_string(mpv, "video-aspect-override", ratio[aspectMode]);
    mpv_set_property_string(mpv, "keepaspect", aspectMode == 3 ? "no" : "yes");
}

void VideoView::outOfMemory(const std::string& why) {
    if (oomStopped) return;
    oomStopped = true;
    Logger::error("video: out of memory ({}), stopping playback", why);
    logMemory("oom");
    started = false;
    syncActive();
    releaseMpv();  // frees the decoder's buffers before the renderer runs out too
    logMemory("oom, released");
    status = "内存不足，已停止播放。按 B 返回后可重新播放本集";
    if (onError) onError(status);
}

void VideoView::load(const kz::VideoSource& srcIn, double startSeconds, const std::string& fallbackUrl) {
    // A new player per episode: switching files inside one mpv kept growing memory until the
    // hardware decoder and then the renderer could not allocate (crash in Mesa, 2026-11-29).
    if (mpvUsed) releaseMpv();
    if (!mpv) {
        initMpv();
        applyUserSettings();
    }
    if (oomStopped) status.clear();  // the out-of-memory message
    oomStopped = false;
    if (!mpv) {
        if (onError) onError("mpv 初始化失败");
        return;
    }
    kz::VideoSource src = srcIn;
    fallback = kz::VideoSource();
    if (!fallbackUrl.empty()) {
        fallback = srcIn;
        fallback.url = fallbackUrl;
        fallback.hls = true;
        fallbackStart = startSeconds;
    }
    // mpv hands HLS URLs to FFmpeg unopened, and FFmpeg reads "sdmc:" as an unknown protocol:
    // the playlist then fails in lavf and mpv plays it as a plain list, one segment per file.
    // A path without the device is on the SD card too.
    if (src.url.rfind("sdmc:/", 0) == 0 && src.url.size() > 5 && src.url.compare(src.url.size() - 5, 5, ".m3u8") == 0)
        src.url = src.url.substr(5);
    // Same on the Vita, where a path needs its device: FFmpeg's file protocol takes "file:ux0:...".
    if (src.url.rfind("ux0:", 0) == 0 && src.url.size() > 5 && src.url.compare(src.url.size() - 5, 5, ".m3u8") == 0)
        src.url = "file:" + src.url;
    Logger::info("mpv: load {} (start {:.0f}s)", src.url, startSeconds);
    isEnded = false;
    started = true;
    syncActive();
    buffering = true;
    loaded = false;
    pos = 0;
    dur = 0;
    std::string ua = src.userAgent.empty() ? kz::kDefaultUA : src.userAgent;
    mpv_set_property_string(mpv, "user-agent", ua.c_str());
    mpv_set_property_string(mpv, "referrer", src.referer.c_str());
    std::string hdr = src.referer.empty() ? "" : "Origin: " + kz::urlOrigin(src.referer);
    mpv_set_property_string(mpv, "http-header-fields", hdr.c_str());
    // A local playlist (ads left out) points at the CDN: hand the headers to the HLS demuxer's
    // nested connections explicitly too (mpv versions differ in what they propagate).
    std::string lavf = "protocol_whitelist=[file,http,https,tcp,tls,crypto,data,httpproxy]";
    bool localPlaylist = src.url.find("://") == std::string::npos && src.url.size() > 5 &&
                         src.url.compare(src.url.size() - 5, 5, ".m3u8") == 0;
    if (localPlaylist && ua.find(']') == std::string::npos && src.referer.find(']') == std::string::npos) {
        lavf += ",user_agent=[" + ua + "]";
        if (!src.referer.empty()) lavf += ",referer=[" + src.referer + "]";
    }
    mpv_set_property_string(mpv, "demuxer-lavf-o", lavf.c_str());
    std::string opts = startSeconds > 5 ? "start=" + std::to_string((int)startSeconds) : "";
#ifdef __PSV__
    // The Vita's libmpv is 0.36: loadfile <url> <flags> <options>
    const char* cmd[] = {"loadfile", src.url.c_str(), "replace", opts.c_str(), nullptr};
#else
    // libmpv >= 0.38 (Switch has 0.39): loadfile <url> <flags> <index> <options>
    const char* cmd[] = {"loadfile", src.url.c_str(), "replace", "-1", opts.c_str(), nullptr};
#endif
    if (mpv_command(mpv, cmd) < 0) status = "无法打开视频地址";
    mpvUsed = true;
    logMemory("load");
    lastMemLog = getCPUTimeUsec();
    int no = 0;
    mpv_set_property(mpv, "pause", MPV_FORMAT_FLAG, &no);
    showOsd();
}

void VideoView::syncActive() {
    if (started != holding) {
        holding = started;
        startedCount += started ? 1 : -1;
        kz_dl_set_playback(startedCount > 0);
    }
    bool want = started && !isPaused && !isEnded;
    if (want == counted) return;
    counted = want;
    activeCount += want ? 1 : -1;
}

void VideoView::stopPlayback() {
    started = false;
    syncActive();
    // Free the decoder now (the next episode may take a while to resolve); load() makes a new player.
    releaseMpv();
}

void VideoView::togglePause() {
    if (!mpv) return;
    const char* cmd[] = {"cycle", "pause", nullptr};
    mpv_command(mpv, cmd);
    showOsd();
}

void VideoView::seekRelative(double seconds) {
    if (!mpv) return;
    double base = seekTarget >= 0 ? seekTarget : pos;
    double target = base + seconds;
    if (target < 0) target = 0;
    if (dur > 0 && target > dur - 1) target = dur - 1;
    seekTarget = target;
    std::string t = std::to_string(target);
    const char* cmd[] = {"seek", t.c_str(), "absolute+keyframes", nullptr};
    mpv_command_async(mpv, 0, cmd);
    showOsd(std::string(seconds > 0 ? "快进 " : "快退 ") + std::to_string((int)std::abs(seconds)) + " 秒");
}

void VideoView::setSpeed(double s) {
    if (!mpv) return;
    mpv_set_property(mpv, "speed", MPV_FORMAT_DOUBLE, &s);
    showOsd("倍速 " + fmtSpeed(s));
}

void VideoView::stepSpeed(int dir) {
    int n = sizeof(kSpeeds) / sizeof(kSpeeds[0]);
    int cur = 2;
    for (int i = 0; i < n; i++)
        if (std::abs(kSpeeds[i] - spd) < 0.01) cur = i;
    int next = std::max(0, std::min(n - 1, cur + dir));
    setSpeed(kSpeeds[next]);
}

void VideoView::cycleAspect() {
    if (!mpv) return;
    static const char* names[] = {"自动", "16:9", "4:3", "拉伸填满"};
    aspectMode = (aspectMode + 1) % 4;
    const char* ratio[] = {"-1", "16:9", "4:3", "-1"};
    mpv_set_property_string(mpv, "video-aspect-override", ratio[aspectMode]);
    mpv_set_property_string(mpv, "keepaspect", aspectMode == 3 ? "no" : "yes");
    showOsd(std::string("画面比例：") + names[aspectMode]);
}

void VideoView::changeVolume(int delta) {
    if (!mpv) return;
    volume = std::max(0.0, std::min(130.0, volume + delta));
    mpv_set_property(mpv, "volume", MPV_FORMAT_DOUBLE, &volume);
    showOsd("音量 " + std::to_string((int)volume) + "%");
}

void VideoView::showOsd(const std::string& message) {
    osdMessage = message;
    osdUntil = getCPUTimeUsec() + kOsdTime;
}

// What the OSD shows, coarse enough that playback alone (time-pos every frame) does not change
// it while the OSD is hidden, and changes it at most once a second while it is shown.
std::string VideoView::screenState() const {
    bool osd = getCPUTimeUsec() < osdUntil || isPaused || isEnded || (!loaded && status.empty());
    std::string s = status + '|' + osdMessage;
    s += loaded ? 'L' : '-';
    s += buffering ? 'B' : '-';
    s += isPaused ? 'P' : '-';
    s += isEnded ? 'E' : '-';
    if (osd) {
        double shown = seekTarget >= 0 ? seekTarget : pos;
        char b[96];
        snprintf(b, sizeof b, "|%d|%d|%d|%.2f", (int)shown, (int)dur, (int)cachedSecs, spd);
        s += b;
    }
    return s;
}

void VideoView::handleEvents() {
    std::string before = screenState();
    std::weak_ptr<bool> weak = alive;  // onEnded / onError may close the player
    handleEventsInner();
    auto a = weak.lock();
    if (a && *a && screenState() != before) Application::requestFrame();
}

void VideoView::handleEventsInner() {
    std::string oom;
    while (mpv && oom.empty()) {
        mpv_event* ev = mpv_wait_event(mpv, 0);
        if (ev->event_id == MPV_EVENT_NONE) {
            syncActive();
            break;
        }
        switch (ev->event_id) {
            case MPV_EVENT_PROPERTY_CHANGE: {
                auto* p = (mpv_event_property*)ev->data;
                if (p->format == MPV_FORMAT_NONE) break;
                std::string name = p->name;
                if (name == "time-pos") pos = *(double*)p->data;
                else if (name == "duration") dur = *(double*)p->data;
                else if (name == "pause") isPaused = *(int*)p->data;
                else if (name == "speed") spd = *(double*)p->data;
                else if (name == "paused-for-cache") buffering = *(int*)p->data;
                else if (name == "demuxer-cache-duration") cachedSecs = *(double*)p->data;
                else if (name == "seeking") {
                    if (!*(int*)p->data) seekTarget = -1;
                } else if (name == "eof-reached" && *(int*)p->data && loaded && !isEnded) {
                    isEnded = true;
                    if (onEnded) onEnded();
                }
                break;
            }
            case MPV_EVENT_FILE_LOADED:
                {
                    char* hw = mpv_get_property_string(mpv, "hwdec-current");
                    Logger::info("mpv: file loaded, hwdec={}", hw && *hw ? hw : "no (software)");
                    if (hw) mpv_free(hw);
                }
                loaded = true;
                buffering = false;
                break;
            case MPV_EVENT_PLAYBACK_RESTART:
                buffering = false;
                seekTarget = -1;
                break;
            case MPV_EVENT_END_FILE: {
                auto* e = (mpv_event_end_file*)ev->data;
                Logger::info("mpv: end file, reason {} error {}", (int)e->reason, mpv_error_string(e->error));
                // The ad-free playlist did not open as HLS (error, or mpv turned it into a plain
                // playlist): play the original instead.
                if (!fallback.url.empty() && !loaded &&
                    (e->reason == MPV_END_FILE_REASON_ERROR || e->reason == MPV_END_FILE_REASON_REDIRECT)) {
                    Logger::warning("mpv: ad-free playlist failed, playing the original");
                    kz::VideoSource f = fallback;
                    load(f, fallbackStart);
                    showOsd("去广告列表无法播放，已改为原始地址");
                    break;
                }
                if (e->reason == MPV_END_FILE_REASON_ERROR) {
                    std::string msg = std::string("播放失败：") + mpv_error_string(e->error);
                    status = msg;
                    started = false;
                    if (onError) onError(msg);
                }
                break;
            }
            case MPV_EVENT_LOG_MESSAGE: {
                auto* m = (mpv_event_log_message*)ev->data;
                std::string text = m->text ? m->text : "";
                while (!text.empty() && text.back() == '\n') text.pop_back();
                Logger::info("mpv[{}] {}: {}", m->level ? m->level : "", m->prefix ? m->prefix : "", text);
                // Frame allocation failing means memory is gone; rendering on would crash
                // inside Mesa. Stop first (after this loop: mpv is still being read here).
                if (text.find("Failed to create buffer") != std::string::npos ||
                    text.find("get_buffer() failed") != std::string::npos)
                    oom = text;
                break;
            }
            default:
                break;
        }
    }
    if (!oom.empty()) outOfMemory(oom);
}

namespace {
// mpv and the FBO setup change GL bindings behind NanoVG's back. NanoVG caches the bound texture,
// so a stale binding makes its font-atlas uploads land in the wrong texture (garbled text).
// Save everything they touch and put it back.
struct GlStateGuard {
    GLint activeTex = 0, tex = 0, program = 0, vao = 0, arrayBuf = 0, unpackBuf = 0, fbo = 0;
    GLint vp[4] = {0, 0, 0, 0};
    GLint unpackAlign = 4, unpackRow = 0, unpackSkipP = 0, unpackSkipR = 0;
    GLboolean blend = GL_FALSE, scissor = GL_FALSE, depth = GL_FALSE, stencil = GL_FALSE, cull = GL_FALSE;
    GlStateGuard() {
        glGetIntegerv(GL_ACTIVE_TEXTURE, &activeTex);
        glActiveTexture(GL_TEXTURE0);
        glGetIntegerv(GL_TEXTURE_BINDING_2D, &tex);
        glGetIntegerv(GL_CURRENT_PROGRAM, &program);
        glGetIntegerv(GL_ARRAY_BUFFER_BINDING, &arrayBuf);
        glGetIntegerv(GL_FRAMEBUFFER_BINDING, &fbo);
        glGetIntegerv(GL_VIEWPORT, vp);
        glGetIntegerv(GL_UNPACK_ALIGNMENT, &unpackAlign);
#ifndef __PSV__  // GLES 2 has no VAOs, pixel buffers or unpack row settings
        glGetIntegerv(GL_VERTEX_ARRAY_BINDING, &vao);
        glGetIntegerv(GL_PIXEL_UNPACK_BUFFER_BINDING, &unpackBuf);
        glGetIntegerv(GL_UNPACK_ROW_LENGTH, &unpackRow);
        glGetIntegerv(GL_UNPACK_SKIP_PIXELS, &unpackSkipP);
        glGetIntegerv(GL_UNPACK_SKIP_ROWS, &unpackSkipR);
#endif
        blend = glIsEnabled(GL_BLEND);
        scissor = glIsEnabled(GL_SCISSOR_TEST);
        depth = glIsEnabled(GL_DEPTH_TEST);
        stencil = glIsEnabled(GL_STENCIL_TEST);
        cull = glIsEnabled(GL_CULL_FACE);
    }
    ~GlStateGuard() {
        auto set = [](GLenum cap, GLboolean on) { on ? glEnable(cap) : glDisable(cap); };
        glBindFramebuffer(GL_FRAMEBUFFER, fbo);
        glViewport(vp[0], vp[1], vp[2], vp[3]);
        glPixelStorei(GL_UNPACK_ALIGNMENT, unpackAlign);
#ifndef __PSV__
        glPixelStorei(GL_UNPACK_ROW_LENGTH, unpackRow);
        glPixelStorei(GL_UNPACK_SKIP_PIXELS, unpackSkipP);
        glPixelStorei(GL_UNPACK_SKIP_ROWS, unpackSkipR);
        glBindBuffer(GL_PIXEL_UNPACK_BUFFER, unpackBuf);
        glBindVertexArray(vao);
#endif
        glBindBuffer(GL_ARRAY_BUFFER, arrayBuf);
        glUseProgram(program);
        glActiveTexture(GL_TEXTURE0);
        glBindTexture(GL_TEXTURE_2D, tex);
        glActiveTexture(activeTex);
        set(GL_BLEND, blend);
        set(GL_SCISSOR_TEST, scissor);
        set(GL_DEPTH_TEST, depth);
        set(GL_STENCIL_TEST, stencil);
        set(GL_CULL_FACE, cull);
    }
};
}  // namespace

void VideoView::ensureFbo(int w, int h) {
    if (w == fboW && h == fboH && fbo) return;
    // After a failed allocation (out of GPU memory) retry once a second, not every frame.
    static brls::Time lastFail = 0;
    brls::Time now = brls::getCPUTimeUsec();
    if (lastFail && now - lastFail < 1000000) return;
    lastFail = 0;
    GlStateGuard guard;
    NVGcontext* vg = Application::getNVGContext();
    if (nvgImage >= 0) {
        nvgDeleteImage(vg, nvgImage);
        nvgImage = -1;
    }
    // Recreate both objects on every size change. Re-specifying a texture that is still
    // attached to an FBO crashes Mesa on the Switch (st_update_renderbuffer_surface).
    if (fbo) glDeleteFramebuffers(1, &fbo);
    if (tex) glDeleteTextures(1, &tex);
    fbo = tex = 0;
    fboW = fboH = 0;

    while (glGetError() != GL_NO_ERROR) {
    }  // drop errors left by earlier GL calls so the check below only sees ours
    // mpv may leave a pixel-unpack buffer bound; glTexImage2D(nullptr) would then read from it.
#ifndef __PSV__
    glBindBuffer(GL_PIXEL_UNPACK_BUFFER, 0);
#endif
    glActiveTexture(GL_TEXTURE0);
    glGenTextures(1, &tex);
    glBindTexture(GL_TEXTURE_2D, tex);
#ifdef __PSV__
    glTexImage2D(GL_TEXTURE_2D, 0, GL_RGBA, w, h, 0, GL_RGBA, GL_UNSIGNED_BYTE, nullptr);
#else
    glTexImage2D(GL_TEXTURE_2D, 0, GL_RGBA8, w, h, 0, GL_RGBA, GL_UNSIGNED_BYTE, nullptr);
#endif
    glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_MIN_FILTER, GL_LINEAR);
    glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_MAG_FILTER, GL_LINEAR);
    glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_WRAP_S, GL_CLAMP_TO_EDGE);
    glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_WRAP_T, GL_CLAMP_TO_EDGE);
    glBindTexture(GL_TEXTURE_2D, 0);
    if (glGetError() != GL_NO_ERROR) {
        Logger::error("video: cannot allocate {}x{} texture", w, h);
        lastFail = now;
        if (onError && !allocErrorShown) {
            allocErrorShown = true;
            onError("显存不足，无法显示视频。请按住 R 键启动任意游戏，进入完整模式再打开 VidFox。");
        }
        glDeleteTextures(1, &tex);
        tex = 0;
        return;
    }

    GLint prevFbo = 0;
    glGetIntegerv(GL_FRAMEBUFFER_BINDING, &prevFbo);
    glGenFramebuffers(1, &fbo);
    glBindFramebuffer(GL_FRAMEBUFFER, fbo);
    glFramebufferTexture2D(GL_FRAMEBUFFER, GL_COLOR_ATTACHMENT0, GL_TEXTURE_2D, tex, 0);
    bool complete = glCheckFramebufferStatus(GL_FRAMEBUFFER) == GL_FRAMEBUFFER_COMPLETE;
    if (complete) {
        glClearColor(0, 0, 0, 1);
        glClear(GL_COLOR_BUFFER_BIT);
    }
    glBindFramebuffer(GL_FRAMEBUFFER, prevFbo);
    if (!complete) {
        Logger::error("video: framebuffer {}x{} incomplete", w, h);
        glDeleteFramebuffers(1, &fbo);
        glDeleteTextures(1, &tex);
        fbo = tex = 0;
        return;
    }
    Logger::info("video: framebuffer {}x{}", w, h);
    fboW = w;
    fboH = h;
    nvgImage = nvglCreateImageFromHandle(vg, tex, w, h, NVG_IMAGE_NODELETE);
    redraw = true;
}

void VideoView::draw(NVGcontext* vg, float x, float y, float w, float h, Style style, FrameContext* ctx) {
    if (started) {
        Time now = getCPUTimeUsec();
        if (now - lastMemLog >= kMemLogPeriod) {
            lastMemLog = now;
            logMemory("playing");
        }
    }
    nvgBeginPath(vg);
    nvgRect(vg, x, y, w, h);
    nvgFillColor(vg, nvgRGB(0, 0, 0));
    nvgFill(vg);

    if (render) {
        float scale = Application::windowScale;
        int pw = (int)(w * scale);
        int ph = (int)(h * scale);
        // Skip frames while the view is still being laid out or animated in (tiny sizes).
        if (pw < 64 || ph < 64) return drawOsd(vg, x, y, w, h);
        ensureFbo(pw, ph);
        if (fbo && redraw.exchange(false) && (mpv_render_context_update(render) & MPV_RENDER_UPDATE_FRAME)) {
            GlStateGuard guard;
            mpv_opengl_fbo f{(int)fbo, pw, ph, 0};
            int flip = 0;
            mpv_render_param rp[] = {
                {MPV_RENDER_PARAM_OPENGL_FBO, &f},
                {MPV_RENDER_PARAM_FLIP_Y, &flip},
                {MPV_RENDER_PARAM_INVALID, nullptr},
            };
            mpv_render_context_render(render, rp);
            mpv_render_context_report_swap(render);
        }
        if (nvgImage >= 0) {
            NVGpaint paint = nvgImagePattern(vg, x, y, w, h, 0, nvgImage, 1.0f);
            nvgBeginPath(vg);
            nvgRect(vg, x, y, w, h);
            nvgFillPaint(vg, paint);
            nvgFill(vg);
        }
    }
    drawOsd(vg, x, y, w, h);
}

void VideoView::drawOsd(NVGcontext* vg, float x, float y, float w, float h) {
    Time now = getCPUTimeUsec();
    bool osd = now < osdUntil || isPaused || isEnded || (!loaded && status.empty());
    int font = Application::getDefaultFont();  // the CJK font on the Switch; FONT_REGULAR there is the Japanese system font

    // Centre: buffering / error status. Long messages (errors) wrap to three lines.
    std::string centre;
    if (!status.empty()) centre = status;
    else if (!loaded) centre = "正在加载…";
    else if (buffering) centre = "缓冲中…";
    if (!centre.empty()) {
        nvgFontFaceId(vg, font);
        nvgFontSize(vg, 26);
        nvgTextAlign(vg, NVG_ALIGN_CENTER | NVG_ALIGN_TOP);
        float lineH = 26 * 1.45f, widest = 0;
        auto lines = ui::breakLines(vg, centre, w - 200, 3, &widest);
        float boxW = widest + 40, boxH = lineH * lines.size() + 16, top = y + (h - boxH) / 2;
        nvgBeginPath(vg);
        nvgRoundedRect(vg, x + (w - boxW) / 2, top, boxW, boxH, 8);
        nvgFillColor(vg, ui::clr::scrim());
        nvgFill(vg);
        nvgFillColor(vg, nvgRGB(255, 255, 255));
        for (size_t i = 0; i < lines.size(); i++) nvgText(vg, x + w / 2, top + 8 + lineH * i, lines[i].c_str(), nullptr);
    }
    if (!osd) return;

    // Top bar: title (one line, clipped so it never runs into the speed) + speed.
    NVGpaint top = nvgLinearGradient(vg, x, y, x, y + 110, nvgRGBA(0, 0, 0, 200), nvgRGBA(0, 0, 0, 0));
    nvgBeginPath(vg);
    nvgRect(vg, x, y, w, 110);
    nvgFillPaint(vg, top);
    nvgFill(vg);
    nvgFontFaceId(vg, font);
    nvgFontSize(vg, 24);
    nvgFillColor(vg, nvgRGB(255, 255, 255));
    nvgTextAlign(vg, NVG_ALIGN_LEFT | NVG_ALIGN_TOP);
    float titleW = w - 80 - kSpeedSlot - 24;
    if (title != shownTitleSrc || titleW != shownTitleWidth) {  // measured only when it changes
        shownTitleSrc = title;
        shownTitleWidth = titleW;
        shownTitle = ui::ellipsize(vg, ui::flat(title), titleW);
    }
    nvgText(vg, x + 40, y + 28, shownTitle.c_str(), nullptr);
    std::string sp = fmtSpeed(spd);
    nvgTextAlign(vg, NVG_ALIGN_RIGHT | NVG_ALIGN_TOP);
    nvgText(vg, x + w - 40, y + 28, sp.c_str(), nullptr);

    // Toast message: one line, clipped to the screen.
    if (!osdMessage.empty() && now < osdUntil) {
        nvgFontSize(vg, 24);
        nvgTextAlign(vg, NVG_ALIGN_CENTER | NVG_ALIGN_TOP);
        std::string msg = ui::ellipsize(vg, ui::flat(osdMessage), w - 160);
        float b[4];
        nvgTextBounds(vg, x + w / 2, y + 90, msg.c_str(), nullptr, b);
        nvgBeginPath(vg);
        nvgRoundedRect(vg, b[0] - 18, b[1] - 10, b[2] - b[0] + 36, b[3] - b[1] + 20, 8);
        nvgFillColor(vg, ui::clr::scrim());
        nvgFill(vg);
        nvgFillColor(vg, nvgRGB(255, 255, 255));
        nvgText(vg, x + w / 2, y + 90, msg.c_str(), nullptr);
    }

    // Bottom bar: progress, times, controls hint.
    float barTop = y + h - 140;
    NVGpaint bot = nvgLinearGradient(vg, x, barTop, x, y + h, nvgRGBA(0, 0, 0, 0), nvgRGBA(0, 0, 0, 220));
    nvgBeginPath(vg);
    nvgRect(vg, x, barTop, w, 140);
    nvgFillPaint(vg, bot);
    nvgFill(vg);

    float px = x + 40, pw = w - 80, py = y + h - 80;
    double shownPos = seekTarget >= 0 ? seekTarget : pos;
    float frac = dur > 0 ? (float)std::min(1.0, shownPos / dur) : 0;
    float cacheFrac = dur > 0 ? (float)std::min(1.0, (pos + cachedSecs) / dur) : 0;
    nvgBeginPath(vg);
    nvgRoundedRect(vg, px, py, pw, 6, 3);
    nvgFillColor(vg, nvgRGBA(255, 255, 255, 60));
    nvgFill(vg);
    nvgBeginPath(vg);
    nvgRoundedRect(vg, px, py, pw * cacheFrac, 6, 3);
    nvgFillColor(vg, nvgRGBA(255, 255, 255, 90));
    nvgFill(vg);
    nvgBeginPath(vg);
    nvgRoundedRect(vg, px, py, pw * frac, 6, 3);
    nvgFillColor(vg, nvgRGB(0, 190, 200));
    nvgFill(vg);
    nvgBeginPath(vg);
    nvgCircle(vg, px + pw * frac, py + 3, 9);
    nvgFillColor(vg, nvgRGB(255, 255, 255));
    nvgFill(vg);

    // Times: the position sits right-aligned in a slot sized for the widest value, so the
    // duration and the paused tag stay put while the digits change.
    nvgFontSize(vg, 20);
    nvgFillColor(vg, nvgRGB(230, 230, 230));
    bool longTime = dur >= 3600;
    float& slot = longTime ? timeSlotLong : timeSlotShort;
    if (slot < 0) {
        float bb[4];
        nvgTextBounds(vg, 0, 0, longTime ? "0:00:00" : "00:00", nullptr, bb);
        slot = bb[2] - bb[0] + 2;
    }
    nvgTextAlign(vg, NVG_ALIGN_RIGHT | NVG_ALIGN_TOP);
    nvgText(vg, px + slot, py + 18, fmtTime(shownPos).c_str(), nullptr);
    nvgTextAlign(vg, NVG_ALIGN_LEFT | NVG_ALIGN_TOP);
    float afterPos = px + slot;
    float adv = nvgText(vg, afterPos, py + 18, " / ", nullptr);
    float adv2 = nvgText(vg, adv, py + 18, fmtTime(dur).c_str(), nullptr);
    if (isPaused) adv2 = nvgText(vg, adv2 + 16, py + 18, "已暂停", nullptr);
    // Controls hint on the right, clipped when the window leaves too little room.
    nvgTextAlign(vg, NVG_ALIGN_RIGHT | NVG_ALIGN_TOP);
    nvgFillColor(vg, nvgRGBA(230, 230, 230, 200));
    float hintW = px + pw - adv2 - 32;
    static const char* kHint = "A 暂停  ←/→ ±10s  L/R ±90s  ZL/ZR 倍速  ↑/↓ 音量  X 比例  Y/− 下/上一集  B 返回";
    if (hintW > 120) nvgText(vg, px + pw, py + 18, ui::ellipsize(vg, kHint, hintW).c_str(), nullptr);
}
