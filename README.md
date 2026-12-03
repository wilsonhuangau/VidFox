<p align="center">
  <img src="docs/assets/banner.png" alt="影狐 VidFox" width="860">
</p>

<p align="center">
  <a href="https://github.com/wilsonhuangau/VidFox/releases/latest"><img src="https://img.shields.io/github/v/release/wilsonhuangau/VidFox?style=flat-square&color=E07F52&label=%E6%9C%80%E6%96%B0%E7%89%88%E6%9C%AC" alt="最新版本"></a>
  <a href="https://github.com/wilsonhuangau/VidFox/releases"><img src="https://img.shields.io/github/downloads/wilsonhuangau/VidFox/total?style=flat-square&color=555&label=%E4%B8%8B%E8%BD%BD" alt="下载量"></a>
  <img src="https://img.shields.io/badge/%E5%B9%B3%E5%8F%B0-Nintendo%20Switch-E60012?style=flat-square" alt="Nintendo Switch">
  <a href="LICENSE"><img src="https://img.shields.io/github/license/wilsonhuangau/VidFox?style=flat-square&color=555&label=%E8%AE%B8%E5%8F%AF%E8%AF%81" alt="GPL-3.0"></a>
</p>

<p align="center">
  <b>在 Switch 上看动漫、电影和电视剧</b><br>
  <a href="https://wilsonhuangau.github.io/VidFox/">官网</a> ·
  <a href="https://github.com/wilsonhuangau/VidFox/releases/latest">下载</a> ·
  <a href="#使用帮助">使用帮助</a> ·
  <a href="CHANGELOG.md">更新日志</a> ·
  <a href="https://github.com/wilsonhuangau/VidFox/issues">问题反馈</a> ·
  <a href="README.en.md">English</a>
</p>

---

