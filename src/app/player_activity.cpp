#include <nlohmann/json.hpp>

#include "app/activities.hpp"
#include "app/video_view.hpp"
#include "core/rust.hpp"

using namespace brls;

void openPlayer(const std::string& request) {
    if (request.empty() || request == "null") return;
    Application::pushActivity(new PlayerActivity(request));
}

PlayerActivity::PlayerActivity(const std::string& request) : id(kz_player_create(request.c_str())) {}

PlayerActivity::~PlayerActivity() {
    saver.stop();
    poller.stop();
    kz_player_free(id);
}

View* PlayerActivity::createContentView() {
    video = new VideoView();
    video->setDimensions(View::AUTO, View::AUTO);
    return video;
}

void PlayerActivity::apply(char* command) {
    if (!command) return;
    auto j = nlohmann::json::parse(kz::take(command), nullptr, false);
    if (!j.is_object() || !video) return;
    if (j.contains("title")) video->setTitle(j.value("title", ""));
    if (j.contains("status")) video->setStatus(j.value("status", ""));
    if (j.value("stop", false)) video->stopPlayback();
    if (j.contains("load")) {
        auto& l = j["load"];
        kz::VideoSource src;
        src.url = l.value("url", "");
        src.hls = l.value("hls", false);
        src.referer = l.value("referer", "");
        src.userAgent = l.value("userAgent", "");
        video->load(src, l.value("start", 0.0), l.value("fallback", ""));
    }
    if (j.contains("osd")) video->showOsd(j.value("osd", ""));
}

void PlayerActivity::onContentAvailable() {
    VideoView* v = video;
    auto step = [this](int dir) { apply(kz_player_step(id, dir, video->position(), video->duration())); };
    // Gamepad mapping. Navigation buttons are taken over so focus never leaves the video.
    v->registerAction("暂停/播放", BUTTON_A, [v](View*) { v->togglePause(); return true; });
    v->registerAction("返回", BUTTON_B, [this](View*) { close(); return true; }, false, false, SOUND_BACK);
    v->registerAction("快退", BUTTON_NAV_LEFT, [v](View*) { v->seekRelative(-10); return true; }, true, true);
    v->registerAction("快进", BUTTON_NAV_RIGHT, [v](View*) { v->seekRelative(10); return true; }, true, true);
    v->registerAction("后退 90 秒", BUTTON_LB, [v](View*) { v->seekRelative(-90); return true; }, true, true);
    v->registerAction("前进 90 秒（跳 OP）", BUTTON_RB, [v](View*) { v->seekRelative(90); return true; }, true, true);
    v->registerAction("减速", BUTTON_LT, [v](View*) { v->stepSpeed(-1); return true; }, true);
    v->registerAction("加速", BUTTON_RT, [v](View*) { v->stepSpeed(1); return true; }, true);
    v->registerAction("画面比例", BUTTON_X, [v](View*) { v->cycleAspect(); return true; }, true);
    v->registerAction("下一集", BUTTON_Y, [step](View*) { step(1); return true; }, true);
    v->registerAction("上一集", BUTTON_BACK, [step](View*) { step(-1); return true; }, true);
    v->registerAction("恢复 1 倍速", BUTTON_START, [v](View*) { v->setSpeed(1.0); return true; }, true);
    v->registerAction("音量+", BUTTON_NAV_UP, [v](View*) { v->changeVolume(10); return true; }, true, true);
    v->registerAction("音量-", BUTTON_NAV_DOWN, [v](View*) { v->changeVolume(-10); return true; }, true, true);
    v->registerAction("左摇杆按下", BUTTON_LSB, [v](View*) { v->seekRelative(-5); return true; }, true);
    v->registerAction("右摇杆按下", BUTTON_RSB, [v](View*) { v->seekRelative(5); return true; }, true);

#if !defined(__SWITCH__) && !defined(__PSV__)
    // Desktop keyboard shortcuts (borealis only maps arrows / Enter / Esc to the gamepad).
    v->registerAction(BrlsKeyCombination(BRLS_KBD_KEY_SPACE), [v](View*) { v->togglePause(); return true; });
    v->registerAction(BrlsKeyCombination(BRLS_KBD_KEY_LEFT_BRACKET), [v](View*) { v->stepSpeed(-1); return true; });
    v->registerAction(BrlsKeyCombination(BRLS_KBD_KEY_RIGHT_BRACKET), [v](View*) { v->stepSpeed(1); return true; });
    v->registerAction(BrlsKeyCombination(BRLS_KBD_KEY_0), [v](View*) { v->setSpeed(1.0); return true; });
    v->registerAction(BrlsKeyCombination(BRLS_KBD_KEY_Q), [v](View*) { v->seekRelative(-90); return true; }, true);
    v->registerAction(BrlsKeyCombination(BRLS_KBD_KEY_E), [v](View*) { v->seekRelative(90); return true; }, true);
    v->registerAction(BrlsKeyCombination(BRLS_KBD_KEY_R), [v](View*) { v->cycleAspect(); return true; });
    v->registerAction(BrlsKeyCombination(BRLS_KBD_KEY_N), [step](View*) { step(1); return true; });
    v->registerAction(BrlsKeyCombination(BRLS_KBD_KEY_P), [step](View*) { step(-1); return true; });
#endif

    v->onEnded = [this] { apply(kz_player_ended(id, video->position(), video->duration())); };

    saver.setPeriod(10000);
    saver.setCallback([this] { kz_player_save(id, video->position(), video->duration()); });
    saver.start();
    // A resolved playback URL arrives through the core; check for it a few times a second.
    poller.setPeriod(200);
    poller.setCallback([this] { apply(kz_player_poll(id)); });
    poller.start();

    Application::giveFocus(v);
    apply(kz_player_play(id, (size_t)kz_player_index(id), 0, 0));
}

void PlayerActivity::close() {
    kz_player_save(id, video->position(), video->duration());
    saver.stop();
    poller.stop();
    video->stopPlayback();
    Application::popActivity(TransitionAnimation::FADE);
}
