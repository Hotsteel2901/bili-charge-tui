# 充电投稿 TUI

一个用 Rust / Ratatui 写的中文本地工具。输入 B 站 UP 主空间、普通或充电视频链接，确认昵称和 UID 后，分页扫描当前账号可见的**普通投稿索引**，登录后再读取**同一 UP 的空间动态原创视频卡**。按 BV 和分 P 的 CID 去重，再由播放器核实每个分 P 的充电标记；在列表按 ? 查看来源。选好分 P、画质、编码、音质后，可以保存 MP3、带音轨的 MKV，或两者都保存。

**不是全量充电目录抓取器。** 即使普通投稿索引和空间动态都翻完，也不能证明该 UP 的所有专属视频都出现在这两个公开入口中。没有 BV 的受限动态卡片只记“待核实”；不把文本、转发或同名作者当作本 UP 的投稿。两种索引分开记录分页进度，一旦请求遇到风控、验证码或限流就停止本次发现。未发现、不可播放、因风控中断或无法分类分别显示。没有权限、只有试看、无法确认权限或完整时长，均不下载。不使用替代账号、破解、第三方解析或 BBDownNext 可执行文件。

## 快速开始

Linux / CachyOS：准备 Rust stable、可在 PATH 找到的 FFmpeg 和 ffprobe（Arch 系为 ffmpeg 软件包，需要 MP3 编码器 libmp3lame）。解压进入含 Cargo.toml 的目录：

```sh
cargo build --release --locked
./target/release/bili-charge-tui login
./target/release/bili-charge-tui 'https://space.bilibili.com/12345' --output "$HOME/Downloads/B站"
# 或运行后粘贴视频/空间链接；默认保存到启动目录
./target/release/bili-charge-tui
```

UID 12345 仅演示链接格式。支持 www / m 的 /video/BV… 或 /video/av…、裸 BV 号、b23.tv 和 bili2233.cn 短链。输入有 ?p= 的链接仍定位投稿者，并展开稿件所有分 P，不会只抓当前 P。网络正常时按 Enter 确认昵称和 UID，再扫描。未登录可尝试发现；请先用自己的哔哩哔哩 App 扫码确认再下载。

## 操作

| 页面 | 操作 |
|---|---|
| 1 投稿 | ↑↓、空格多选；a 全选当前筛选结果，i 反选当前结果；/ 输入搜索词，Enter 确定、Esc 清空。已选项用 BV+CID 绑定，筛选不会串行。Enter 逐项验权和取可用轨道。x 停止继续扫描。 |
| 2 品质 | ↑↓ 换分 P；m 依次切换两者/仅音频/仅成片；v 切换实际视频档位及编码，o 切换音轨，? 列出该条所有可选轨道。b 将当前一条的模式和品质复制给整批，再逐条覆盖。Enter 仅让通过验权、匹配所选品质的项目入队，报告未入队数量及原因。 |
| 3 队列 | 显示当前步骤、传输字节、速度；有 Content-Length 才显示百分比。x 取消当前行，r 重试失败或已取消行；单条失败不会阻断其他任务。 |
| 4 异常 | 查看当前扫描的风控、重复分页、不可分类、详情失败等原因。 |
| 通用 | 1/2/3/4 切换；? 看当前详情与帮助，↑↓ 滚动；q 或 Ctrl+C 退出并取消未完成任务。窄屏投稿列表优先显示标题。 |

首选默认来自该分 P 实际返回的轨道（各类型按 ID、码率排序）；同档同编码有多个带宽时选码率最高者。批量品质绑定档位 ID 和完整 codecs 字符串，两者有一项不可用都不静默替换。视频模式**始终包含音频**。如果账号合法可播放但站点没有提供本程序支持的 DASH/权限字段，宁可报错，不回退到未经验证的通道。

## 输出及安全

- Audio/ 为 libmp3lame 转码的 MP3。Video/ 为 FFmpeg 以 stream copy 合并的 Matroska 成片（不重编码视频）。
- DASH 媒体使用标准 HTTP Range 请求；206 必须从所需字节开始、总长稳定且所有数据连续，才可能提交。拒绝不连贯或截断的响应。下载开工时重新获取播放地址并复核权限，CDN 401/403/410 时只重新取址一次，仍要求原品质。传输及 FFmpeg 可取消；元数据请求受 15 秒请求超时限制。
- 下载/转码先进入输出根内的 .bili-part-* 私有临时目录，先 ffprobe 验源轨类型、常见编码及与分 P 时长是否一致（允许约 1.05 秒容器取整误差），再验最终成品含指定轨道。全部就绪后以无覆盖硬链接提交；同名加 (1)、(2)…。因此请选择支持硬链接的本地文件系统。Android 公共存储/FAT 等可能不支持，先保存到 Termux 私有目录后再复制。正常失败和取消会清理；断电或 SIGKILL 后可能有隐藏临时目录，不会将其计为完成。
- 扫码用官方 Web QR，手机仍用 B 站 App 确认。只将白名单会话字段保存到本工具专用的 `$XDG_CONFIG_HOME/bili-charge-tui/session`（默认 `~/.config/bili-charge-tui/session`），不加密，目录 0700、文件 0600；勿分享该文件。不会查找浏览器、BBDown 或其他任务的凭据。Cookie 仅随本工具发向官方元数据服务，不发给短链/CDN，不记录播放直链、扫码回调或 token。过期重新运行 login，logout 移除本工具的本地文件，不是注销 B 站账号。
- Windows 私有凭据存储未实现，不推荐在 Windows 原生环境使用；可用 WSL。未实测 Android、macOS 或 Windows。请遵守站点规则与内容作者授权。

## 验收

需 Python 3（仅标准库，POSIX PTY）以及带 AAC、libx264、libaom-av1、libmp3lame 的 FFmpeg。脚本仅生成 2 秒合成媒体，不需要账号或网络上的视频。

```sh
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
```

- [新版扫码与媒体修复、真实验收和新发现来源](docs/FOLLOWUP.md)
- [最初版本的固定源码与两条证据链](docs/EVIDENCE.md)
- [最初版本的实测与未测边界](docs/VERIFICATION.md)
- [实施计划](docs/PLAN.md)

主要实现：src/api.rs（签名、播放及权限）、auth.rs（扫码）、discovery.rs（索引发现）、media.rs（取消、转码与落盘）、ui.rs（界面和队列）。测试协议替身与真实终端驱动在 tests/terminal_e2e.py，Rust 包装在 cargo test 中实际启动编译出的程序。所有模拟流量限制在 127.0.0.1；模拟模式不加载本机会话。

## 分开复查两个能力

```sh
# 只读检查：默认各取入站普通投稿/空间动态最多 1 页、各核对最多 3 个新候选，结果标作抽样。
cargo run --locked --example inspect_creator -- 'https://space.bilibili.com/12345'
# 如要在相同来源和保护上限内继续完整扫描，可在链接后加 --full。它不代表全量充电库。
# 只验证一个已解锁分 P 的完整音频，不扫空间，不保存视频画面。
cargo run --locked --example verify_one -- '视频链接或BV号' 1 './验证输出'
```

默认界面、测试与上述两个入口复用同一套 Rust 官方登录态、发现和下载代码。工具不调用 BBDown/yt-dlp，依赖清单和锁文件不变。
