# Oak Video Editor v0.5.4 Release Notes

## 中文

Oak Video Editor v0.5.4 是一个维护版本，集中回填 `main` 分支在 v0.5.2 之后、且适用于 v0.5 架构的错误修复。本版本重点提升硬件加速解码、预览播放、导出、GPU 资源管理以及跨平台构建的稳定性，不引入新的 AI、SDK 重构或 CUDA VMM 功能路径。

### 预览与播放

- 按媒体与播放状态调度预览任务，区分主动跳转、循环回绕和正常音频时钟校正，避免不必要的预渲染窗口清空。
- 原生渲染暂时落后时，允许显示最近一帧已完成的预览帧，降低画面冻结和合成彩条出现的概率。
- 暂停和显式跳转时正确取消旧预览任务，循环播放时保留可用的头部帧缓存。
- 撤销分组增加 panic 安全防护，避免异常退出后污染进程级撤销状态。

### 硬件加速与 GPU 稳定性

- 显式选择 FFmpeg 硬件像素格式；当前硬件候选不支持媒体格式时，尝试其他候选，并在必要时完整回退到软件解码。
- 检测硬件会话意外输出的软件帧，覆盖解码、取帧和硬件初始化失败路径，同时确保错误后视频会话状态可继续使用。
- VAAPI 跳过不受支持的 10-bit 4:2:2 H.264 配置，并将 VAAPI 零拷贝导入改为显式启用，规避部分驱动停顿。
- 修正 D3D11VA COM 纹理指针的借用方式，避免零拷贝导入时发生访问冲突。
- 拒绝设备不支持的 16 位归一化外部分面格式，避免无效纹理进入渲染管线。
- 避免渲染线程在 uniform 上传时等待 wgpu `PendingWrites` 锁，并将设备丢失期间的回读 panic 转换为可恢复的渲染错误。
- OpenFX 默认使用 CPU image-effect 路径；实验性 GL 路径仅在设置 `OAK_OFX_GL` 后启用。

### 导出、音频与代理

- 导出音频选择真正的音频流，不再默认误用通常为视频流的 stream 0；同时支持代理媒体的音频流选择。
- 静音视频轨和音频轨不再参与导出，音频 montage 包含与导出范围重叠的所有片段，而非仅包含起点处片段。
- 导出效果参数按请求时间求值，正确应用关键帧。
- 视频短于音频或导出范围时补齐黑帧；纯音频导出不再生成视频帧，并尊重显式导出长度。
- 代理生成资格改为依据媒体文件名和视频流判断，不再依赖可能尚未完成的探测 `valid` 标志。

### 示波器

- 波形图按图像 X 列聚合亮度包络，修复左右画面内容被错误混合的问题，并覆盖非整除宽度、微小图像和短缓冲区。
- 直方图、波形图、矢量示波器和电平衰减逻辑忽略或安全处理 NaN/Inf，避免非有限样本污染显示结果。

### Windows、macOS 与 Linux 构建

- Windows 音频设备使用描述信息读取名称，并提供 `OAK_DISABLE_AUDIO_DEVICE_ENUMERATION` 退出开关；CI 补充 pkg-config 和 FFmpeg 可执行工具路径。
- macOS 修正静态 FFmpeg 文本库的 force-load/whole-archive 链接传播，并兼容 Rust 1.100 的链接修饰符。
- Linux/openKylin 增加 PIC `liblzma` 静态依赖，避免引擎动态库链接失败。
- FFmpeg 构建恢复默认程序目标，确保测试所需的命令行工具可用。

### 验证

- `oak-codec`、`oak-task`、`oak-audio` 编译检查通过，`oak-worker` 构建通过。
- 播放器测试 9 个、示波器测试 17 个、硬件解码测试 5 个、effectchain 测试 20 个、音频 montage 测试 3 个，全部通过。
- IDE 构建检查通过。上述验证在 Linux 环境完成；Windows 和 macOS 修复仍应通过对应平台 CI 与实机验证。

## English

Oak Video Editor v0.5.4 is a maintenance release that backports applicable fixes made on `main` after v0.5.2 to the v0.5 architecture. It focuses on hardware-accelerated decoding, preview playback, export, GPU resource management, and cross-platform build reliability. It does not introduce the newer AI, SDK refactoring, or CUDA VMM feature paths from `main`.

### Preview and Playback

- Schedule preview work according to media and playback state, distinguishing explicit seeks and loop wraps from normal audio-clock corrections so preview windows are not discarded unnecessarily.
- Use the nearest completed preview frame when native rendering falls behind, reducing frozen pictures and synthetic fallback frames.
- Cancel obsolete preview work on pause and explicit seeks while retaining usable head-frame caches across loops.
- Add unwind protection to undo groups so a panic cannot poison the process-wide undo state.

### Hardware Acceleration and GPU Stability

- Select FFmpeg hardware pixel formats explicitly, retry alternative hardware candidates when a profile is unsupported, and fall back completely to software decoding when required.
- Detect software frames unexpectedly produced by hardware sessions, cover decode, frame retrieval, and hardware initialization failures, and keep video session state usable after errors.
- Skip unsupported 10-bit 4:2:2 H.264 configurations on VAAPI and make VAAPI zero-copy import opt-in to avoid driver stalls.
- Correct COM texture borrowing for D3D11VA, preventing access violations during zero-copy import.
- Reject unsupported normalized 16-bit external plane formats before they reach the render pipeline.
- Avoid blocking render threads on wgpu's `PendingWrites` lock during uniform uploads, and turn readback panics caused by device loss into recoverable rendering errors.
- Use the CPU image-effect path for OpenFX by default; the experimental GL path requires `OAK_OFX_GL`.

### Export, Audio, and Proxies

- Select actual audio streams for export instead of defaulting to stream 0, which is commonly video; proxy media audio selection is supported as well.
- Exclude muted video and audio tracks from export, and include every audio clip overlapping the export range rather than only clips present at its start.
- Evaluate effect parameters at the requested time so keyframes are honored during export.
- Pad video with black frames when the picture is shorter than the audio or export range, skip video frames for audio-only exports, and honor explicit export lengths.
- Determine proxy generation eligibility from the media filename and available video streams rather than the potentially incomplete probe `valid` flag.

### Scopes

- Compute waveform luma envelopes by image X column, preventing left and right picture regions from being mixed incorrectly. Non-divisible widths, tiny images, and short buffers are covered.
- Ignore or safely handle NaN/Inf in histograms, waveforms, vectorscopes, and meter decay calculations.

### Windows, macOS, and Linux Builds

- Read Windows audio device names from descriptions, provide the `OAK_DISABLE_AUDIO_DEVICE_ENUMERATION` opt-out, and add pkg-config and FFmpeg executable paths to CI.
- Correct force-load/whole-archive propagation for macOS static FFmpeg text libraries and support Rust 1.100 linking modifiers.
- Add a PIC `liblzma` static dependency for Linux/openKylin to prevent engine shared-library link failures.
- Restore FFmpeg's default program targets so command-line tools required by tests are available.

### Validation

- Compilation checks pass for `oak-codec`, `oak-task`, and `oak-audio`; `oak-worker` builds successfully.
- All targeted tests pass: 9 preview tests, 17 scope tests, 5 hardware-decoding tests, 20 effectchain tests, and 3 audio montage tests.
- IDE build validation succeeds. Validation was performed on Linux; Windows and macOS fixes should also be verified through their respective CI jobs and on-device testing.
