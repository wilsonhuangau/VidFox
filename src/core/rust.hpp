#pragma once

// C ABI of the Rust core (rust/src/ffi.rs). Returned char* / byte buffers are malloc'd and
// released with kz_free; the helpers below take ownership into std::string.

#include <cstddef>
#include <cstdint>
#include <string>

extern "C" {
void kz_free(void* p);

char* kz_data_root();
uint8_t* kz_read_file(const char* path, size_t* len);
bool kz_write_file(const char* path, const uint8_t* data, size_t len);
int kz_make_dirs(const char* path);
bool kz_file_exists(const char* path);
int64_t kz_file_size(const char* path);
bool kz_remove_tree(const char* path);
char* kz_sanitize_file_name(const char* s);

struct KzHttpResponse {
    int64_t status;
    uint8_t* body;
    size_t body_len;
    char* effective_url;
    char* error;
};
void kz_http_global_init();
void kz_http_fetch(const char* req, const uint8_t* body, size_t bodyLen, KzHttpResponse* out);
char* kz_url_encode_component(const char* s);
char* kz_url_decode(const char* s);
char* kz_url_resolve(const char* base, const char* rel);
char* kz_url_origin(const char* s);
char* kz_url_query_param(const char* url, const char* key);

void kz_rules_load(const char* bundled, const char* user);
char* kz_rules_all();
char* kz_rules_enabled();
int kz_rules_playable_rank(const char* name);
bool kz_rules_is_enabled(const char* name);
void kz_rules_set_enabled(const char* name, bool on);
char* kz_rules_repo(void);
int kz_rules_update(const char* url, char** err);
int kz_rules_update_all(const char* url, char** err);

char* kz_engine_search(const char* rule, const char* keyword);
char* kz_engine_chapters(const char* rule, const char* detailUrl);
char* kz_engine_resolve(const char* rule, const char* episodeUrl);
char* kz_engine_extract_player_url(const char* html);
char* kz_engine_find_media_url(const char* text);
bool kz_engine_looks_like_media(const char* url);

void kz_dl_start();
void kz_dl_stop();
void kz_dl_set_playback(bool on);
bool kz_http_shutdown(uint32_t timeout_ms);  // quitting: abort transfers, wait until none runs
bool kz_dl_enqueue(const char* rule, const char* title, const char* episode, const char* url);
void kz_dl_pause(const char* id);
void kz_dl_resume(const char* id);
void kz_dl_remove(const char* id);
int kz_dl_batch(const char* title, const char* op);
char* kz_dl_tasks();
char* kz_dl_local_file_for(const char* rule, const char* url);
char* kz_dl_make_id(const char* rule, const char* url);
char* kz_dl_task_dir(const char* task);
char* kz_dl_download_source(const char* task, const char* source);

void kz_history_load();
void kz_history_record(const char* entry);
double kz_history_position_for(const char* url);
char* kz_history_entries();
void kz_history_remove(const char* rule, const char* detail);
void kz_history_clear();

void kz_fav_load();
char* kz_fav_key(int64_t bgm, const char* name, const char* rule, const char* detail);
bool kz_fav_contains(const char* key);
bool kz_fav_toggle(const char* fav);
void kz_fav_remove(const char* key);
char* kz_fav_list();
char* kz_fav_updates();

void kz_anime_load();
char* kz_anime_get(const char* name);
void kz_anime_remember_info(const char* name, int64_t bgm, const char* cover);
void kz_anime_remember_source(const char* name, const char* rule, const char* detail, const char* title);
void kz_anime_remember_road(const char* name, int road);

// Modes: 0 动漫, 1 电影, 2 电视剧 (rules, search, page and stores follow the current one).
int kz_media_get(void);
void kz_media_set(int media);
char* kz_douban_lists(void);
char* kz_douban_hot(int list, int64_t offset, char** err);
char* kz_vod_sites(void);
char* kz_vod_subscription(void);
int kz_vod_subscribe(const char* url, char** err);
int kz_vod_reset(void);
int kz_vod_reload_sources(void);
char* kz_bgm_subject(int64_t id, const char* name);
char* kz_bgm_trending(int64_t offset, char** err);
char* kz_bgm_calendar(char** err);
uint8_t* kz_bgm_image(const char* url, size_t* len);

// UI state machines (rust/src/search.rs, page.rs, player.rs).
void kz_set_low_resource(bool on);
uint64_t kz_search_create();
void kz_search_free(uint64_t id);
void kz_search_start(uint64_t id, const char* keyword);
void kz_search_cancel(uint64_t id);
uint64_t kz_search_version(uint64_t id);
char* kz_search_state(uint64_t id, size_t from);

uint64_t kz_page_open(const char* name, int64_t bgm, const char* cover, const char* rule, const char* url,
                      const char* title);
void kz_page_free(uint64_t id);
char* kz_page_poll(uint64_t id, uint64_t version, uint64_t roadsVersion);
void kz_page_search(uint64_t id, const char* keyword);
void kz_page_pick(uint64_t id, size_t source, int item);
void kz_page_set_road(uint64_t id, size_t road);
char* kz_page_play_continue(uint64_t id);
char* kz_page_playlist(uint64_t id, size_t road, size_t index);
char* kz_page_download(uint64_t id, size_t index);
int kz_page_download_all(uint64_t id);
int kz_page_download_from(uint64_t id, size_t index);
int kz_settings_download_workers(void);
bool kz_check_start(void);
char* kz_check_status(void);
void kz_check_cancel(void);
int64_t kz_rules_speed(const char* name);
char* kz_rules_lines(const char* name);  // {checked:[{name,ok,detail}], blocked:[name]}
void kz_rules_set_line_blocked(const char* name, const char* line, bool blocked);
char* kz_rules_blacklist(void);                     // [{name, reason}] of the current mode
int kz_rules_blacklist_remove(const char* name);   // "" = clear all; returns how many went
void kz_settings_set_download_workers(int n);
bool kz_settings_skip_ads(void);
char* kz_debug_ads(const char* url, const char* referer);
void kz_settings_set_skip_ads(bool on);
bool kz_settings_fast_scale(void);  // cheap video scaling (saves power)
void kz_settings_set_fast_scale(bool on);
bool kz_settings_rule_all(void);  // update rules from every file in the repo, not just index.json
void kz_settings_set_rule_all(bool on);
bool kz_page_toggle_favorite(uint64_t id);
char* kz_page_episode_status(uint64_t id);
char* kz_page_downloads(uint64_t id);
int kz_page_downloads_batch(uint64_t id, const char* op);
char* kz_page_alt_sources(uint64_t id, const char* task);
void kz_page_redownload(uint64_t id, const char* task, size_t source);

uint64_t kz_player_create(const char* request);
void kz_player_free(uint64_t id);
int kz_player_index(uint64_t id);
char* kz_player_play(uint64_t id, size_t index, double pos, double dur);
char* kz_player_poll(uint64_t id);
char* kz_player_step(uint64_t id, int dir, double pos, double dur);
char* kz_player_ended(uint64_t id, double pos, double dur);
void kz_player_save(uint64_t id, double pos, double dur);
char* kz_offline_playlist(const char* taskId, bool sameRule);
void kz_dl_toggle(const char* id);
}

namespace kz {

// Takes a Rust-owned C string.
inline std::string take(char* p) {
    if (!p) return {};
    std::string s(p);
    kz_free(p);
    return s;
}

// Takes a Rust-owned byte buffer.
inline std::string takeBytes(uint8_t* p, size_t len) {
    if (!p) return {};
    std::string s(reinterpret_cast<const char*>(p), len);
    kz_free(p);
    return s;
}

}  // namespace kz
