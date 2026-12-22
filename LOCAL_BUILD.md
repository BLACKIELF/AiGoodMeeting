# AiGoodMeeting 4.0.0 构建说明

本版从 3.0.0 的定制分支升级。上游基线为 Meetily Community v0.4.1，已核查到 v0.5.1，保留 MIT 许可。详见[采用范围与验证](docs/upstream-adoption-review-v4.md)。

## 功能与数据

录音结束或导入音频后，会议页点击“自动分人”。支持改姓名、合并、逐段纠正和取消；姓名变化会提示重新生成纪要。纪要输入包含当前校对后的姓名和发言。分人结果保存在应用数据目录 `diarization/<meeting-id>.json`，原始转写不被覆盖。Agent 联动的每次预检、问答与交付产物独立保存在应用数据目录 `agent-runs/<meeting-id>/<run-id>/`，与共享 Skill `aigoodmeeting-agent-handoff` 配套工作。

Tauri 配置标识保留 `com.meetily.local-speakers` 以沿用原数据路径。macOS 的 Info.plist 按联动规范设置 `com.meetily.ai` 和 `aigoodmeeting` 协议。若装有同标识的官方应用，请按实际包路径核对。复制旧数据时使用 SQLite 在线备份，不直接复制正在写入的数据库。录音按会议原有目录读取；不要删除仍被数据库引用的音频。

## 本机数据与运行环境

- 本机数据：`~/Library/Application Support/com.meetily.local-speakers`
- 外部运行时由该目录的 `diarization-runtime.json` 指定，必须使用另一台电脑自己的绝对路径，不能直接照搬本机路径。
- 当前运行时说明、固定依赖、模型来源及验收在 `local-diarization/README.md`、`requirements.lock` 和 `runtime-manifest-1028v1.json`。

配置字段示意：`python`（Python 3.12 隔离环境）、`script`（transcribe.py）、`model`（本地 Sortformer 模型目录）、`whisper_model`（GGML 文件）、`whisper_cli`、`ffmpeg`、`language`（zh 或 auto）。所有路径必须为已存在的绝对路径。运行时只读本地模型，不在处理会议时下载模型或调用云服务。

## 皮肤源码

七套皮肤直接复用 AiGoodBro 原始包：默认、液态键帽、青花瓷、敦煌飞天、故宫红墙、蒙特雷曙霞、千里江山。原始包在 `frontend/public/aigoodbro-skins/`，只读原 Swift 视觉源码快照与逐文件哈希在 `vendor/aigoodbro-skins/`。颜色令牌直接复用；共享背景、玻璃表面、边缘及预览曲线按原源码适配为网页组件。青花瓷自带 12 个 SVG，其余六套原包为颜色令牌加共享材质，没有虚构额外纹理。

当前技术为 Tauri / WebKit，内容区的材质可复用，原生 AppKit 窗口外的透视模糊不等同于网页背景。保留亮色、暗色、跟随系统和本地记忆；不引入 AiGoodBro 账号或额度模块。源包的 MIT 许可随包保留。

## 从源码构建

在 Apple Silicon 上使用 Node 24.23.0、pnpm 9.15.9、Bun 1.5.0、Rust 1.99.1、CMake 4.5.1、Ninja 1.13.2、Xcode 27.1。该项目的 overrides 和锁文件沿用 pnpm 9 格式。可在下列命令中用 `npx --yes --package=pnpm@9.15.9 pnpm` 调用指定版本。

先把来源可信、已核验的 arm64 FFmpeg 放在 `frontend/src-tauri/binaries/ffmpeg-aarch64-apple-darwin`，赋予执行权限。本次复用 3.0 的 FFmpeg，从源码重建 Metal 版 llama-helper。两个程序均不纳入 Git。在仓库根目录执行以下命令。

