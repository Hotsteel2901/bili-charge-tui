# 2026-12-11：真实扫码、完整正片音轨与空间双来源

## 实测结果（不是 mock）

只用本工具新建的本机会话：B 站官方 generate 给出 HTTPS 的 account.bilibili.com/h5/account-h5/auth/scan-web 地址；用户用 B 站 App 扫码并确认。Rust 轮询成功后，官方 nav 返回已登录，才保存新会话。没有读取旧下载器的 Cookie，没有把登录 Secret、扫码图、签名媒体 URL 或付费媒体放进源码包。

**A｜一条已解锁充电视频。** 对用户指定的一条充电投稿 P1（具体视频标识不收录进可分享的源码包），Rust 确认充电标记、当前账号可完整播放、未处于试看，并核对分 P 详情为 1116 秒。选中服务端实际返回的 30280 / mp4a.40.2 音轨，开工重新核验，完整传输后以 FFmpeg 生成 MP3。再次独立运行 ffprobe，得到单一 MP3 音轨、1115.328 秒（18:35.328）、31,530,347 字节。与整数详情相差 0.672 秒。**这是完整音频的真实验收，不是只拿到播放地址，也不代表所有账号、正片质量或视频画面已实测。**

**B｜该创作者的发现抽样。** 同一会话读取目标 UP 的普通投稿 1 页、空间动态 1 页；每来源至多额外核对 3 条新候选。实际确认 3 个不同充电 BV（3 个分 P）；已知目标出现在输入、普通投稿和动态三处，但只列一条，另外两个确认项来自普通投稿。本次未证明动态为这位作者提供额外的独有条目；离线夹具另外验证动态独有候选能加入。两来源都明确标出预算/页数上限。**3 不是这位创作者的充电投稿总数。**

## 为什么改、改在哪里

- auth.rs：旧客户端误拒官方新扫码落地页。仅为 account.bilibili.com 的上述精确路径开口，同时保留原有的 HTTPS 官网允许范围；拒绝相似域名、userinfo 与非默认端口。
- media.rs：部分 B 站 CDN 在无 Range 的整文件 GET 下返回 403/567。本次旧请求在已经获准播放时仍失败；不切换账号/IP/镜像，改为同一授权链接的标准 HTTP 字节范围后完成。参考 [yt-dlp 的 B 站 CDN 兼容性修复](https://github.com/yt-dlp/yt-dlp/pull/18203)。这是文件传输语义，不改变/跳过播放权限。206 必须有合法 Content-Range；若 CDN 只给部分，顺序续取同一资源；起点、长度、总长及最终媒体仍需一致。仅允许首段用正常的完整 200 响应。遇到未知失败不会换来源冒充成功。
- space_feed.rs、discovery.rs：增加空间动态视频卡来源，独立记录读取进度、终止原因和无法核实的卡片数。依据固定版本 [SpaceDynamicFeed.CollectEntriesAsync](https://github.com/KaiHuaDou/BBDownNext/blob/985d802b1396c1dfc1fae07c472994c4a205cedd/BBDown.Core/Pipeline/SpaceDynamicFeed.cs) 的 feed/space 游标分页及 [SpaceDynamicDownload.TryResolveItem](https://github.com/KaiHuaDou/BBDownNext/blob/985d802b1396c1dfc1fae07c472994c4a205cedd/BBDown.Core/Pipeline/SpaceDynamicDownload.cs) 的 archive.bvid。使用服务器 offset；如未提供才按上游的最后 entry.id_str；无终止标志、重复游标、矛盾空页、超限都不报扫描完毕。图文、转发、抽奖和不明卡不当作视频；每个新 BV 都以详情 owner.uid 复核再逐 P 分类。读取受限卡并不代表获得视频身份或播放权。登录后普通索引和动态分别设置保护上限，检测到站点风险通知即停，不把改用其他端点作为规避方式。
- ui.rs：选中分 P 后按 ? 可看其来源；每个索引的完成状态独立，始终提示结果可能不全。examples/verify_one.rs 是只下载单个已授权 P 音频的验收入口。examples/inspect_creator.rs 只读且默认限量，不请求付费媒体。

除了上述真实样本，Python 本地服务 + 真实 Rust 终端链路验证跨来源去重、动态独有结果、混入的其他作者、缺少 BV 的动态卡、游标编码、重复游标、分页中断、断段不提交、服务端分段后完整串联等。未测试真实 Windows/macOS/Android、真实视频画面与多音轨下载、每种付费档位、隐藏/删除稿件和作者全量充电目录。

最终本地检查：cargo fmt --check、cargo clippy --locked --all-targets -- -D warnings 和 cargo test --locked 通过。共 19 项：4 个库测试、3 个边界测试、12 个真实终端/HTTP 端到端测试，0 失败、0 忽略。