影狐是一款 Nintendo Switch 自制软件（.nro）。它把开源番剧应用 [Kazumi](https://github.com/Predidit/Kazumi) 的规则引擎移植到了 Switch 上，用 C++ / Rust 重写，界面基于 [borealis](https://github.com/xfangfang/borealis)，播放器基于 [mpv](https://mpv.io)。除了动漫，它也能播放 MacCMS 采集站接口的电影和电视剧，推荐和资料来自 Bangumi 与豆瓣。影狐本身不内置任何规则或片源：动漫规则和 Kazumi 一样默认从 Kazumi 官方规则仓库下载，影视订阅由用户自行添加。

影狐属于 [NX Zoo](https://wilsonhuangau.github.io/nx-zoo/) 系列，同系列还有漫画阅读器 **漫猫**、飞牛影视客户端 **牛影** 和云存档 **囤囤鼠**。

## 截图

<p align="center">
  <img src="docs/screenshots/movies.jpg" width="49%" alt="电影推荐">
  <img src="docs/screenshots/anime.jpg" width="49%" alt="动漫推荐">
  <img src="docs/screenshots/detail.jpg" width="49%" alt="番剧详情">
  <img src="docs/screenshots/schedule.jpg" width="49%" alt="每日放送">
</p>

<details>
<summary>更多截图</summary>
<p align="center">
  <img src="docs/screenshots/tv.jpg" width="49%" alt="电视剧">
  <img src="docs/screenshots/settings.jpg" width="49%" alt="设置">
</p>
</details>

## 功能特性

- **三种模式**：首页按 ZL / ZR 在「动漫 / 电影 / 电视剧」之间切换，各自有推荐、搜索、收藏、历史和下载。
- **不内置片源**：影狐只是播放器，安装包里没有任何规则或采集站。动漫规则和 Kazumi 一样，默认从 [Kazumi 官方规则仓库](https://github.com/Predidit/KazumiRules) 下载（可以换成别的）；电影 / 电视剧需要你自己填入订阅地址。
- **动漫**：兼容 Kazumi 规则格式，多个源并行搜索；后台逐个检测哪些源真的能播放，只列出可播放的源并显示速度，失效站点自动拉黑。
- **电影 / 电视剧**：支持 MacCMS 采集站接口，可导入 LibreTV、MoonTV、TVBox 格式的订阅；推荐榜单和影片资料来自豆瓣。
- **推荐与放送表**：Bangumi 热门番剧、每日放送；收藏的番剧有新集数时显示「N 集未看」。
- **播放器**：硬件解码，倍速 0.5–3x，快进快退，音量，画面比例，自动下一集，记住播放进度。
- **跳过广告**：自动识别并跳过 m3u8 视频中插入的广告片段，下载时也会去掉。
- **离线下载**：支持 HLS（含 AES 加密）和 MP4，可暂停、继续，重启后接着下，下载完可离线观看。
- **在线更新**：自动检查 GitHub 最新版本，下载后校验 SHA-256，退出时自动替换。
- **崩溃报告**：意外退出后可一键上传报告（去掉了隐私信息），帮助修复问题。
- **省电**：画面不变时不重绘；播放时不会自动息屏。

## 安装

**需要**：已运行 [Atmosphère](https://github.com/Atmosphere-NX/Atmosphere) 自制系统的 Switch，并能联网。

1. 在 [Releases](https://github.com/wilsonhuangau/VidFox/releases/latest) 下载 `VidFox.nro`。
2. 复制到 SD 卡：`/switch/VidFox/VidFox.nro`。
3. **按住 R 键启动任意游戏**，进入 hbmenu（完整模式），再打开影狐。

> [!IMPORTANT]
> 请在完整模式（标题接管）下运行。从相册进入的小程序模式只有很少的内存和网络连接，视频经常无法播放。

以前用过 KazumiNX 的话，第一次启动时影狐会把 `/switch/KazumiNX/` 里的收藏、历史和下载移到 `/switch/VidFox/`，并删掉旧的 `KazumiNX.nro`。

### PS Vita 版（实验性）

影狐也能编译成 PS Vita 版（参照 wiliwili 的 PSV 移植），**还没在真机上测试过**。需要已破解（HENkaku / Ensō）并装了 VitaShell 的 Vita。

1. 用 `tools/build_psv.sh` 编译出 `build-psv/VidFox.vpk`（暂时没有放进 Releases）。
2. 把 VPK 复制到 Vita，在 VitaShell 里打开安装。
3. 数据保存在 `ux0:data/VidFox`。

## 使用帮助

### 按键

| 位置 | 按键 | 作用 |
|---|---|---|
| 首页 | ZL / ZR | 切换 动漫 / 电影 / 电视剧 |
| 列表 | A / B | 打开 / 返回 |
| 封面卡片、放送表 | X | 收藏（在历史里是删除记录） |
| 番剧页 · 播放源 | A / X | 使用这个源 / 换一个搜索结果 |
| 番剧页 · 剧集 | A / X / Y | 播放 / 下载这一集 / 下载全部 |
| 下载 | A / X / Y | 播放 / 暂停或继续 / 删除 |
| 播放器 | A | 暂停 / 继续 |
| | ← / → | 后退 / 前进 10 秒（按住连续） |
| | L / R | 后退 / 前进 90 秒 |
| | ZL / ZR | 减速 / 加速，+ 恢复 1 倍速 |
| | ↑ / ↓ | 音量 |
| | X | 画面比例 |
| | Y / − | 下一集 / 上一集 |
| | B | 退出播放（自动保存进度） |

### 常见问题

<details>
<summary><b>第一次打开什么都搜不到？</b></summary>

影狐不内置任何片源。动漫模式在 **设置 → 规则** 按 **更新规则**，从规则仓库（默认是 Kazumi 官方规则仓库，可以在 **规则仓库地址** 换成别的）下载规则；电影 / 电视剧模式在 **设置 → 采集站 → 订阅地址** 填入订阅。也可以把订阅配置（JSON / Base58 / Base64，一行一个也行）以**任意文件名的 .txt 文件**放到影狐的**规则目录**（`sdmc:/switch/VidFox/rules/`），影狐会读取其中所有 txt 并和订阅合并（按接口地址去重）；改完文件后按 **设置 → 采集站 → 读取本地 TXT 源** 立即生效。请只使用你有权访问的内容来源。
</details>

<details>
<summary><b>搜不到或者播放失败？</b></summary>

视频来自第三方网站，站点经常改版、失效或限制地区。打开 **设置 → 规则 → 检测并测速**，影狐会检测所有源并停用失效的源。也可以在设置里 **更新规则**，从你的规则仓库下载新版本。Switch 上没有浏览器内核，需要验证码或 JavaScript 才能拿到地址的源无法使用，检测结果里会写明原因。
</details>

<details>
<summary><b>提示「显存不足」或播放时退出？</b></summary>

请在完整模式下运行（按住 R 启动游戏进入 hbmenu），不要从相册打开。
</details>

<details>
<summary><b>电影 / 电视剧怎么添加更多源？</b></summary>

在电影或电视剧模式的 **设置 → 采集站订阅** 里填入 LibreTV / MoonTV 的 `config.json`、TVBox 配置或 `[{name, api}]` 列表的地址（支持 Base58 / Base64 编码）。
</details>

<details>
<summary><b>数据存在哪里？</b></summary>

`sdmc:/switch/VidFox/`：收藏、历史、下载、规则和日志（`log.txt`，上一次运行的是 `log_prev.txt`）。播放参数可以写在 `mpv.conf` 里。
</details>

<details>
<summary><b>怎么更新？</b></summary>

影狐每天最多检查一次新版本，有更新会弹窗提示；也可以在 **设置 → 更新与反馈 → 检查更新** 手动检查。下载完成并校验通过后，退出影狐就会换成新版本。
</details>

<details>
<summary><b>崩溃报告会上传什么？</b></summary>

只有在你点「上传」后才会发送：版本号、系统版本、崩溃位置（程序内地址）和最近 150 行日志。密码、令牌、Cookie 和 IP 的后两段会先被去掉。报告会公开发布在本仓库的 Issues 里。可以在 **设置 → 更新与反馈** 关闭询问。
</details>

## 从源码构建

见 [docs/DEVELOPMENT.md](docs/DEVELOPMENT.md)（Docker 里的 devkitPro 构建、macOS 桌面版、测试和架构说明）。

## 致谢

- [Kazumi](https://github.com/Predidit/Kazumi)：影狐的规则格式和播放流程来自 Kazumi；默认规则仓库是 Kazumi 官方的 [KazumiRules](https://github.com/Predidit/KazumiRules)（不打包进影狐，由用户在应用里下载）。
- [borealis](https://github.com/xfangfang/borealis)（xfangfang 维护的分支）和 [wiliwili](https://github.com/xfangfang/wiliwili)：界面框架和退出流程参考。
- [mpv](https://mpv.io)、[FFmpeg](https://ffmpeg.org)、[curl](https://curl.se)、[Mbed TLS](https://github.com/Mbed-TLS/mbedtls)、[libxml2](https://gitlab.gnome.org/GNOME/libxml2)。
- [Bangumi](https://bgm.tv)、[豆瓣](https://movie.douban.com) 提供资料。

完整的第三方库和许可证见 [THIRD_PARTY.md](THIRD_PARTY.md)。

## 免责声明

影狐只是一个播放器，不内置、不提供、不存储任何视频、规则或片源地址，也不推荐任何内容来源。所有内容来自第三方规则仓库和用户自行添加的订阅，与本项目无关，版权归原作者所有。请遵守当地法律，支持正版。本项目仅供学习交流，与任天堂、Kazumi 及各视频站点没有任何关系。

## NX Zoo 系列

| | 软件 | 简介 |
|:---:|---|---|
| <img src="https://raw.githubusercontent.com/wilsonhuangau/VidFox/main/docs/assets/logo.png" width="48"> | **影狐 VidFox** | 动漫、电影、电视剧播放器 |
| <img src="https://raw.githubusercontent.com/wilsonhuangau/Comicat/main/docs/assets/logo.png" width="48"> | [**漫猫 Comicat**](https://github.com/wilsonhuangau/Comicat) | 漫画阅读器 |
| <img src="https://raw.githubusercontent.com/wilsonhuangau/NiuTV/main/docs/assets/logo.png" width="48"> | [**牛影 NiuTV**](https://github.com/wilsonhuangau/NiuTV) | 飞牛影视 fnOS 客户端 |
| <img src="https://raw.githubusercontent.com/wilsonhuangau/SaveSquirrel/main/docs/assets/logo.png" width="48"> | [**囤囤鼠 SaveSquirrel**](https://github.com/wilsonhuangau/SaveSquirrel) | 自托管云存档与游戏时长统计 |

## 许可证

[GPL-3.0](LICENSE)，与 Kazumi 相同。
