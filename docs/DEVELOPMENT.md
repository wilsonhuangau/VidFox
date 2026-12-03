# VidFox — development notes

> 面向开发者的技术文档（英文）。用户说明见 [README](../README.md)。

A Nintendo Switch homebrew (.nro) port of [Kazumi](https://github.com/Predidit/Kazumi), the
rule-based anime streaming app. Kazumi is Flutter, which does not run on the Switch, so this is a
C++17 rewrite on [borealis](https://github.com/xfangfang/borealis) (UI) + libmpv (playback) +
libcurl + libxml2 (rules). It reads Kazumi-format rules. **No rules or 采集站 ship with the
app**: rules are downloaded from a rule repository (default: Kazumi's official KazumiRules, as in
Kazumi; `rule::DEFAULT_REPO`). The user can enter another one (设置 → 规则 → 规则仓库地址: a folder with
`index.json` + `<name>.json`, or a GitHub repository URL, see `rule::repo_base`). 采集站 come
only from the user's subscription. Keep it that way: do not bundle rules, and do not add 采集站,
source names or site URLs to the code, tests or docs.

## Modes: 动漫 / 电影 / 电视剧

ZL / ZR on the home screen switch between three modes (the title bar shows which one; the choice
is remembered). 动漫 is the original Kazumi port below. 电影 and 电视剧 have the same tabs and
pages (推荐, 搜索, 收藏, 历史, 下载, 设置; no 每日放送) with different sources:

- Sources: 采集站, the MacCMS JSON APIs (`…/api.php/provide/vod`) that LibreTV, MoonTV / LunaTV
  and TVBox (type 1 sites) use (`rust/src/vod.rs`). Search is `?ac=videolist&wd=` (up to 3
  pages, until the exact title turns up), the detail `?ac=videolist&ids=`; `vod_play_from` /
  `vod_play_url` (`$$$` between lines, `#` between episodes, `name$url`) give the lines, and
  only lines with direct m3u8 / mp4 URLs are kept, so nothing has to be resolved. Results are
  sorted into 电影 / 电视剧 by the site's category tree (`?ac=list`, top-level parent: 电影片,
  连续剧, 综艺…); short dramas (短剧 and its subcategories such as 现代都市), commentary clips,
  sports and adult categories are dropped, as are titles that do not contain the keyword (some
  sites ignore it). Movies and series share one set of sites.
- Subscription (设置 tab): a URL to a LibreTV / MoonTV `config.json` (`api_site`), a TVBox
  config (`sites`, type 1 only), a plain `[{name, api}]`, or their Base58 / Base64 encoding;
  saved as `vod_sites.json` in the data folder (a file put there by hand works too). There is
  no built-in list; 清除订阅 empties it. Every `.txt` file in the app's `rules` folder (any name)
  is also parsed as a config (whole file first, then one config per line) and merged into the site
  list, deduped by API; the app's own text files (logs, saved URLs) are skipped. 读取本地 TXT 源
  re-reads them without a network fetch; 清除订阅 keeps the file sources.
- 推荐 and the info on the detail page come from Douban (`rust/src/douban.rs`):
  `m.douban.com/rexxar/api/v2/subject/recent_hot/{movie|tv}` lists (热门 / 最新 / 高分 / 冷门佳片 /
  华语 / 欧美 / 韩国 / 日本; 综合 / 国产剧 / 欧美剧 / 日剧 / 韩剧 / 动画 / 纪录片 / 综艺), `…/movie/{id}`
  for the detail (answers for series too), `movie.douban.com/j/subject_suggest` to find a title
  by name. Both need a `Referer: https://movie.douban.com/`, as do the doubanio.com covers.
- The detail page picks a source automatically like the anime page, but only an exact title
  before every site has answered, and by title match before speed.
- Favourites, history, downloads and the per-title record carry the mode (`media`: 0/1/2) and
  each mode lists its own; the 规则 check tests 采集站 with well-known films / series.
- Ad skipping and download ad removal work the same (采集站 m3u8s often carry spliced ads).
- `KAZUMI_MEDIA=1|2 kazumi_cli resources/rules probe|page <name>` runs the CLI in a mode.
  Live check 2026-11-29: 流浪地球 played from 14/15 sites; 繁花, 庆余年, 狂飙, 让子弹飞, 流浪地球2
  each opened the exact title on the detail page and resolved episode 1.

## What works (动漫)

- 番剧页 (like Kazumi's info page): cover, Bangumi score / rank / air date / tags / summary,
  then three horizontal tabs (moving onto a tab, or ZL / ZR, switches; each shows a count):
  剧集 is the chosen source's episode grid (A play, X download, Y download all, line switcher);
  播放源 lists every enabled source as it answers the parallel search (A use it, which jumps back
  to 剧集; X pick another result); 下载 is this anime's downloads (A offline play, batch menu).
  The chosen source and line are remembered per anime
  (`anime.json`). Every list below opens this page.
  播放源 lists only sources known to play. A search result does not mean the source plays, so
  each source that answers is checked in the background, 3 at a time (1 in low-resource mode),
  paused while a video plays (`page.rs` `Check`): for its best result and one other matching
  result, the episode list, episode 1 resolved and the first 512 KB downloaded
  (`download::probe_quick`), on up to 3 lines. A source is listed once it passes (rows are
  append-only, `shown`; the UI's row index maps through it), with "✓ 可播放 1.2 MB/s" and the
  result that played as its pick; the others go in the "不显示" note with the reason. Auto choice
  only takes passed sources and opens the line that played. A remembered source (not picked on
  this page) that fails its check is replaced. The checked episode list is reused when picked.
- 推荐: Bangumi trending (`next.bgm.tv/p1/trending/subjects`) as a cover grid, with paging.
- 搜索: parallel search over every enabled rule, results grouped by source.
- 每日放送: Bangumi calendar, today first.
- 收藏: favourite a Bangumi title (X on a card / calendar row) or a specific source page
  (top row of the episode list). Stored in `favorites.json`.
  更新 mark: at start every favourite's episode list is fetched again (`offline::keep_now`), and
  the anime page records it too (`episodes.json`, per `media:name`). A favourite with watch
  history gets a red "N 集未看" pill on its cover in 收藏 and 历史: the episodes after the one last
  watched. Opening the page does not clear it; watching the newest episode does.
- 历史: watch history as poster cards (source badge, episode and position, progress bar on the cover) with resume position; "继续观看" on the episode list.
- 下载: offline download of HLS (every segment, AES key and init map saved, playlist rewritten
  to local paths) and MP4. Pause / resume / delete, survives restarts, played back offline.
  `player::offline_playlist` marks its `PlayRequest.offline`; `player::play` never falls back to
  an online resolve for those. Missing files report "下载文件不存在" instead of silently trying
  the dead source. Saved `file` paths can be stale (102 of 133 still pointed at
  `sdmc:/switch/KazumiNX/downloads/…` after the rename): `download::load` rebases paths outside the
  current data folder onto `task_dir`, and every lookup (`local_file_for`, `find_done_episode`
  used by 继续观看, `first_done_of`, `repair_local_file`) goes through `playable_at`, which falls
  back to `video.ts` / `video.mp4` in the task folder and saves the repaired path.
- 规则: enable / disable sources, update rules from GitHub. 检测并测速 (`check.rs`) searches test
  titles in tiers: fixed long-running titles, this season's 3 most watched (Bangumi calendar),
  words common in titles (第二季 / 少女 / 世界 / 物语; any result will do), for 采集站 the latest
  updates (`vod::latest`, no keyword), then a second round with the titles other sources played.
  A search error after earlier searches worked (rate limit) stops searching instead of failing.
  Result pages that are parked / for-sale domains, maintenance notices, browser checks or
  JS-only stubs are reported as such (`engine::dead_page`), not as "no results". Only "fail"
  disables a source; "unknown" (nothing found at all, usually a stale search rule) keeps its
  state and last speed.
- `下载全部规则（含已弃用）` toggle (规则 tab): a normal update only fetches the names in
  `index.json`; upstream KazumiRules marks dead rules `deprecated` and leaves them out of it (68
  of 86 files; only 11 active as of 2026-12-03). With the toggle on, `rule::update_from_repo_all`
  lists the repository through `https://api.github.com/repos/<owner>/<repo>/contents` and
  downloads every `.json` (including deprecated ones), restoring the old ~70 sources. GitHub only
  (raw hosts have no directory listing); the unauthenticated API allows 60 requests/hour. Many
  restored rules are dead, so re-run 检测并测速 afterwards.
  失效源黑名单 (`rule_blacklist.json`, `rule::blacklist_*`): a check puts sources whose site is gone
  on it (`check::site_gone`: domain does not resolve, parked / for-sale page, search page 404 /
  410; not refused connections, timeouts, TLS resets, 403 / 429 or browser checks, which can be
  one country blocked or rate limiting). Later checks skip them. The 规则 tab lists the entries;
  A clears all or removes one. An entry stops applying when the rule's version or search URL
  changes (an update from GitHub).
- 跳过广告 (on by default, toggle in the 规则 tab): ads spliced into HLS episodes are left out of
  playback (a filtered playlist is written to `cache/play.m3u8` and played instead; the OSD shows
  "已跳过 N 段广告") and out of downloads. See `rust/src/adskip.rs`: a short block (≤150 s,
  between `#EXT-X-DISCONTINUITY` tags, or from another folder) is an ad when its URLs differ
  (host / folder / file-name pattern, ad-like path, or the same segments repeated in the list)
  or its first segment's start (fetched, max 384 KB) differs from the episode in resolution,
  frame rate, audio sample rate, H.264/HEVC profile/level or PID layout. Bitrate is not used
  (OPs run at 4x a quiet scene). Never more than 30% of an episode, never episodes under 4 min.
  Checked in Nov 2026 against ffprobe on real episodes: some sources repeat one ~17 s ad
  3–6 times; some CDNs insert 30 fps / 44.1 kHz ads at fixed segments.
  `kazumi_cli <rules> ads <m3u8> [referer]` prints what it finds.
  Only new downloads are filtered: episodes downloaded before this or with the switch off keep
  their ads (delete and download them again to drop them).
- Player: gamepad controls, speed 0.5–3x, seek, volume, aspect, next / previous episode,
  auto-next, resume.

## Limits (no WebView on Switch)

Kazumi finds the video URL by loading the episode page in a WebView and sniffing requests.
Homebrew has no such WebView, so VidFox extracts the URL statically: MacCMS `player_*` config
(all `encrypt` modes), media URLs in the page, iframe `url=` parameters and iframe documents,
plus simple `location.replace` anti-bot redirects. Sources that need captchas or JavaScript to
build the URL are reported with the reason in the search screen. API-mode rules are listed but
not supported yet. Some video CDNs also block by region.

## Interface

- The home screen is a tab frame (a 300 px sidebar) over scrolling pages; posters are 156 px cards, five
  per row: cover (2:3), badge (已收藏 / source) and progress bar on the cover, a title clamped to two
  lines, and one dim line (score / year / episode). Lists use one-line rows (long text is cut with
  "…", and scrolls while the row is focused) or two-line rows (title + dim detail). Nothing that
  comes from a site or the network can grow past its box: titles, summaries, tags, error messages
  and file names are clamped to a width and a line count (`src/app/ui.hpp`: `ClampedLabel`,
  `ui::line`, `ui::para`, `ui::ItemRow`, `ui::StatePanel`; metrics and colours are constants there).
- Loading, empty and error states are panels with a message and, for network failures, a 重试 button.
- The title bar shows the app name and the mode switcher only. The version (and build time),
  project, upstream and licence are under 设置 → 关于.
- Long summaries open in a scrolling dialog (A on the summary).

## Gamepad

| Where | Button | Action |
|---|---|---|
| Home | ZL / ZR | switch 动漫 / 电影 / 电视剧 |
| 推荐 (电影 / 电视剧) | A on 豆瓣榜单 | pick the Douban list |
| Lists | A / B | open / back |
| Cards, calendar | X | favourite (历史: clear) |
| Anime page | A / X | sources: use / pick another result |
| | A / X / Y | episodes: play / download / download all |
| Downloads | A / X / Y | play / pause-resume / delete |
| Player | A | pause |
| | ← / → | ±10 s (hold to repeat) |
| | L / R | ±90 s |
| | ZL / ZR | speed down / up; + resets to 1x |
| | ↑ / ↓ | volume |
| | X | aspect ratio |
| | Y / − | next / previous episode |
| | B | back (progress saved) |

Desktop build keys: Enter=A, Esc=B, X, Y, A/D=L/R, Z/C=ZL/ZR, -/= = −/+; in the player also
Space, `[` `]`, Q/E, N/P, R, 0.

## Build

Switch (Docker, no local devkitPro needed). First, once, rebuild ffmpeg: devkitPro's portlibs
ffmpeg has no `https` or `crypto` protocol, so mpv could not open https or AES-HLS video.
The script builds the same ffmpeg 7.1 with devkitPro's patches plus those protocols into
`library/ffmpeg-switch/` (gitignored); CMake links it in place of the portlibs copy:

```bash
tools/build_curl_switch.sh
tools/build_ffmpeg_switch.sh
```

Both use mbedTLS for TLS, not the system ssl service: that service allows only about 8
connections per app, shared by curl and mpv, and past that every HTTPS request fails with
"SSL connect error". `build_curl_switch.sh` builds mbedTLS 3.6 (TLS 1.3) into
`library/mbedtls-switch/` and curl 8.11.1 on it into `library/curl-switch/`; run it first,
since ffmpeg links the same mbedTLS. devkitPro's switch-mbedtls is 2.28 (TLS 1.2 only), and
some hosts refuse TLS 1.2 now.

Its 2.28 headers are also in `portlibs/include`, which `switchvars.sh` puts in `CPPFLAGS`, ahead
of anything passed as `--extra-cflags`. Both scripts therefore put `-I library/mbedtls-switch/include`
at the front of `CPPFLAGS`. Until 2026-12-03 the ffmpeg script did not: `tls_mbedtls.c` was
compiled with 2.28 struct layouts (ssl_context 0x1d8, x509_crt 0x268) and linked with 3.6 (0x238,
0x2e8), corrupting the heap on every https connection; playback crashed in `tls_close` on seeks.
To check a build, compare the field offsets in `llvm-objdump --disassemble-symbols=tls_close
build-switch/VidFox.elf` (`ca_cert` must be at 0x990, `own_cert` at 0xc78) with the 3.6 sizes.

The core is a Rust crate (`rust/`), built for the Switch with nightly cargo and `-Zbuild-std`.
Once, build the image that adds that toolchain to devkitA64:

```bash
docker build -t nxzoo-build tools/docker
```

Then (the named volume caches crates between builds):

```bash
# TZ: the build time shown in 设置 → 关于 (版本) uses the Mac's local time.
docker run --rm -e TZ="$(date +%z | awk '{s=substr($0,1,1)=="+"?"-":"+"; printf "UTC%s%d:%s", s, substr($0,2,2), substr($0,4,2)}')" -v "$PWD":/src -v nxzoo-cargo:/opt/cargo/registry -w /src nxzoo-build bash -c 'cmake -B build-switch -DPLATFORM_SWITCH=ON -DUSE_DEKO3D=OFF -DCMAKE_BUILD_TYPE=Release && make -C build-switch -j8 VidFox.nro'
```

Output: `build-switch/VidFox.nro` → copy to `sdmc:/switch/VidFox/`. Run it in title
(application) mode, not the album applet: applet mode only gets 2 network sessions and little
memory. Data lives in `sdmc:/switch/VidFox/` (downloads, history, favourites, rules).

macOS desktop build for testing (needs `brew install mpv rust`):

```bash
tools/run_mac.sh
```

`tools/run_mac.sh` applies `patches/borealis-desktop-keys.patch` (keyboard stand-ins for X/Y/L/R/ZL/ZR)
to the borealis submodule. `patches/borealis-switch-sockets.patch` (16 BSD sessions, 1 MB TCP
receive windows for faster downloads) is already applied in `library/borealis`; reapply it with
`git -C library/borealis apply ../../patches/borealis-switch-sockets.patch` after updating borealis. `patches/borealis-focus-safety.patch` (Box::removeView forgets the removed child as the remembered focus target; without it, navigating back into a list that lost its last-focused row crashes) is also applied in the tree; re-apply it after updating borealis. `patches/borealis-pop-focus.patch` (popActivity moves focus out of the activity it closes when the focus-stack restore left it there; without it the focus pointed into the freed page and the next button press crashed in `handleAction`, seen 2026-12-01 after leaving a detail page) is applied the same way. `log.txt` from the previous run is kept as `log_prev.txt`; it is
line-buffered (borealis never flushes on the Switch, so a crash used to lose the last few KB).
`crash_last.txt` starts with an `app:` line naming the build, to symbolize against the right .elf.
`patches/borealis-integrity.patch` (apply after the others) makes borealis' hidden pointers safe:
a registry of live views/activities (`brls::Integrity`); `~View` clears every pointer to the view
(current focus, focus stack, deletion pool, the parent's last-focused child, TabFrame's active tab,
touch/mouse responders); the focus stack stays paired with the activity stack (null entries);
the deletion pool no longer double-deletes (its de-dup used `binary_search` on an unsorted deque)
or iterates while being modified; `handleAction` survives listeners that delete their own view or
add actions. `Integrity::frameCheck()` walks all of that state and logs `integrity: …` errors
(and repairs them) if anything still dangles; a healthy log has none. The walk costs 3-8 ms for
150-460 views on the Switch, so it runs twice a second (every frame in ABORT mode, i.e. the UI
tests), or at once when the focus points at a deleted view.

UI hidden-state tests (macOS build; `--uitest` also works on the Switch):

```
cp -R ~/.vidfox /tmp/kzhome   # the tests press buttons for real: use a throwaway data dir
cd build-mac && VIDFOX_HOME=/tmp/kzhome ./VidFox.app/Contents/MacOS/VidFox --uitest scenarios
VIDFOX_HOME=/tmp/kzhome ./VidFox.app/Contents/MacOS/VidFox --uitest monkey 11 2500
```

`scenarios` runs scripted cases from `src/app/uitest.cpp` (list rebuilt under a covering page,
focused row removed/cleared, push with no focus, dropdown callbacks rebuilding the list or
opening a dialog, `setContentView` with focus inside, double `freeView`, listeners deleting their
own view, push/pop storms). `monkey <seed> <steps>` presses random buttons over the real app.
Both print `UITEST RESULT PASS|FAIL` and exit 0/1. `--uitest-noscrub` turns the pointer clearing
off; the scenarios then report dangling pointers and crash, which shows the test catches the bug.
`VIDFOX_HOME` overrides the data folder; `-s <keyword>` starts a search.

Unit tests (offline: a local HTTP server stands in for the sites):

```bash
(cd rust && cargo test)
```

Core-only test driver (search → episodes → resolve for every rule, a download, `url <m3u8|mp4>`, `selftest <name>`, or `page <name>` for the live anime-page and player flow):

```bash
(cd rust && cargo build --release)
cmake -S tools/cli -B tools/cli/build && cmake --build tools/cli/build
tools/cli/build/kazumi_cli <your-rules-dir> probe 葬送的芙莉莲
```

## PS Vita build (experimental)

After wiliwili's PSV port: same code, `PLATFORM_PSV`, borealis' SDL2 + OpenGL ES 2 (PVR_PSP2) driver.

```sh
tools/build_psv.sh        # -> build-psv/VidFox.vpk (title id NXZO00001)
```

- Toolchain: wiliwili's prebuilt image `xfangfang/wiliwili_psv_builder:latest` (vitasdk, SDL2, PVR_PSP2, libmpv 0.36, FFmpeg, curl on mbedTLS, libwebp, libxml2). It is amd64 only; on Apple Silicon it runs under Rosetta (an occasional `internal compiler error: Segmentation fault` is Rosetta: just run it again). The Rust core is built first in the `nxzoo-build` image (`-Zbuild-std=core,alloc --target armv7-sony-vita-newlibeabihf`; the core only needs `core` + `alloc`), then linked in the vita image, which has no Rust.
- Packaging is shared: `psv/nxzoo_psv.cmake` and `psv/template.xml.in` come from `nx-zoo/shared` (`tools/sync-shared.sh`); the LiveArea images in `psv/sce_sys` from `nx-zoo/tools/psv_livearea.py`. The VPK carries `app0:resources` (app resources + borealis fonts) and `app0:module` (the PVR_PSP2 GLES driver borealis loads at start).
- Data: `ux0:data/VidFox` (log.txt, log_prev.txt as on the Switch).
- Memory: extended mode (`ATTRIBUTE2=12`), `_newlib_heap_size_user` 220 MiB and `sceLibcHeapSize` 24 MiB (the GLES driver allocates from the libc heap), set in `src/app/main.cpp`.
- Platform code is `#ifdef __PSV__`; desktop-only code is `#if !defined(__SWITCH__) && !defined(__PSV__)`. vitasdk's `dirent` has no `d_type` (use `SCE_S_ISDIR(e->d_stat.st_mode)`).
- Video: libmpv's OpenGL render API on GLES 2 (no VAOs / PBOs / `GL_RGBA8`; `nvglCreateImageFromHandleGLES2`), into the same FBO as on the Switch. `hwdec=vita-copy` (the Vita's H.264 decoder), wiliwili's `fbo-format=rgba8` and `video-latency-hacks=yes`. libmpv is 0.36 there: `loadfile <url> <flags> <options>` (no index argument). Expect 480p–720p H.264 to be the practical limit.
- Power: while a video plays, a timer calls `sceKernelPowerTick(SCE_KERNEL_POWER_TICK_DEFAULT)` every 3 s.
- Online update: the PSV build looks for a `VidFox.vpk` release asset, downloads it to `ux0:data/VidFox/` and asks the user to install it with VitaShell (a VPK cannot replace itself).

## Playback memory (Switch)

On the Switch, libmpv has no interop that would let OpenGL show nvtegra's hardware frames
directly, so `hwdec=auto` picks `nvtegra-copy`. Each frame is copied back to the CPU and uploaded
with `glTexSubImage2D`. Mesa's nvc0 driver makes a staging buffer of ~1.6 MB for every upload
(`nvc0_miptree_transfer_map`, still with a PBO bound), and its GPU buffers come out of the same
malloc heap as everything else. Mixed with small allocations, that churn fragmented the heap
until one episode filled all 3 GiB while ~400 MiB was in use. mpv then failed to allocate
frames and crashed inside Mesa (2026-11-29).

What keeps it bounded now:
- `src/app/heap_pool.cpp`: the link wraps `memalign` / `aligned_alloc` / `free` / `realloc`;
  aligned blocks of 256 KiB or more (Mesa, libdrm_nouveau, FFmpeg nvtegra) come from a pool of a
  quarter of the process memory (~800 MiB in title mode), so the staging buffers reuse their own space. Anything that does not fit goes to the heap.
- `opengl-pbo=yes` (mpv 0.39 does not know `gl-pbo`; rejected mpv options are logged).
- One mpv per episode (`VideoView::releaseMpv()`), freed on stop too.
- While a video plays, downloads use at most 2 connections and idle tidying waits.
- If mpv reports a frame allocation failure, playback stops with a message instead of crashing.

`log.txt` gets a `mem[...]` and a `gpupool:` line every minute of playback. Healthy: "heap grown
to" stays flat (about 500-550 MiB) and "sent to the heap" stays 0. libnx claims all process
memory as heap at start, so only malloc's figures mean anything. To find who grows the heap
again: wrap `_sbrk_r` (`-Wl,--wrap=_sbrk_r`), record the frame-pointer chain of each growth and
symbolize the offsets against `build-switch/VidFox.elf`. Extra mpv options can be tried
without a rebuild in `sdmc:/switch/VidFox/mpv.conf`.

## Layout

- `rust/` – the core, in Rust: HTTP (libcurl), rules + XPath engine (libxml2), 采集站 (`vod.rs`)
  and Douban (`douban.rs`) for the 电影 / 电视剧 modes, URL helpers,
  downloader, history / favourites / anime records, Bangumi data and cover cache, and the UI
  state machines: the search session (`search.rs`), the anime page with automatic source
  choice and checking (`page.rs`) and the player playlist (`player.rs`), run on Rust worker
  pools (`pool.rs`). The C++ views poll a JSON snapshot and send commands. It is
  `no_std` + `alloc` (the Switch target has no Rust std), exports a C ABI (`rust/src/ffi.rs`),
  and gets threads, locks, files and the clock from `src/host/host.cpp`.
- `src/core/` – thin C++ wrappers that keep the `kz::` API for the UI on top of that C ABI,
  plus the UI thread pool (`threads.cpp`).
- `src/app/` – borealis UI: tabs, search, episode list, mpv `VideoView` and player.
  `heap_pool.cpp` gives large aligned (GPU) allocations their own pool (see Playback memory).
- `library/borealis` – submodule (xfangfang/borealis).

Bundled font: Noto Sans SC Regular (`resources/font/font.ttf`, static instance cut from Google
Fonts' variable font, SIL OFL, see `resources/font/OFL-NotoSansSC.txt`). The Switch's shared
Chinese font misses some characters; borealis loads `romfs:/font/font.ttf` instead when present.

License: GPL-3.0, same as Kazumi.

## Power (Switch)

- `patches/borealis-idle-render.patch` (applied in the tree; re-apply after updating borealis):
  with `Application::setIdleRendering(true)` the main loop draws only when something may have
  changed (input in the last second, a running animation, `Application::requestFrame()`, a
  `brls::sync` task) and at least every 250 ms; otherwise it polls input and sleeps instead of
  redrawing the same picture at 60 fps. Views that move on their own must call
  `Application::requestFrame()` while they do (the video view does on every new mpv frame).
- `src/app/power_log.cpp` (same file in VidFox, NiuTV and Comicat): once a minute a
  `power[state]:` line in the log with battery power from the MAX17050 fuel gauge (mW,
  negative = discharging), charge level and its rate, and UI frames drawn per second.
- Wake state: while a video plays, no dimming or auto-sleep (`appletSetMediaPlaybackState`);
  while only a download runs, no auto-sleep (`appletSetAutoSleepDisabled`) but the screen may dim.

## NX Zoo shared module (online update, crash reports)

`src/nxzoo/` is a copy of [nx-zoo/shared/nxzoo](https://github.com/wilsonhuangau/nx-zoo/tree/main/shared/nxzoo);
edit it there and run `nx-zoo/tools/sync-shared.sh`. `main.cpp` calls `nxzoo::migrateRenamedApp` (moves the
pre-rename data folder), `nxzoo::init` (crash marker + libnx exception handler), `nxzoo::onWindowReady`
(crash report prompt, daily update check) and `nxzoo::shutdown` (stops transfers, installs a downloaded
update after `romfsExit()`); the settings page adds `nxzoo::settingsCells()`. Crash positions are written as
`app+0x…` offsets: symbolize them against the `.elf` in the release's `*-symbols.zip`.

Desktop screenshots / scripted input: `NXZOO_SCREENSHOT=<png> [NXZOO_SCREENSHOT_DELAY=<s>]` or
`NXZOO_KEYS="down,a,wait:1500,shot:/tmp/x.png,quit" [NXZOO_KEYS_DELAY=<ms>]`.

## Release

`nx-zoo/tools/release.sh <App> [--publish]` builds the NRO in Docker, packages it with the symbols,
LICENSE and THIRD_PARTY.md, and (with `--publish`) tags `v<version>` and creates the GitHub release that the
in-app updater reads. Bump the version in `CMakeLists.txt` and add a `CHANGELOG.md` section first.