```sh
export RUSTUP_TOOLCHAIN=1.99.1
export CMAKE_DISABLE_FIND_PACKAGE_OpenSSL=TRUE CMAKE_POLICY_VERSION_MINIMUM=3.5
export MACOSX_DEPLOYMENT_TARGET=14.2 CMAKE_OSX_DEPLOYMENT_TARGET=14.2
export NEXT_TELEMETRY_DISABLED=1
export RUSTFLAGS="-C link-arg=-mmacosx-version-min=14.2 --remap-path-prefix=$HOME=/build --remap-path-prefix=$PWD=/src/AiGoodMeeting"
export CFLAGS="-ffile-prefix-map=$HOME=/build -ffile-prefix-map=$PWD=/src/AiGoodMeeting"
export CXXFLAGS="$CFLAGS"
export AIGOOD_SUITE_DIR="$(mktemp -d)/AiGoodSuite"
cargo build --locked --release -p llama-helper --features metal
cp target/release/llama-helper frontend/src-tauri/binaries/llama-helper-aarch64-apple-darwin
cd frontend
pnpm install --frozen-lockfile
pnpm exec tsc --noEmit
bun test
pnpm build
pnpm tauri build --config src-tauri/tauri.local.conf.json --bundles app
cd ..
```

发行构建中的路径映射可避免编译器把本机用户目录嵌入诊断信息。测试时另开终端，保留 Rust 1.99.1、CMake 兼容参数和 macOS 部署目标，用独立临时主目录测试。不要让测试连接正在使用的会议数据目录。

```sh
(
  export RUSTUP_TOOLCHAIN=1.99.1 CMAKE_DISABLE_FIND_PACKAGE_OpenSSL=TRUE CMAKE_POLICY_VERSION_MINIMUM=3.5
  export MACOSX_DEPLOYMENT_TARGET=14.2 CMAKE_OSX_DEPLOYMENT_TARGET=14.2
  export CARGO_HOME="${CARGO_HOME:-$HOME/.cargo}" RUSTUP_HOME="${RUSTUP_HOME:-$HOME/.rustup}"
  export HOME="$(mktemp -d)"
  export AIGOOD_SUITE_DIR="$HOME/AiGoodSuite"
  cargo check --workspace --locked &&
  cargo test --workspace --locked &&
  cargo clippy --workspace --all-targets --locked -- -D warnings
)
```

另外三项测试需将 `TEST_AUDIO_PATH` 指向测试语音，在同一隔离环境运行 `cargo test --workspace --locked -- --ignored`。Core Audio 需要系统输出正在播放测试音频，检测器会运行约 30 秒。

构建结果位于 `target/release/bundle/macos/AiGoodMeeting.app`。用 `codesign --verify --deep --strict` 校验签名，以 `ditto -c -k --sequesterRsrc --keepParent` 封装 ZIP，用 `hdiutil create -format UDZO` 制作 DMG。对解压和只读挂载后的应用再验签，并分别用 `shasum -a 256` 生成校验文件。当前采用本地临时签名，未公证。

## 运行时重建

仅适用于 Apple Silicon。复用已有 uv；创建 Python 3.12 独立环境后，以该环境为目标执行 `uv pip install --python <环境/bin/python> --no-deps -r local-diarization/requirements.lock`。固定列表包含本次需要的传递依赖，MLX Audio 锁定官方 Git 提交。不要安装到系统 Python。

从模型官方仓库 `mlx-community/diar_streaming_sortformer_4spk-v2.1-fp32` 的提交 `8541fc3db304f350b544bbcab1cfae4f3eeb2356` 取得模型及配置。权重 SHA-256：`dd18528b0e74a130501cde9beb655f9fc011e8718682728e2e88a981184cf282`。保留 NVIDIA Open Model License；模型许可不等于应用的 MIT 许可。

## 验证及边界

本次用隔离数据库及本地校对稿验证说话人、纪要与交接内容。早期版本已用合成样本测试两人、三人及 131 秒跨分块处理。四人是模型容量，尚未全面验证四人自然会议或多小时准确率。重叠、相近音色和噪声可能需要人工校对。

本地 Qwen3 8B 能使用已命名发言生成负责人，但仍可能捏造日期或推断主持人；验收保留错误原始结果。日期、姓名、金额及待办要与录音核对。

运行不需要 `target/` 或 `frontend/node_modules/`。如后续清理构建缓存，开发时按锁文件恢复依赖；已安装应用和 Python 运行环境必须保留。
