<p align="center">
  <img src="docs/assets/banner.png" alt="VidFox" width="860">
</p>

<p align="center">
  <a href="https://github.com/wilsonhuangau/VidFox/releases/latest"><img src="https://img.shields.io/github/v/release/wilsonhuangau/VidFox?style=flat-square&color=E07F52" alt="Latest release"></a>
  <a href="https://github.com/wilsonhuangau/VidFox/releases"><img src="https://img.shields.io/github/downloads/wilsonhuangau/VidFox/total?style=flat-square&color=555" alt="Downloads"></a>
  <img src="https://img.shields.io/badge/platform-Nintendo%20Switch-E60012?style=flat-square" alt="Nintendo Switch">
  <a href="LICENSE"><img src="https://img.shields.io/github/license/wilsonhuangau/VidFox?style=flat-square&color=555" alt="GPL-3.0"></a>
</p>

<p align="center">
  <b>Anime, movies and TV shows on your Switch</b><br>
  <a href="https://wilsonhuangau.github.io/VidFox/en/">Website</a> ·
  <a href="https://github.com/wilsonhuangau/VidFox/releases/latest">Download</a> ·
  <a href="#help">Help</a> ·
  <a href="CHANGELOG.md">Changelog</a> ·
  <a href="https://github.com/wilsonhuangau/VidFox/issues">Issues</a> ·
  <a href="README.md">中文</a>
</p>

---

