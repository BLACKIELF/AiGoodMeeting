# AiGoodMeeting

本地录音、语音转文字、区分说话人、生成中文会议纪要。基于 [Meetily Community v0.4.1](https://github.com/Zackriya-Solutions/meetily) 定制，选择性采用截至 v0.5.1 的 macOS 修复。

**4.0.0 · Apple Silicon · macOS 14.2 及以上**

打开会议纪要，点击「一键交给 AiGoodBro」，即可在 AiGoodBro 4.0 预览转写、说话人校对稿、纪要和行动项。没有安装 AiGoodBro 时，仍可复制本机交接目录。录音、转写、分人和纪要均可独立使用。

## 使用

1. **一级面板直接预设（录音前 / 录音中 / 转写中）**：在工作台和「导入音频」弹窗顶部即可直接勾选会议结束后要调用的一个或多个本地 Agent（支持 **Codex、Antigravity（反重力）、DeepSeek Harness (DSH)、Claude Code、WorkBuddy / CodeBuddy、Kimi、Gemini、Hermes、OpenCode**）以及飞书目标（私聊本人 / 指定群 / 仅云文档），无需翻二级菜单。勾选 2 个及以上 Agent 时，首个为主执行，其余并行协同分析并由主 Agent 汇整为一份统一成果。
2. **纯小白一键引导接入**：不懂 CLI 命令行也可以直接用。当未安装或未登录飞书 `lark-cli` 或对应 Agent 时，界面直接给出大白话两步卡片，点击 **「一键打开终端安装」** / **「一键浏览器扫码登录」**（或一键复制命令），完成后点 **「刷新状态」** 即可就绪。
3. **录音、分人与纪要**：在工作台开始录音、查看实时文字，或导入已有音频。打开最近会议可点“自动分人”校对姓名和发言归属，保存录音或完成导入后自动生成会议主题和中文纪要，支持复制、导出 TXT / Word 与飞书同步。
4. **懂分寸的 Agent 预检与飞书交付**：录音或导入转写完成后，若已勾选预设则自动触发；也可在会议详情一级面板随时一键执行。Agent 先读取完整原始转写纠偏并做需求完整性预检——发现缺口先在界面内问 1～4 个关键问题（附推荐选项），确认后立刻执行；信息已完善则直接开跑。完成后自动生成飞书云文档，并推送摘要与链接到指定飞书群或本人私聊（用户身份缺少发送权限时可尝试机器人身份，送达以飞书回执为准）。

新版工作台采用液态玻璃卡片，纪要用标题和列表呈现。应用遵循系统的减少透明度和减少动态效果设置。

## 安装

选用 `AiGoodMeeting-4.0.0-arm64.zip` 或 `AiGoodMeeting-4.0.0-arm64.dmg`，同时取得同名的 `.sha256` 文件。在下载目录运行 `shasum -a 256 -c AiGoodMeeting-4.0.0-arm64.zip.sha256`，使用磁盘映像时把 `zip` 换为 `dmg`。应用采用本地签名，**未经 Apple 公证**。请保留原有数据并遵循 macOS 安全提示。

应用包不包含模型与分人 Python 环境。第一次安装还需以下本地组件，可复用已有文件：

| 组件 | 参考配置 | 逻辑文件大小 |
|---|---|---:|
| 转写 | Whisper Large V3 Turbo（GGML） | 1.62 GB |
| 中文纪要 | Ollama + Qwen3 8B | 模型 5.23 GB |
| 分人 | MLX Sortformer v2.1（最多四人） | 0.47 GB |
| 分人运行环境 | Python 3.12 + 固定依赖 | 约 0.45 GB |
| 桌面应用与 Ollama | arm64 | 约 0.86 GB |

核心文件合计约 **8.6 GB**，不含录音、安装归档、共享系统工具和开发缓存；文件大小不等于运行内存。建议至少预留 15 GB 用于安装，源码编译还需要额外空间。

构建说明和模型配置见 [LOCAL_BUILD.md](LOCAL_BUILD.md) 与 [分人运行时](local-diarization/README.md)。模型目录和解释器路径按目标电脑填写。

## 录音设备

录制麦克风和系统声音需在系统设置中允许对应权限。旧设备离线时会临时尝试系统默认设备，保留原选择供重连后使用。蓝牙耳机启用麦克风后可能切到通话模式、降低回放音质；可使用电脑麦克风录音、耳机播放，或结束录音后回放。

## 外观

默认、液态键帽、青花瓷、敦煌飞天、故宫红墙、蒙特雷曙霞、千里江山。每套支持浅色、深色和跟随系统。

原始皮肤包保存在 `frontend/public/aigoodbro-skins`，原始 Swift 视觉源码与逐文件校验在 [vendor/aigoodbro-skins](vendor/aigoodbro-skins)。网页层复用了原配色、玻璃参数和预览曲线；不声称 WebKit 内容背景等同于 AppKit 窗口外的透视材质。

## 本地处理与数据

选择本地 Whisper、Sortformer 和 Ollama 时，语音处理与总结可在本机完成。首次安装需下载组件；选择云端模型会按所选服务传输内容。可选使用统计可在设置关闭。

应用继续使用 `com.meetily.local-speakers` 数据目录。按联动规范，macOS 的 Bundle ID 为 `com.meetily.ai`，可能与官方 Meetily 重名。两者并存时请核对系统打开的是哪个应用。定制版停用上游自动更新。

联动目录默认为 `~/Library/Application Support/AiGoodSuite`。状态文件只含录音状态及最近五场会议的基本信息。点击交接后，完整文本会保存在本机的 `handoff/inbox`。程序会过滤常见凭据、令牌和邮箱，向外发送前请在预览中核对内容。录音链接会打开录制页面，由你点击「开始录音」。

## 验证与边界

4.0.0 在 Apple Silicon 上通过 Rust、TypeScript、前端生产构建、七套皮肤布局检查及原生签名校验。详见[上游核查与验证记录](docs/upstream-adoption-review-v4.md)。本次用临时会议验证交接，没有发送真实飞书消息。Windows 与 Intel Mac 尚未验证。

“四人”是模型容量，并非所有场景的准确率保证。自然多人会议、远场噪声、多人重叠及多小时会议尚未全面验证。分人结果可人工校对；本地 Qwen3 8B 曾在测试中补出不存在的日期，因此姓名、日期、金额和待办应核对原文。

## 开发与许可

从源码构建见 [LOCAL_BUILD.md](LOCAL_BUILD.md)，分人运行时见 [local-diarization/README.md](local-diarization/README.md)。Git 源码不包含辅助二进制、模型、私人数据和构建缓存。

应用沿用 [MIT 许可](LICENSE.md)，保留 Meetily 和皮肤来源署名。模型各自适用其许可：Sortformer 使用 NVIDIA Open Model License，不应与应用的 MIT 许可混淆。[上游原始说明](README.upstream.md) 作为来源保留，不能视为本定制版各平台已验证的承诺。
