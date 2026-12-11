# 来源与证据边界

> 这是 2026-12-10 首版记录。修订版本已实测扫码、单视频完整音频和双来源抽样；以 [后续验收](FOLLOWUP.md) 为准。

参考：**KaiHuaDou/BBDownNext @ 985d802b1396c1dfc1fae07c472994c4a205cedd**。通过 git ls-remote 和独立浅克隆的 git rev-parse HEAD 双重核对。这里只采用协议参考和协议常量，自行实现 Rust 流程，不捆绑上游代码或二进制。上游是 [MIT 许可证](https://github.com/KaiHuaDou/BBDownNext/blob/985d802b1396c1dfc1fae07c472994c4a205cedd/LICENSE)。

## A. 给定单稿：能否取到当前账号的完整 DASH？

1. [Login.Web.cs: WebCredentialAsync / InterpretWeb](https://github.com/KaiHuaDou/BBDownNext/blob/985d802b1396c1dfc1fae07c472994c4a205cedd/BBDown.Core/Auth/Login.Web.cs)：官方 Web QR generate/poll，手机确认后的成功/等待/过期分别处理。会话字段可来自成功回调的 query 或响应的 Set-Cookie。此项目不打开带凭据的回调 URL，合并这两类来源取得 SESSDATA 后额外请求 nav 确认已登录。
2. [Account.cs: GetMixinKey](https://github.com/KaiHuaDou/BBDownNext/blob/985d802b1396c1dfc1fae07c472994c4a205cedd/BBDown.Core/Auth/Account.cs) 与 [SignUtil.cs: WbiSignNow](https://github.com/KaiHuaDou/BBDownNext/blob/985d802b1396c1dfc1fae07c472994c4a205cedd/BBDown.Core/Util/SignUtil.cs)：nav 的 img/sub 索引派生 WBI 混合键。这里只签固定 ASCII 参数或经语法校验的数字/BV，不接受自定义 API 端点。
3. [NormalInfoFetcher.FetchAsync](https://github.com/KaiHuaDou/BBDownNext/blob/985d802b1396c1dfc1fae07c472994c4a205cedd/BBDown.Core/Fetcher/NormalInfoFetcher.cs)：详情里的 owner、bvid 和 pages 的 page/cid/part/duration；稿件总时长不能代替分 P 时长。[ChapterMeta.FetchPlayerV2Async / ParsePlayerV2](https://github.com/KaiHuaDou/BBDownNext/blob/985d802b1396c1dfc1fae07c472994c4a205cedd/BBDown.Core/Mux/ChapterMeta.cs) 从播放器 v2 取 is_upower_exclusive。该字段只说明内容类型。
4. [PlayUrlClient.BuildWebQuery](https://github.com/KaiHuaDou/BBDownNext/blob/985d802b1396c1dfc1fae07c472994c4a205cedd/BBDown.Core/PlayUrl/PlayUrlClient.cs) 和 [DashTrackReader.Collect](https://github.com/KaiHuaDou/BBDownNext/blob/985d802b1396c1dfc1fae07c472994c4a205cedd/BBDown.Core/PlayUrl/DashTrackReader.cs)：登录态请求普通 UGC 的 playurl，按实际 DASH 的 video/audio、dolby.audio、flac.audio 枚举。宣称支持的档位不意味着给了该账号轨道。
5. [PlayUrlResponse.IsPreview](https://github.com/KaiHuaDou/BBDownNext/blob/985d802b1396c1dfc1fae07c472994c4a205cedd/BBDown.Core/PlayUrl/PlayUrlResponse.cs) 与 [PageDownload.IsTruncatedPreview](https://github.com/KaiHuaDou/BBDownNext/blob/985d802b1396c1dfc1fae07c472994c4a205cedd/BBDown.Core/Media/PageDownload.cs)：即使拿到 URL，也可能只是试看，必须独立核对标记、时长。
6. 额外保守策略：播放器的 is_upower_play 需明确为真；is_ugc_pay_preview 若存在必须为假。字段含义参考[社区抓包整理的播放器协议](https://github.com/x-pyrrhus/bilibili-API-collect_v2/blob/master/docs/video/player.md)。**这不是 BBDownNext 证明的账号权限，也不是官方稳定契约。** 字段缺失、明确拒绝、标记异常或时长不能核实，均不会下载。本项目不采用上游允许保存试看的可选分支。

**结论：** 有实际的单稿解析路径，不代表能代任意账号取得完整流。本次只用本地协议替身实测本项目成功/拒绝路径，未用真实已解锁账号验证成功。

## B. UP 主索引：能否证明充电目录完整？

[SpaceListFetcher.CollectItemsAsync / BackfillAsync / ReadItem](https://github.com/KaiHuaDou/BBDownNext/blob/985d802b1396c1dfc1fae07c472994c4a205cedd/BBDown.Core/Fetcher/SpaceListFetcher.cs) 枚举 x/space/wbi/arc/search 的普通投稿 vlist，用 page.count、页码和空页管理迭代，再逐条获取详情。上游会跳过回填失败项，且 ReadItem 没有输出专属目录索引或其总数。零条、某普通投稿页结束或正好等于 count 都不能推出创作者的专属目录被列全。

本实现把列表的 is_charging_arc 当作提示，不凭它独自判断专属或授权。按详情 owner.uid 核对投稿者，再按 BV/CID 展开并去重；视频入口本身也会单独核实，避免第一页失败时丢掉已知稿件。分 P 元数据或分页失败，记录原因并保留已确认条目；不去猜测隐藏投稿、专有目录接口或访问限制。平台返回验证要求时停下，不绕过验证。卡片接口仅用于空间昵称回退，不作为投稿数据源。
