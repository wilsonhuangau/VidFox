# 第三方组件与许可证

影狐（VidFox）以 [GPL-3.0](LICENSE) 发布。它包含、链接或参考了下列开源项目，感谢这些项目的作者。

### 移植与参考

| 项目 | 许可证 | 关系 |
|---|---|---|
| [Kazumi](https://github.com/Predidit/Kazumi) | GPL-3.0 | 影狐是 Kazumi 的 Switch 移植：规则格式、搜索与播放流程来自 Kazumi |
| [wiliwili](https://github.com/xfangfang/wiliwili) | GPL-3.0 | 退出流程（`exit_guard.hpp`）参考 |

### 播放与网络

| 组件 | 许可证 | 用途 |
|---|---|---|
| [mpv](https://mpv.io)（libmpv） | GPL-2.0-or-later（与 GPL 版 FFmpeg 一起使用） | 视频播放 |
| [FFmpeg](https://ffmpeg.org) 7.1（`tools/build_ffmpeg_switch.sh`，启用 `--enable-gpl --enable-version3`） | GPL-3.0 | 解码、HLS、https / crypto 协议 |
| [dav1d](https://code.videolan.org/videolan/dav1d) | BSD-2-Clause | AV1 解码 |
| [libass](https://github.com/libass/libass) | ISC | 字幕渲染 |
| [FreeType](https://freetype.org) | FTL | 字体渲染 |
| [FriBidi](https://github.com/fribidi/fribidi) | LGPL-2.1-or-later | 双向文本 |
| [curl](https://curl.se) 8.11（`tools/build_curl_switch.sh`） | curl 许可证（MIT 类） | HTTP |
| [Mbed TLS](https://github.com/Mbed-TLS/mbedtls) 3.6 | Apache-2.0 | TLS 1.2 / 1.3 |
| [libxml2](https://gitlab.gnome.org/GNOME/libxml2) | MIT | HTML 解析与 XPath（规则引擎） |
| [zlib](https://zlib.net) / [bzip2](https://sourceware.org/bzip2/) | zlib / bzip2 | 压缩 |

### Rust 核心（`rust/`）

| crate | 许可证 |
|---|---|
| [serde](https://serde.rs)、[serde_json](https://github.com/serde-rs/json) | MIT 或 Apache-2.0 |
| [aes](https://github.com/RustCrypto/block-ciphers)（RustCrypto） | MIT 或 Apache-2.0 |
| Rust `core` / `alloc`（`-Zbuild-std`） | MIT 或 Apache-2.0 |

### 在线数据

[Bangumi](https://bgm.tv)（番剧资料、放送表）、[豆瓣](https://movie.douban.com)（影视榜单与资料）以及用户启用的规则对应的网站。影狐不提供、不存储任何视频内容。

### 界面（borealis 及其内置库）

| 组件 | 许可证 | 用途 |
|---|---|---|
| [borealis](https://github.com/xfangfang/borealis)（xfangfang 分支，含本仓库 `patches/` 中的修改） | Apache-2.0 | 界面框架，git 子模块 |
| [NanoVG](https://github.com/memononen/nanovg)（deko3d / Switch 移植） | zlib | 矢量绘图 |
| [Yoga](https://github.com/facebook/yoga) | MIT | Flexbox 布局 |
| [{fmt}](https://github.com/fmtlib/fmt) | MIT | 字符串格式化 |
| [TinyXML-2](https://github.com/leethomason/tinyxml2) | zlib | XML 布局文件 |
| [nlohmann/json](https://github.com/nlohmann/json) 3.12 | MIT | JSON |
| [tweeny](https://github.com/mobius3/tweeny) | MIT | 动画缓动 |
| [libromfs](https://github.com/WerWolv/libromfs) | MIT | 桌面版资源打包 |
| [glad](https://github.com/Dav1dde/glad) | MIT / 公有领域 | OpenGL 加载 |
| [switch-libpulsar](https://github.com/p-sam/switch-libpulsar) | MIT | 系统音效 |
| [libretro-common](https://github.com/libretro/libretro-common) | MIT | 工具函数 |
| [GLFW](https://www.glfw.org) / [SDL](https://www.libsdl.org)（仅桌面版） | zlib | 窗口与输入 |

### Switch 平台

| 组件 | 许可证 | 用途 |
|---|---|---|
| [libnx](https://github.com/switchbrew/libnx) | ISC | Switch 系统接口 |
| [devkitPro / devkitA64](https://devkitpro.org) 工具链与 portlibs | 各自许可证 | 构建 |

### 其他

| 组件 | 许可证 | 用途 |
|---|---|---|
| [Noto Sans SC](https://fonts.google.com/noto/specimen/Noto+Sans+SC) | SIL OFL 1.1 | 内置中文字体，见 `resources/font/OFL-NotoSansSC.txt` |
| [Material Icons](https://github.com/google/material-design-icons) | Apache-2.0 | 图标字体，见 `resources/material/LICENSE.txt` |
| [Mozilla CA 证书列表](https://curl.se/docs/caextract.html) | MPL-2.0 | `resources/nxzoo/cacert.pem`，在线更新与崩溃报告校验 HTTPS |
| NX Zoo 共享模块（`src/nxzoo/`，来自 [nx-zoo](https://github.com/wilsonhuangau/nx-zoo)） | MIT | 在线更新、崩溃报告 |

各组件的完整许可证文本见其项目主页或本仓库中随附的文件。如有遗漏，欢迎提 Issue。
