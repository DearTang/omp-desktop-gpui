# 32 · 语音输入：本地 Whisper 评估报告

> 日期：2027-01-02 · 范围：M4 语音输入评估（不打包模型，不替换系统语音默认）
> 结论先行：**保留系统 Speech 为默认；whisper.cpp 作为可选外部后端，本次只交付评估，实机基准通过后再接入。**

## 1. 现状（系统语音）

| 项 | 现状 | 证据 |
| --- | --- | --- |
| 引擎 | `my-gpui-kit` 的 `speech` feature：`SystemRecognizer`（Windows Speech 平台）`locale("zh-CN")`，`system_fallback(false)` | `desktop-gpui/src/welcome_view.rs:294-494` |
| 交互 | 输入栏麦克风按钮（新建会话与已开会话共用）、「正在聆听…」预览、`Final` 追加到草稿不自动发送 | `welcome_view.rs:496-554`、`:2082-2110` |
| 缺口 | 远程会话未隐藏麦克风；无设置开关；错误只体现在 tooltip 禁用；切会话不自动停 | 本次评估确认 |

## 2. 候选方案对比

| 方案 | 中文准确率 | 延迟 | 体积/分发 | 离线 | 依赖 |
| --- | --- | --- | --- | --- | --- |
| A. 系统 Speech（现状） | 一般（依赖系统中文语音包与识别服务） | 低 | 零 | 是 | Windows 语音包 |
| B. whisper.cpp（外部可执行 + ggml 模型） | 好（base 可用，small 更稳） | tiny/base CPU 近实时；small 约 1–2× 实时（依 CPU） | 可执行约 2–5 MB + 模型 tiny≈75MB / base≈142MB / small≈466MB；**不打包进安装包** | 是 | 用户提供 whisper.cpp 与模型路径（或后续下载器） |
| C. 云端 STT | 好 | 中 | 无 | 否 | 联网 + 隐私风险（不选） |

> 体积预算约束：`docs/30-perf-budget.md` 要求 release exe ≤ 76MB、安装包 ≤ 26MB，模型与可执行不得进包。

## 3. 本机探测（2027-01-02）

- `which whisper-cli whisper whisper-cpp`：未找到。
- `~/.cache/whisper`：不存在；`~/.omp` 下无 whisper 模型。
- 结论：本机无 whisper.cpp 与模型，**无法实测准确率/延迟**；本报告基于公开规格与架构分析，落地前需按 §5 做一次实机基准。

## 4. 推荐接入形态（达标后实施）

1. 设置项（`settings-fields.json` + `labels.json`）：
   - `general.voice.engine`：`system`（默认）/ `whisper`
   - `general.voice.whisperBin`：whisper.cpp 可执行路径（如 `whisper-cli.exe`）
   - `general.voice.whisperModel`：ggml 模型文件路径
2. 流程：`Microphone` 采集 PCM → 写临时 wav（`G:/tmp`/系统临时目录）→ `whisper-cli -m <model> -f <wav> -l zh -otxt`（argv 固定、不经 shell、超时 60s）→ 读取文本追加草稿 → 清理临时文件。
3. 回退：引擎设为 `system` 或 whisper 不可用（路径缺失/执行失败）时自动回退系统语音并提示一次。
4. 不做：模型/可执行打包进安装包；云端 STT；远程会话启用语音（远程隐藏麦克风）。

## 5. 判定标准（实机基准，未完成）

| 指标 | 门槛 |
| --- | --- |
| 中文短句字错率（10 条样本） | < 20%（base 模型） |
| 单句延迟（10 秒语音） | < 2 秒（base，CPU） |
| 峰值内存 | < 1 GB |
| 离线可用 | 断网可用 |

任一不达标 → 不接 whisper 后端，只保留系统语音。

## 6. 风险

- **录音管线**：kit `Microphone` 是否暴露原始 PCM 未验证；若不暴露，需要新增录音采集模块，属额外工程。
- **模型分发**：模型体积大，必须走"用户自备路径/可选下载"，不得进包。
- **许可**：whisper.cpp（MIT）与模型权重（MIT）允许分发，但需随包附带许可文本（若提供下载器）。
- **中文识别**：须选 multilingual 模型（`ggml-base.bin` 等），不可用 `.en` 版本。

## 7. 结论

- 本次交付：评估报告 + 系统语音缺口补强（远程隐藏、设置开关、错误内联、切会话自动停，见 `welcome_view.rs` 与设置页）。
- 后续（需实机基准通过后立项）：按 §4 接入 whisper.cpp 可选后端，模型与可执行不打包。