VidFox (影狐) is a Nintendo Switch homebrew app (.nro). It ports the rule engine of the open-source anime app [Kazumi](https://github.com/Predidit/Kazumi) to the Switch, rewritten in C++ / Rust, with a [borealis](https://github.com/xfangfang/borealis) UI and an [mpv](https://mpv.io) player. Besides anime, it plays movies and TV shows from MacCMS-style video APIs, with recommendations and metadata from Bangumi and Douban. VidFox ships no rules or video sources: like Kazumi, anime rules are downloaded from the official Kazumi rule repo by default, and movie/TV subscriptions are added by the user.

> [!NOTE]
> The app's interface is in Chinese, and most of the content it works with is Chinese-language.

VidFox is part of the [NX Zoo](https://wilsonhuangau.github.io/nx-zoo/en/) series, together with the manga reader **Comicat**, the fnOS media client **NiuTV** and the cloud save service **SaveSquirrel**.

## Screenshots

<p align="center">
  <img src="docs/screenshots/movies.jpg" width="49%" alt="Movie recommendations">
  <img src="docs/screenshots/anime.jpg" width="49%" alt="Anime recommendations">
  <img src="docs/screenshots/detail.jpg" width="49%" alt="Series details">
  <img src="docs/screenshots/schedule.jpg" width="49%" alt="Daily schedule">
</p>

<details>
<summary>More screenshots</summary>
<p align="center">
  <img src="docs/screenshots/tv.jpg" width="49%" alt="TV shows">
  <img src="docs/screenshots/settings.jpg" width="49%" alt="Settings">
</p>
</details>

## Features

- **Three modes**: ZL / ZR on the home screen switch between Anime, Movies and TV, each with its own recommendations, search, favourites, history and downloads.
- **No bundled sources**: VidFox is only a player; the package contains no rules or video APIs. As in Kazumi, anime rules are downloaded from the [official Kazumi rule repo](https://github.com/Predidit/KazumiRules) by default (you can point it elsewhere); movies and TV need a subscription URL that you add yourself.
- **Anime**: compatible with the Kazumi rule format, searches several sources in parallel, checks in the background which sources actually play, lists only playable ones with their speed, and blocks dead sites automatically.
- **Movies / TV**: supports MacCMS video APIs and imports LibreTV, MoonTV and TVBox subscriptions; charts and metadata come from Douban.
- **Recommendations and schedule**: popular anime and the daily airing schedule from Bangumi; favourites show "N new episodes" when new episodes air.
- **Player**: hardware decoding, 0.5–3x speed, seeking, volume, aspect ratio, auto next episode, resume position.
- **Ad skipping**: detects and skips ad segments inserted into m3u8 streams, and strips them from downloads too.
- **Offline downloads**: HLS (including AES-encrypted) and MP4; pause, resume, continue after restart, watch offline.
- **Online update**: checks GitHub for new releases, verifies SHA-256, and swaps in the new version when you quit.
- **Crash reports**: after an unexpected exit, upload a privacy-scrubbed report with one tap.
- **Power saving**: no redraw while the screen is static; the screen doesn't dim during playback.

## Install

**Requires**: a Switch running [Atmosphère](https://github.com/Atmosphere-NX/Atmosphere) custom firmware, with internet access.

1. Download `VidFox.nro` from [Releases](https://github.com/wilsonhuangau/VidFox/releases/latest).
2. Copy it to the SD card: `/switch/VidFox/VidFox.nro`.
3. **Hold R while launching any game** to open hbmenu in full mode, then start VidFox.

> [!IMPORTANT]
> Run it in full mode (title takeover). Applet mode, opened from the Album, has very little memory and few network connections, so videos often fail to play.

If you used KazumiNX before, VidFox moves its favourites, history and downloads from `/switch/KazumiNX/` to `/switch/VidFox/` on first launch and deletes the old `KazumiNX.nro`.

### PS Vita (experimental)

VidFox also builds for the PS Vita (after wiliwili's PSV port). It has **not been tested on real hardware yet**. You need a hacked Vita (HENkaku / Ensō) with VitaShell.

1. Build `build-psv/VidFox.vpk` with `tools/build_psv.sh` (not in Releases yet).
2. Copy the VPK to the Vita and install it from VitaShell.
3. Data is kept in `ux0:data/VidFox`.

<a id="help"></a>
## Help

### Controls

| Where | Button | Action |
|---|---|---|
| Home | ZL / ZR | Switch Anime / Movies / TV |
| Lists | A / B | Open / Back |
| Cover cards, schedule | X | Favourite (in History: delete entry) |
| Series page · sources | A / X | Use this source / try another search result |
| Series page · episodes | A / X / Y | Play / download episode / download all |
| Downloads | A / X / Y | Play / pause or resume / delete |
| Player | A | Pause / resume |
| | ← / → | Back / forward 10 s (hold to repeat) |
| | L / R | Back / forward 90 s |
| | ZL / ZR | Slower / faster, + resets to 1x |
| | ↑ / ↓ | Volume |
| | X | Aspect ratio |
| | Y / − | Next / previous episode |
| | B | Exit player (progress is saved) |

### FAQ

<details>
<summary><b>Nothing shows up the first time I search?</b></summary>

VidFox ships no sources. In Anime mode, go to **Settings → Rules** and press **Update rules** to download rules from the rule repo (the official Kazumi rule repo by default; change it under **Rule repo URL**). In Movies / TV mode, enter a subscription under **Settings → Video APIs → Subscription URL**. You can also put subscription configs (JSON / Base58 / Base64, one per line is fine) in **any .txt file** in VidFox's **rules folder** (`sdmc:/switch/VidFox/rules/`); VidFox reads every txt there and merges it with the subscription (deduplicated by API URL). After editing the files, press **Settings → Video APIs → Load local TXT sources** to apply them. Only use content sources you have the right to access.
</details>

<details>
<summary><b>Search finds nothing or playback fails?</b></summary>

Videos come from third-party sites, which change, go offline or block regions often. Open **Settings → Rules → Test sources**; VidFox tests every source and disables the dead ones. You can also **Update rules** in Settings to get new versions from your rule repo. The Switch has no browser engine, so sources that need a captcha or JavaScript to reveal the video URL cannot work; the test results say why.
</details>

<details>
<summary><b>"Out of video memory" or the app quits during playback?</b></summary>

Run it in full mode (hold R while launching a game to open hbmenu), not from the Album.
</details>

<details>
<summary><b>How do I add more movie / TV sources?</b></summary>

In Movies or TV mode, under **Settings → Video API subscription**, enter the URL of a LibreTV / MoonTV `config.json`, a TVBox config or a `[{name, api}]` list (Base58 / Base64 encoding is supported).
</details>

<details>
<summary><b>Where is my data stored?</b></summary>

`sdmc:/switch/VidFox/`: favourites, history, downloads, rules and logs (`log.txt`; the previous run is in `log_prev.txt`). Player options can go in `mpv.conf`.
</details>

<details>
<summary><b>How do I update?</b></summary>

VidFox checks for a new version at most once a day and shows a prompt when one is available; you can also check by hand under **Settings → Updates & feedback → Check for updates**. Once the download is verified, the new version replaces the old one when you quit VidFox.
</details>

<details>
<summary><b>What does a crash report contain?</b></summary>

Nothing is sent until you tap "Upload": the version, system version, crash location (address inside the app) and the last 150 log lines. Passwords, tokens, cookies and the last two parts of IP addresses are removed first. Reports are published in this repo's Issues. You can turn the prompt off under **Settings → Updates & feedback**.
</details>

## Building from source

See [docs/DEVELOPMENT.md](docs/DEVELOPMENT.md) (in Chinese: devkitPro build in Docker, macOS desktop build, tests and architecture).

## Credits

- [Kazumi](https://github.com/Predidit/Kazumi): VidFox's rule format and playback flow come from Kazumi; the default rule repo is the official [KazumiRules](https://github.com/Predidit/KazumiRules) (not bundled; downloaded by the user in the app).
- [borealis](https://github.com/xfangfang/borealis) (xfangfang's fork) and [wiliwili](https://github.com/xfangfang/wiliwili): UI framework and the reference for the quit flow.
- [mpv](https://mpv.io), [FFmpeg](https://ffmpeg.org), [curl](https://curl.se), [Mbed TLS](https://github.com/Mbed-TLS/mbedtls), [libxml2](https://gitlab.gnome.org/GNOME/libxml2).
- Metadata from [Bangumi](https://bgm.tv) and [Douban](https://movie.douban.com).

The full list of third-party libraries and licenses is in [THIRD_PARTY.md](THIRD_PARTY.md).

## Disclaimer

VidFox is only a player. It does not include, provide or store any video, rule or source URL, and does not recommend any content source. All content comes from third-party rule repos and subscriptions added by the user, has nothing to do with this project, and belongs to its copyright holders. Please follow your local laws and support official releases. This project is for learning and exchange only and is not affiliated with Nintendo, Kazumi or any video site.

## The NX Zoo series

| | App | Description |
|:---:|---|---|
| <img src="https://raw.githubusercontent.com/wilsonhuangau/VidFox/main/docs/assets/logo.png" width="48"> | **VidFox** (影狐) | Anime, movie and TV player |
| <img src="https://raw.githubusercontent.com/wilsonhuangau/Comicat/main/docs/assets/logo.png" width="48"> | [**Comicat**](https://github.com/wilsonhuangau/Comicat/blob/main/README.en.md) (漫猫) | Manga reader |
| <img src="https://raw.githubusercontent.com/wilsonhuangau/NiuTV/main/docs/assets/logo.png" width="48"> | [**NiuTV**](https://github.com/wilsonhuangau/NiuTV/blob/main/README.en.md) (牛影) | Client for fnOS media (飞牛影视) |
| <img src="https://raw.githubusercontent.com/wilsonhuangau/SaveSquirrel/main/docs/assets/logo.png" width="48"> | [**SaveSquirrel**](https://github.com/wilsonhuangau/SaveSquirrel/blob/main/README.en.md) (囤囤鼠) | Self-hosted cloud saves and play-time stats |

## License

[GPL-3.0](LICENSE), the same as Kazumi.
