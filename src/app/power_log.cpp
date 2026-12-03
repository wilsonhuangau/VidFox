// Battery power logging (Switch only; a no-op elsewhere). Shared by VidFox, NiuTV and Comicat:
// keep the copies the same.
//
// Every 5 s it reads the MAX17050 fuel gauge over I2C (average current and average cell voltage,
// the same registers Status Monitor reads). Once a minute it logs the average battery power, the
// charge level and its rate of change, and how many frames the UI drew per second, tagged with
// what the app was mostly doing ("playing", "menu", ...). Negative current means discharging.
// If the gauge cannot be opened, only the charge level is logged.
#include "app/power_log.hpp"

#include <borealis.hpp>

#ifdef __SWITCH__
#include <switch.h>

#include <map>

namespace {

constexpr int kSampleMs = 5000;
constexpr int kSamplesPerLog = 12;   // one line a minute
constexpr double kSenseMilliOhm = 5;  // Switch fuel gauge sense resistor

I2cSession gauge;
bool gaugeOk = false;

bool readReg(u8 reg, u16* out) {
    struct {
        u8 reg;
    } __attribute__((packed)) cmd{reg};
    struct {
        u16 val;
    } __attribute__((packed)) rec{};
    if (R_FAILED(i2csessionSendAuto(&gauge, &cmd, sizeof cmd, I2cTransactionOption_All))) return false;
    if (R_FAILED(i2csessionReceiveAuto(&gauge, &rec, sizeof rec, I2cTransactionOption_All))) return false;
    *out = rec.val;
    return true;
}

// Battery power in mW (negative: discharging), from the gauge's averaged registers.
bool readPower(double* mw, double* ma, double* volts) {
    u16 cur = 0, volt = 0;
    if (!gaugeOk || !readReg(0x0B /* AvgCurrent */, &cur) || !readReg(0x19 /* AvgVCELL */, &volt)) return false;
    *ma = (s16)cur * 1.5625 / kSenseMilliOhm;
    *volts = volt * 0.078125 / 1000.0;
    *mw = *ma * *volts;
    return true;
}

struct Window {
    double sumMw = 0, minMw = 0, maxMw = 0;
    int n = 0, samples = 0;
    std::map<std::string, int> states;
};

std::function<std::string()> stateFn;
Window win;
double lastPct = -1;
uint64_t lastFrames = 0;
brls::Time lastLogAt = 0;

void sample() {
    double mw, ma, v;
    if (readPower(&mw, &ma, &v)) {
        if (win.n == 0 || mw < win.minMw) win.minMw = mw;
        if (win.n == 0 || mw > win.maxMw) win.maxMw = mw;
        win.sumMw += mw;
        win.n++;
    }
    win.samples++;
    if (stateFn) win.states[stateFn()]++;
    if (win.samples < kSamplesPerLog) return;

    std::string state = "?";
    int best = -1;
    for (auto& kv : win.states)
        if (kv.second > best) best = kv.second, state = kv.first;
    double pct = -1;
    psmGetRawBatteryChargePercentage(&pct);
    PsmChargerType charger = PsmChargerType_Unconnected;
    psmGetChargerType(&charger);
    brls::Time now = brls::getCPUTimeUsec();
    double secs = lastLogAt ? (now - lastLogAt) / 1e6 : kSampleMs * kSamplesPerLog / 1000.0;
    uint64_t frames = brls::Application::getRenderedFrames();
    double fps = (frames - lastFrames) / secs;
    double pctPerHour = lastPct >= 0 ? (pct - lastPct) * 3600.0 / secs : 0;

    char power[96];
    if (win.n)
        snprintf(power, sizeof power, "%.0f mW (%.0f..%.0f)", win.sumMw / win.n, win.minMw, win.maxMw);
    else
        snprintf(power, sizeof power, "n/a");
    brls::Logger::info("power[{}]: battery {}, charge {:.2f}% ({:+.1f}%/h){}, UI {:.1f} fps", state, power, pct,
                       pctPerHour, charger != PsmChargerType_Unconnected ? ", charging" : "", fps);
    lastPct = pct;
    lastFrames = frames;
    lastLogAt = now;
    win = Window();
}

}  // namespace

void powerLogStart(std::function<std::string()> state) {
    stateFn = std::move(state);
    psmInitialize();
    Result rc = i2cInitialize();
    if (R_SUCCEEDED(rc)) rc = i2cOpenSession(&gauge, I2cDevice_Max17050);
    gaugeOk = R_SUCCEEDED(rc);
    if (!gaugeOk) brls::Logger::warning("power: fuel gauge unavailable (0x{:x}), logging charge only", rc);
    double mw, ma, v;
    if (readPower(&mw, &ma, &v)) brls::Logger::info("power: start {:.0f} mA at {:.3f} V = {:.0f} mW", ma, v, mw);
    lastFrames = brls::Application::getRenderedFrames();
    lastLogAt = brls::getCPUTimeUsec();
    psmGetRawBatteryChargePercentage(&lastPct);
    auto* timer = new brls::RepeatingTimer();  // lives as long as the app
    timer->setPeriod(kSampleMs);
    timer->setCallback(sample);
    timer->start();
}

#else
void powerLogStart(std::function<std::string()>) {}
#endif
