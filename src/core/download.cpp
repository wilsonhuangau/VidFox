// Thin wrappers over the Rust core (rust/src/download.rs).
#include "core/download.hpp"

#include <nlohmann/json.hpp>

#include "core/rust.hpp"

namespace kz {

namespace {

DownloadTask fromJson(const nlohmann::json& j) {
    DownloadTask t;
    t.id = j.value("id", "");
    t.ruleName = j.value("rule", "");
    t.title = j.value("title", "");
    t.episodeName = j.value("episode", "");
    t.episodeUrl = j.value("url", "");
    t.state = (DownloadState)j.value("state", 0);
    t.error = j.value("error", "");
    t.segmentsDone = j.value("done", 0);
    t.segmentsTotal = j.value("total", 0);
    t.bytes = j.value("bytes", (uint64_t)0);
    t.speed = j.value("speed", (uint64_t)0);
    t.localFile = j.value("file", "");
    t.createdAt = j.value("created", 0LL);
    t.stateLabel = j.value("stateText", "");
    t.progressValue = j.value("progress", 0.0);
    return t;
}

nlohmann::json toJson(const DownloadTask& t) {
    return {{"id", t.id},       {"rule", t.ruleName},        {"title", t.title},
            {"episode", t.episodeName}, {"url", t.episodeUrl}, {"state", (int)t.state},
            {"error", t.error}, {"done", t.segmentsDone},    {"total", t.segmentsTotal},
            {"bytes", t.bytes}, {"file", t.localFile},       {"created", t.createdAt}};
}

}  // namespace

DownloadManager& DownloadManager::instance() {
    static DownloadManager m;
    return m;
}

void DownloadManager::start() { kz_dl_start(); }
void DownloadManager::stop() { kz_dl_stop(); }

bool DownloadManager::enqueue(const Rule& rule, const std::string& title, const std::string& episodeName,
                              const std::string& episodeUrl) {
    return kz_dl_enqueue(rule.name.c_str(), title.c_str(), episodeName.c_str(), episodeUrl.c_str());
}

void DownloadManager::pause(const std::string& id) { kz_dl_pause(id.c_str()); }
void DownloadManager::resume(const std::string& id) { kz_dl_resume(id.c_str()); }
void DownloadManager::remove(const std::string& id) { kz_dl_remove(id.c_str()); }

std::vector<DownloadTask> DownloadManager::tasks() {
    std::vector<DownloadTask> out;
    auto arr = nlohmann::json::parse(take(kz_dl_tasks()), nullptr, false);
    if (arr.is_array())
        for (auto& j : arr) out.push_back(fromJson(j));
    return out;
}

std::string DownloadManager::localFileFor(const std::string& ruleName, const std::string& episodeUrl) {
    return take(kz_dl_local_file_for(ruleName.c_str(), episodeUrl.c_str()));
}

std::string DownloadManager::makeId(const std::string& ruleName, const std::string& episodeUrl) {
    return take(kz_dl_make_id(ruleName.c_str(), episodeUrl.c_str()));
}

std::string DownloadManager::taskDir(const DownloadTask& t) const {
    return take(kz_dl_task_dir(toJson(t).dump().c_str()));
}

bool DownloadManager::downloadSource(DownloadTask& task, const VideoSource& src, std::string* err) {
    nlohmann::json s = {{"url", src.url}, {"referer", src.referer}, {"userAgent", src.userAgent}, {"hls", src.hls}};
    auto r = nlohmann::json::parse(take(kz_dl_download_source(toJson(task).dump().c_str(), s.dump().c_str())),
                                   nullptr, false);
    if (!r.is_object()) return false;
    task = fromJson(r["task"]);
    if (err) *err = r.value("error", "");
    return r.value("ok", false);
}

}  // namespace kz
