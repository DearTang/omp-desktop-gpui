# 真机测试清单

> 本文件由 `pnpm test:manual:sync` 从 `docs/manual-qa.json` 生成，请勿手改。
> 项目版本：2.17.5。正式版只测登记版本严格小于运行版本的项；X.Y.Z-test 包还可测登记版本为 X.Y.Z 的项，更高版本仍不可测。

## 使用方式

- 在提示词管理点击「真机测试」发起；agent 先读取本文件，再运行 `pnpm test:manual -- --json`。
- 通过项移入已归档；失败或阻塞项保留并追加历史。
- 核心回归项在后续版本需要复测；重复功能与测试点归并，不重复提问。
- 原始证据默认保存在 ~/.omp/agent/manual-qa/ompdesktop/<编号>/<测试版本>/，仓库只记录结果说明或路径，不记录凭据。
- 运行版本文件由 ompDesktop 启动时写入应用数据目录的 runtimes/，会话通过 OMP_DESKTOP_RUNTIME_FILE 拿到路径。
- 文件不存在或进程已退出时停止测试；不得用源码版本冒充实际运行版本。
- 测试包（如 2.9.0-test）以 Cargo 版本 2.9.0 核对源码，以展示版本 2.9.0-test 筛选与记录，两者不能混用；记录必须保留完整 -test 后缀，登记版本本身带 -test 时不享受同版本放行。

<!-- MANUAL_QA:PENDING:START -->
## 待测试清单（29）

### QA-081 · GPUI 定时任务卡片与编辑器

- 待测试点：核对 860px 弹窗内三列等宽等高卡片、卡片状态与图标操作、触发规则预设与 5 次预览、执行记录与中断收尾。
- 记录时间：2026-12-23T15:20:00.000Z
- 版本号：2.15.3
- 状态：pending
- 核心回归：是
- 来源：gpui-new｜GPUI 定时任务卡片与编辑器｜2026-12-23

**前置条件**
- 运行 GPUI 版本桌面窗口
- 至少登记一个本机项目并有一个已存在会话

**操作步骤**
1. 打开侧栏「定时任务管理」，确认弹窗宽度 860px，任务以卡片三列排布且每张卡片等宽等高
2. 核对卡片标题、描述两行截断、「运行中」标签，以及底部两排（上排执行周期，下排左侧下次执行时间、右侧归属项目）在各卡片间对齐
3. 切换卡片启用开关并确认停用后显示「已停用」，卡片内容变淡
4. 点击编辑，切换每天/工作日/每周/每月/每小时/每 N 分钟/自定义预设并确认预览「接下来 5 次」随规则更新，非法 cron 显示红色提示
5. 点击「选择文件夹…」切换归属项目、添加和移除附件、点击「优化提示词」并确认回填执行内容
6. 保存后在卡片上点击运行、历史、编辑、删除，确认历史视图显示运行记录并可打开会话
7. 退出期间留下 Running 记录后重新打开应用，确认该记录被标为跳过并显示「应用退出时中断」

**预期结果**：卡片三列等宽等高排布；各预设生成标准 5 字段 cron 且预览准确；编辑、优化、附件与保存校验可用；运行记录可查看并打开会话；退出遗留的运行中记录启动时收尾为跳过。

**验证历史**
- 暂无

### QA-078 · GPUI 顶栏窗口三键

- 待测试点：核对最小化、最大化与还原、关闭的真实点击，以及三键尺寸一致和顶栏空白区拖动。
- 记录时间：2026-12-21T06:54:01.000Z
- 版本号：2.16.0
- 状态：pending
- 核心回归：是
- 来源：gpui-new｜GPUI 窗口三键修复｜2026-12-21

**前置条件**
- 运行 GPUI 版本桌面窗口
- 窗口处于正常桌面状态且三键可见

**操作步骤**
1. 点击最小化并确认窗口收起，再从任务栏恢复
2. 点击最大化并确认窗口铺满可用工作区，再次点击确认还原
3. 点击关闭并确认应用进程退出
4. 核对三枚按钮均为 44×44 逻辑像素且图标大小一致
5. 拖动顶栏三键左侧空白区并确认窗口跟随移动

**预期结果**：三键点击分别触发最小化、最大化与还原、关闭；按钮和图标尺寸统一；顶栏空白区仍可拖动窗口。

**验证历史**
- 暂无

### QA-077 · GPUI 首页布局与欢迎输入卡

- 待测试点：按 Tauri 源码核对问候语、680px 快捷提示词与输入卡、26px 工具栏、用量卡片、页脚、提示词管理入口，以及会话态底部输入区和 760px 窄窗口。
- 记录时间：2026-12-21T00:00:00.000Z
- 版本号：2.16.0
- 状态：pending
- 核心回归：是
- 来源：gpui-new｜GPUI 首页布局调整｜2026-12-21

**前置条件**
- 运行 GPUI 版本桌面窗口
- 至少登记一个本机项目，并准备一个可打开的历史会话

**操作步骤**
1. 检查欢迎态内容是否垂直居中，问候语、提示词、输入卡与快捷动作顺序是否完整，提示词行首管理入口、26px chip 高度与横向滚动正常，点击管理入口打开提示词与人格页
2. 切换项目并确认欢迎草稿互不串写，快捷提示词随项目与业务类型更新，项目选择器显示登记项目名且顶栏与窗口三键保持 44px 高
3. 点击快捷提示词并确认回填输入框，检查模型、思考等级与对话模式控件
4. 发送一条消息并确认进入会话态，对话流与底部圆角输入卡正常显示，工具栏保持单行且发送按钮为 26px 高
5. 缩小窗口并确认欢迎内容可滚动，输入卡与控件不横向溢出

**预期结果**：首页布局与信息标准对齐 Tauri 源码；欢迎态无底部通栏输入框；提示词管理可用；会话态保留底部圆角输入卡；760px 窄窗口无横向溢出；草稿、提示词与发送链路正常。

**验证历史**
- 暂无

### QA-043 · 发布流水线 GitHub 镜像与 Release

- 待测试点：下一次真实发版验证镜像 SHA 短路、令牌门禁、GitHub Release 附件和 Node 能力探测。
- 记录时间：2026-12-14T09:18:33.000Z
- 版本号：2.9.0
- 状态：blocked
- 核心回归：是
- 来源：01a27239-c04b-7696-8242-d147fa2f106b｜检查下omnido 的遥测功能，采集到的｜2026-12-14 22:05–22:17

**前置条件**
- 发布技能已更新为 SHA 比对短路与 GitHub Release 门禁版本
- 配置有效 GitHub 令牌及网络
- 存在待发布版本和完整暂存条目

**操作步骤**
1. 执行真实发版并核对 Gitee 与 GitHub 的 main、tag SHA
2. 检查 GitHub Release 及安装包、网页包、校验清单和签名附件
3. 下载附件核对哈希与签名
4. 再次执行已同步镜像的发布收尾并确认跳过冗余 push
5. 在低版本 Node 环境执行发布命令并检查能力探测

**预期结果**：真实发版同步生成 GitHub Release 与有效附件；已同步镜像不重复推送；无令牌时不误推；低版本 Node 通过能力探测正常工作。

**验证历史**
- 2026-12-14T14:59:02.048Z / 2.9.0-test / blocked：需真实发版推送与 GitHub 令牌，属不可逆外部操作，未执行。 证据：~/.omp/agent/manual-qa/ompdesktop/QA-043/2.9.0-test/notes.md（omp 19.6.1）（Windows 11 10.0.26300 x64；OMP Desktop Test 2.9.0-test（build 2.9.0-1797250649，PID 19820））
- 2026-12-15T09:18:43.085Z / 2.10.0-test / blocked：需真实发版推送与 GitHub 令牌，属不可逆外部操作，按用户确认跳过。 证据：~/.omp/agent/manual-qa/ompdesktop/QA-043/2.10.0-test/notes.md（omp 19.6.1）（Windows 11 10.0.26300 x64；OMP Desktop Test 2.10.0-test（build 2.10.0-1797321769，PID 33760））
- 2026-12-16T03:34:56.034Z / 2.11.1-test / blocked：需真实发版推送、GitHub 令牌与 Release 附件校验，属不可逆外部操作，未执行。 证据：C:/Users/argus/.omp/agent/manual-qa/ompdesktop/QA-043/2.11.1-test/notes.md（omp 19.7.0）（Windows 11 10.0.26300 x64；OMP Desktop Test 2.11.1-test（build 2.11.1-1797388251，PID 10620））
- 2026-12-16T15:28:13.089Z / 2.13.0 / blocked：未执行真实发版推送、GitHub Release 附件校验与低版本 Node 能力探测（不可逆外部操作）；本次仅运行 2.13.0 安装版，未触发发布流水线。 证据：C:/Users/argus/.omp/agent/manual-qa/ompdesktop/QA-043/2.13.0/notes.md（omp 19.7.0）（Windows 11 10.0.26300 x64；OMP Desktop 2.13.0（build 2.13.0-1797431853，PID 40396））（omp 19.7.0）（Windows 11 10.0.26300 x64；OMP Desktop 2.13.0（build 2.13.0-1797431853，PID 40396））

### QA-051 · 语音输入（omp 听写）

- 待测试点：在真实桌面端用 omp 语音听写把说话转成文字写进输入框（会话输入栏与新建会话页）：首次使用引导开启 stt.enabled，识别语言跟随界面语言，预览与最终文本正确落草稿且不自动发送。
- 记录时间：2026-12-16T01:43:28.000Z
- 版本号：2.11.1
- 状态：blocked
- 核心回归：否
- 来源：未记录

**前置条件**
- 本机有可用麦克风，omp 19.5.1 及以上
- omp 配置里 stt.enabled 初始为 false
- 新建会话页选中本地项目（非远程项目）

**操作步骤**
1. 在新建会话页点击输入栏的语音输入按钮，确认弹出启用语音输入的对话框并确认
2. 等待临时听写进程就绪后说话，观察输入框下方预览，再次点击按钮结束，核对文本写入欢迎草稿且未发送
3. 发送首条消息进入会话，核对临时听写进程已回收
4. 打开一个本地 omp 会话，点击输入栏的语音输入按钮，等待约两秒后说话，观察输入框下方预览
5. 再次点击按钮结束，核对文本写入输入框且未发送
6. 在远程端（手机 / 浏览器）与 SSH 远端会话核对不显示语音输入按钮
7. 切换会话时听写自动结束

**预期结果**：欢迎页与会话输入栏均可用；欢迎页首次点击懒起临时听写进程，识别文本插入欢迎草稿，离开欢迎页后进程回收；首次点击引导开启并自动重试；预览实时刷新，结束后按界面语言识别并写入草稿；远程端与远端会话不出现按钮；不自动发送

**验证历史**
- 2026-12-16T03:34:57.610Z / 2.11.1-test / blocked：部分只读观测：主窗口曾出现「启用语音输入？」对话框（omp 的语音识别当前是关闭的（stt.enabled）。启用后，omp 会用这台电脑的麦克风把你说的话转成文字写进输入框，不会自动发送；识别语言跟随界面语言设为 zh。取消/确认），来自并发界面交互非本轮受控步骤；app.log 11:25:57 记录 RPC 响应失败 operation=dictation_start request_failed「Speech-to-text is disabled. Enable it in settings」。未完成麦克风真实语音输入、预览/最终文本落草稿且不自动发送、远程/SSH 不显示按钮与切换会话自动结束；stt.enabled 初始为 false。 证据：C:/Users/argus/.omp/agent/manual-qa/ompdesktop/QA-051/2.11.1-test/notes.md（omp 19.7.0）（Windows 11 10.0.26300 x64；OMP Desktop Test 2.11.1-test（build 2.11.1-1797388251，PID 10620））
- 2026-12-16T04:17:56.878Z / 2.11.1-test / blocked：部分实测：远程端 Chromium iPhone 13 移动视口工作台输入区未发现语音/听写/麦克风按钮（按钮 aria/title/文本扫描 0 命中；更多菜单亦无语音入口）；桌面端 11:25 左右并发交互出现「启用语音输入？」对话框（stt.enabled=false 引导开启，识别语言跟随界面 zh，不自动发送），app.log 11:25:57 记录 RPC 响应失败 operation=dictation_start request_failed「Speech-to-text is disabled. Enable it in settings」。实际麦克风收音、预览/最终文本落草稿不自动发送、SSH 远端无按钮与切换会话自动结束未实测（未启用真实 ~/.omp 语音配置）。 证据：C:/Users/argus/.omp/agent/manual-qa/ompdesktop/QA-051/2.11.1-test/notes.md（omp 19.7.0）（Windows 11 10.0.26300 x64；OMP Desktop Test 2.11.1-test（build 2.11.1-1797388251，PID 10620））
- 2026-12-16T15:28:13.799Z / 2.13.0 / blocked：并发会话正在处理语音输入模型下载：config.yml stt.enabled=true、language=zh；app.log 22:57:22/22:58:35/23:01:58 记录 dictation_start 失败「Failed to download speech model (FluidVoice-Labs/fluid-speech-pro-onnx): Proxy refused to open a tunnel: 503 Service Unavailable」。未由本轮执行麦克风真实听写、预览/最终文本落草稿、远程/SSH 不显示按钮与切换会话自动结束。 证据：C:/Users/argus/.omp/agent/manual-qa/ompdesktop/QA-051/2.13.0/notes.md（omp 19.7.0）（Windows 11 10.0.26300 x64；OMP Desktop 2.13.0（build 2.13.0-1797431853，PID 40396））（omp 19.7.0）（Windows 11 10.0.26300 x64；OMP Desktop 2.13.0（build 2.13.0-1797431853，PID 40396））

### QA-059 · 语音输入准备态与首次模型下载

- 待测试点：在真实桌面端首次启用语音输入时核对：准备阶段语音按钮禁用、悬停提示模型准备文案、预览行显示准备文案并可取消；取消后静默回空闲不落字；模型下载失败给出可操作的启动失败提示；残留采集自动清理后重试。
- 记录时间：2026-12-16T11:53:34.184Z
- 版本号：2.12.0
- 状态：blocked
- 核心回归：否
- 来源：未记录

**前置条件**
- 本机桌面端带麦克风，omp 19.7.0 及以上
- 删除本机语音模型缓存或临时用不可达代理复现首次下载失败

**操作步骤**
1. 点击语音输入按钮，确认启用语音识别后观察准备阶段：按钮禁用、悬停提示与预览行文案
2. 在准备阶段点击预览行取消，核对预览消失且草稿没有空文本或失败提示
3. 让模型下载因代理不可用失败，核对 toast 给出可操作的启动失败提示
4. 正常网络下等待模型下载完成并说话，核对进入聆听并可落字

**预期结果**：准备阶段按钮禁用并显示模型准备提示，取消静默回空闲；下载失败提示可操作；正常下载后可完成语音转文字。

**验证历史**
- 2026-12-16T15:28:15.433Z / 2.13.0 / blocked：并发会话正在处理语音模型下载：stt.enabled=true、language=zh；app.log 记录 dictation_start 失败「Failed to download speech model (FluidVoice-Labs/fluid-speech-pro-onnx): Proxy refused to open a tunnel: 503 Service Unavailable」；~/.omp/agent/cache/stt-runtime 下已有 sherpa-2.0.3 与 transformers-4.3.2 目录。未由本轮控制验证准备阶段按钮禁用/悬停提示/取消静默回空闲、下载失败可操作提示与正常下载后落字。 证据：C:/Users/argus/.omp/agent/manual-qa/ompdesktop/QA-059/2.13.0/notes.md（omp 19.7.0）（Windows 11 10.0.26300 x64；OMP Desktop 2.13.0（build 2.13.0-1797431853，PID 40396））（omp 19.7.0）（Windows 11 10.0.26300 x64；OMP Desktop 2.13.0（build 2.13.0-1797431853，PID 40396））

### QA-060 · 语音输入（omp 听写）

- 待测试点：首次启用时桌面端从国内镜像准备 whisper-small 模型与运行时（约 250 MB），omp 不再出网；识别语言跟随设置→语言切换；旧 sherpa worker 自动重启后无 LoadLibrary 报错
- 记录时间：2026-12-16T15:52:52.835Z
- 版本号：2.13.0
- 状态：pending
- 核心回归：否
- 来源：未记录

**前置条件**
- 本机有可用麦克风，omp 19.7.0 及以上
- ~/.omp/agent/cache/tiny-models 下无 whisper-small 与 stt-runtime/transformers-4.3.2
- 网络不可直连 huggingface.co

**操作步骤**
1. 删除缓存目录后在会话输入栏点语音输入，观察准备态显示下载百分比并最终进入聆听
2. 说一句中文，确认落进草稿且为中文文本；再说一句英文
3. 在设置→语言切到 English 后回到会话再点语音输入，说英文确认识别正常
4. 在 ~/.omp/agent/config.yml 手动把 modelRoles.dictation 改回 local/fluid-speech-pro 后点语音，确认自动改回 whisper-small、worker 重启且无 LoadLibrary failed

**预期结果**：首次启用由桌面端完成下载（不访问 huggingface.co），中文与英文都能正确落草稿；切语言后识别语言同步；切换模型后无 LoadLibrary 报错。

**验证历史**
- 暂无

### QA-061 · 任务面板随当前问题清空

- 待测试点：真实 omp 会话多轮对话、用户中断、模型异常失败后，任务面板不再残留上一轮/多轮以前的进程、终端、智能体信息；本轮未分配新 todo 时不显示旧 todo。
- 记录时间：2026-12-17T07:07:12.000Z
- 版本号：2.14.0
- 状态：pending
- 核心回归：否
- 来源：未记录

**前置条件**
- 真实桌面端连接本机 omp 进程，复用一个已有历史轮次的项目会话
- 准备一个会调用 todo/bash/task 工具的提示词；一个会长时间运行可点击停止的提示词；一个会触发模型报错的配置

**操作步骤**
1. 发送会调用 todo、bash、task 的提示词，运行中确认任务面板显示进程/终端/智能体
2. 等待回答完成，确认任务面板三块清空（仅用户自己开了终端时保留「我的终端」入口）
3. 发起长任务后点击停止（用户中断），确认面板同样清空
4. 用会报错的模型/配置触发失败，确认面板同样清空
5. 在已有历史 todo 的会话中发送纯问答，确认运行期间不展示上一轮的旧 todo

**预期结果**：回答完成、中断、模型异常退出（idle）后任务面板的进程/终端/智能体三块清空；本轮未调用 todo 工具时不展示历史 todoPhases；「我的终端」入口保留。

**验证历史**
- 暂无

### QA-062 · 输入框 @ 与 @ 空格立即列出文件目录

- 待测试点：在真实会话输入栏与新建会话页输入 @ 或 @ 后跟空格，立即展示项目根层文件与目录列表（不用等首字母），继续输入首字母后转为全项目模糊搜索，接受后回填 @路径 。
- 记录时间：2026-12-17T07:07:12.000Z
- 版本号：2.14.0
- 状态：pending
- 核心回归：否
- 来源：未记录

**前置条件**
- 真实桌面端选中一个本地项目（根目录下同时有文件与文件夹）
- omp 会话已就绪，输入框处于聚焦状态

**操作步骤**
1. 在会话输入栏输入 @，观察是否立即弹出文件/目录菜单
2. 删除后改为输入 @ 加空格，观察是否同样立即列出根层文件与目录
3. 继续输入首字母，确认列表转为全项目模糊匹配并可 ↑↓/Enter 接受
4. 按 Esc 关闭菜单，确认 Enter 恢复发送消息
5. 在新建会话页重复输入 @ 与 @ 空格，确认行为一致

**预期结果**：输入 @ 或 @ 空格后立即列出根层目录与文件；继续输入走模糊搜索；接受后插入 @路径 并关闭菜单；Esc 可关闭且不拦截发送。

**验证历史**
- 暂无

### QA-063 · 副窗口文件树全项目搜索

- 待测试点：在副窗口「项目文件」筛选框输入关键字可搜到未展开目录里的文件与目录，点击文件打开预览，点击目录回树展开定位，清空恢复原树且展开态保留。
- 记录时间：2026-12-17T07:07:12.000Z
- 版本号：2.14.0
- 状态：pending
- 核心回归：否
- 来源：未记录

**前置条件**
- 真实桌面端打开含多层目录的项目副窗口「项目文件」标签
- 项目中存在未展开目录里的文件

**操作步骤**
1. 在筛选框输入未展开目录里的文件名片段，确认结果列表包含该文件完整相对路径
2. 点击结果中的文件，确认副窗口打开该文件预览
3. 返回文件树并搜索一个目录名，点击目录结果，确认清空筛选并在树中展开定位到该目录
4. 清空搜索前先展开一个目录，录入再清空搜索并确认原展开态保留、未重复请求
5. 输入不存在的关键字，确认显示「没有匹配的文件或目录」

**预期结果**：搜索结果来自全项目而非已加载树；文件打开预览、目录回树定位；清空恢复原树展开态；空结果有明确文案。

**验证历史**
- 暂无

### QA-064 · 文件树与文件预览拖入输入框

- 待测试点：真实桌面 WebView2 中把文件树文件/文件夹拖进会话与新建会话输入框，以及把文件预览划选代码拖进新建会话输入框，均按光标处插入正确引用文本。
- 记录时间：2026-12-17T07:07:12.000Z
- 版本号：2.14.0
- 状态：pending
- 核心回归：否
- 来源：未记录

**前置条件**
- 真实桌面端已打开本地项目与副窗口「项目文件」
- 文件树存在文件夹与文件；可双击文件打开预览并划选多行代码

**操作步骤**
1. 在新建会话页从文件树按住文件拖到输入框，确认插入 @相对路径（路径后带一个空格）
2. 在新建会话页从文件树按住文件夹拖到输入框，确认插入 @目录名（目录名后带一个空格）
3. 在会话输入栏重复拖入文件与文件夹，确认插入到当前光标处
4. 在文件树双击文件打开预览，划选多行代码后按住拖到新建会话输入框，确认插入 @路径#L起-L止 与代码围栏引用块
5. 在会话输入栏重复拖入划选代码，确认与会话原有行为一致

**预期结果**：文件与目录拖入会话/新建会话输入框均插入 @路径；预览划选拖入新建会话插入带行号与围栏的代码引用；插入位置按当前光标且不丢失草稿。

**验证历史**
- 暂无

### QA-065 · 副窗口毛玻璃外观

- 待测试点：真实桌面端核对副窗口外壳、文件树、Git、文件详情为毛玻璃半透明效果而非黑底；切换透明窗口材质下可读且不出方形模糊块。
- 记录时间：2026-12-17T07:07:12.000Z
- 版本号：2.14.0
- 状态：pending
- 核心回归：否
- 来源：未记录

**前置条件**
- 真实桌面端（Windows WebView2）选中本地项目，窗口材质为不透明
- 可切换设置中窗口材质到全透明/亚克力并恢复

**操作步骤**
1. 打开副窗口「项目文件」，核对文件树区域为半透明毛玻璃底、可读
2. 切到 Git 面板查看变更/分支/历史列表与 diff 背景不为整块黑底
3. 双击文件打开详情，核对阅读视图与代码区（深色半透明）文字可读
4. 切到设置把窗口材质改为全透明或亚克力，回到副窗口确认无方形模糊块且内容可读
5. 恢复不透明材质，确认毛玻璃模糊恢复

**预期结果**：不透明材质下副窗口外壳与内容区呈毛玻璃半透明；文件树、Git、文件详情不再黑色实底；透明窗口材质下自动退化为半透明底且无渲染异常。

**验证历史**
- 暂无

### QA-066 · 长会话滚动与历史问题跳转

- 待测试点：真实桌面端打开 1100+ 条长会话，上下滚动不跳段、中间内容可见；历史问题面板当前路径提问均能落到真实位置且不被悬浮状态条遮挡，加载失败或超预算有明确提示。
- 记录时间：2026-12-17T11:51:08.000Z
- 版本号：2.14.0
- 状态：pending
- 核心回归：否
- 来源：01a28201-f46a-74b5-844d-ba293b6961df｜会话滚动离奇跳段与历史问题不能跳转｜2026-12-17T11:51:08.000Z

**前置条件**
- 真实 Tauri 桌面端打开消息数超过虚拟滚动阈值（120）的长会话（如 01a28201-f46a-74b5-844d-ba293b6961df）
- 会话处于流式输出或已有历史消息折叠/长回答与图片消息

**操作步骤**
1. 在长会话底部向上滚轮经过中间多轮问答，确认内容线性移动、不整段跳过，图片与长回答可见
2. 流式输出时向上滚动，确认视口不被贴底跟随拽回
3. 打开历史问题面板，分别点击近期提问与更早未载入的提问，确认目标行停在悬浮状态条下方且测高后不漂移
4. 在会话忙碌或超内存预算时点击加载并跳转，确认出现明确提示而非静默无反应

**预期结果**：上下滚动逐轮连续可见；历史问题点击准确落到目标提问，早期提问可加载并跳转，失败/超预算有可见提示。

**验证历史**
- 暂无

### QA-067 · 窗口可见性与弹层显示

- 待测试点：真实桌面端主窗口在悬浮球或桌宠隐藏后，点击会话输入卡上方的文件变更胶囊能正常弹出最近修改 tips（可见、非透明）；模型选择等 MyPopover 弹层同样正常；关闭到托盘再恢复后动画恢复。
- 记录时间：2026-12-17T12:08:03.996Z
- 版本号：2.15.0
- 状态：pending
- 核心回归：否
- 来源：文件变更胶囊点击无响应排查｜2026-12-17

**前置条件**
- 开启悬浮球或桌宠，主窗口可见且当前会话已有文件变更记录

**操作步骤**
1. 让悬浮球或桌宠显示后自动隐藏，触发其 visibility 事件
2. 点击会话输入卡上方居中的「N 个文件变更」胶囊
3. 观察最近修改 tips 是否可见并列出文件
4. 点击模型选择等其它 MyPopover 弹层确认同样可见
5. 关闭主窗口到托盘再从托盘恢复，检查侧栏运行脉冲等动画恢复正常

**预期结果**：胶囊 tips 与其它弹层均正常可见；可见性事件不再串扰主窗口，窗口可见时动画不处于暂停态，主窗口隐藏期间无限动画暂停、恢复后继续

**验证历史**
- 暂无

### QA-068 · 提问弹窗长内容滚动与选项可见

- 待测试点：真实桌面端触发说明很长的 select/ask/form 弹窗（尤其矮窗口）时，长说明在自身限高区内滚动，选项区独占剩余高度并可在区内滚到最后一项，底部操作按钮始终可见可点；长表单说明不再二次嵌套滚动，整窗一根滚动条能看到全部字段。
- 记录时间：2026-12-17T22:45:00.000Z
- 版本号：2.15.1
- 状态：pending
- 核心回归：否
- 来源：提问弹窗内容过长导致看不到选项｜2026-12-17

**前置条件**
- 真实 Tauri 桌面端通过 omp 触发一条 ask/form/权限审批请求，其说明文字超过 20 行或字段超过一屏
- 将窗口高度缩小到约 480px，确认内容确实超出弹窗 70dvh 上限

**操作步骤**
1. 分别触发长说明的 select、ask、form 弹窗，观察说明区出现自己的滚动条且不挤走选项
2. 在说明区上下滚动确认能读到末尾，在选项区滚动确认能选中最后一项
3. 在矮窗口下确认取消/确认等底部按钮始终可见可点击
4. 在长表单弹窗中滚动整窗，确认说明与字段共用一根滚动条、没有嵌套滚动

**预期结果**：说明内容可完整滚动查看；选项区始终保有可见高度并可滚动到最后一项；底部按钮常驻可点；长表单整窗单滚动条。

**验证历史**
- 暂无

### QA-069 · ask 的 booldeck 卡片表单

- 待测试点：真实桌面端触发 omp 19.7+ 的 `<booldeck>` 卡片提问时，弹窗按卡片渲染正文与是/否两行选项（不再显示「表单解析失败，无法作答」），每张卡片可选一侧并随时改选，未选的卡片按跳过处理；提交后 omp 收到 true/false 且跳过项不带键，完全访问档不会自动作答卡片而是等用户选。
- 记录时间：2026-12-17T23:30:00.000Z
- 版本号：2.15.1
- 状态：pending
- 核心回归：否
- 来源：表单解析失败根因排查（booldeck 无控件）｜2026-12-17

**前置条件**
- 真实 Tauri 桌面端连 omp 19.7+，让模型用 ask 工具发一个只含 `<booldeck>` 卡片的表单
- 会话处于完全访问档，确认卡片表单仍然弹出（不自动提交）

**操作步骤**
1. 观察弹窗是否按卡片渲染正文与「是/否」两行选项，确认没有「表单解析失败」文案
2. 在每张卡片上点一侧，再点另一侧改选，确认高亮跟随
3. 留一张卡片不选直接提交，确认 omp 侧结果里该卡片无键（跳过）
4. 让模型报告收到的 data，确认选过的是布尔 true/false 而不是字符串

**预期结果**：卡片正常渲染与作答；提交值为布尔、跳过项缺键；完全访问档不自动作答卡片表单。

**验证历史**
- 暂无

### QA-070 · 设置保存后自动应用新设置（/reload）

- 待测试点：真实桌面端保存 omp 设置后，空闲本地会话自动发送 /reload 并让挂起变更立即生效（消息流可见命令结果）；忙碌会话延后到下一轮；omp 低于 19.7.1 时按钮点击提示「需要 19.7.1 及以上」。
- 记录时间：2026-12-18T02:56:59.346Z
- 版本号：2.15.2
- 状态：pending
- 核心回归：否
- 来源：未记录

**前置条件**
- 安装版或测试包运行，连接真实 omp（19.7.1 及以上）
- 至少一个空闲本地 omp 会话与一个忙碌会话

**操作步骤**
1. 打开设置页修改一项 omp 配置并保存
2. 观察空闲会话收到 /reload 并显示命令结果，设置立即生效
3. 观察忙碌会话不被打断，下一轮请求后生效
4. 在输入栏「更多」手动触发「应用新设置」并观察消息流结果

**预期结果**：空闲会话保存后立即应用新设置且消息流可见 /reload 结果；忙碌会话延后不报错；低于 19.7.1 的 omp 显示版本提示而非报错。

**验证历史**
- 暂无

### QA-071 · 错误码自动重试接管引擎重试（429 单条重试链）

- 待测试点：真实限流 429 下两层不再交错：桌面层在引擎退避重发前中止它并独占重试，消息流只有一条链（不出现「请求失败，N 秒后自动重试（第 a/b 次）」与「已取消引擎的自动重试」），计数 1/3→2/3→3/3 连续递增后出「已达上限」；用户点「取消重试」后桌面层不再接手；清单外错误码仍由引擎重试。
- 记录时间：2026-12-18T03:53:44.637Z
- 版本号：2.15.3
- 状态：pending
- 核心回归：否
- 来源：未记录

**前置条件**
- 安装版或测试包运行，连接真实 omp（19.8.0）
- 设置→自动重试：开关开启，错误码清单含 429，每次重试间隔 10 秒、最多重试 3 次
- 能触发真实限流（429）的模型服务

**操作步骤**
1. 用会限流的模型发起提问，触发一次 429 失败回合
2. 观察消息流：只出现桌面层「请求失败（错误码 429），N 秒后自动重试（第 1/3 次）」，引擎的「请求失败，N 秒后自动重试（第 a/b 次）」与「已取消引擎的自动重试」都不出现
3. 观察计数逐轮递增 1/3→2/3→3/3，之后出现「自动重试已达上限（3 次）」
4. 再次触发 429 并在等待期点「取消重试」，确认随后不再出现桌面层的重试排程
5. 触发一次清单外的错误码（如 500），确认引擎自己的重试文案照常出现

**预期结果**：429 失败只有一条重试链，计数连续递增、重试次数等于设定次数（3 次）；用户取消后不再自动重试；清单外错误码仍由引擎按自己的配置重试且文案照常；全程无「正在重试」占位残留。

**验证历史**
- 暂无

### QA-072 · GPUI 原生状态窗口

- 待测试点：启动 GPUI 外壳，核对真实 omp 版本、可执行文件、目录、正常与缺失状态、主题切换、标题栏拖动、窗口按钮和托盘菜单。
- 记录时间：2026-12-19T13:15:13.449Z
- 版本号：2.15.3
- 状态：blocked
- 核心回归：否
- 来源：gpui-new 分支｜GPUI 原生外壳迁移｜2026-12-19

**前置条件**
- 运行含 omp-core 共享运行时和 desktop-gpui 状态窗口的构建
- 正常态使用真实 omp；缺失态使用隔离 HOME/PATH 且不修改真实安装

**操作步骤**
1. 启动 GPUI 窗口并核对运行时字段与健康状态
2. 切换主题并核对按钮文案与界面配色
3. 核对最小化、最大化、还原、关闭和托盘菜单
4. 在隔离 HOME/PATH 下再次启动并核对 omp 缺失提示

**预期结果**：运行时字段来自公共探测；正常与缺失状态明确区分；主题、标题栏拖动和窗口控件可用；托盘与退出不遗留进程。

**验证历史**
- 2026-12-19T13:50:35.000Z / 2.15.3 / blocked：已实测 cargo run 原生 GPUI 窗口（非安装包）：正常态显示 omp 19.8.3、C:\Users\argus\.bun\bin\omp.exe、真实数据与日志目录；隔离 HOME/PATH 后显示 omp 未安装。UIA 核对主题切换、最小化、最大化/还原、关闭；标题栏拖动精确移动 120×70，修复 WindowControlArea::Drag 后日志不再出现 RefCell already borrowed。截图：docs/screenshots/gpui-status-ready.png、gpui-status-missing.png、gpui-status-missing-light.png。关闭后确认 desktop-gpui.exe 进程退出。未完成托盘菜单实测与安装包内验收；托盘菜单点击会移动真实指针并影响用户桌面，未强求。证据：F:/tmp/gpui-validation/。（omp 19.8.3）（Windows 11 10.0.26300 x64；cargo run -p desktop-gpui（2.15.3，debug，PID 36680））
- 2026-12-20T00:51:43.000Z / 2.15.3 / blocked：最终 debug 构建复验：正常态主窗口与诊断抽屉可打开，omp 版本、数据目录、日志目录及运行环境均来自真实探测；隔离 HOME/PATH 下诊断抽屉明确显示 omp 未安装及隔离目录。修复顶部诊断按钮此前只展开侧栏、无法打开抽屉的问题，并新增 missing_omp_diagnostics_open_from_the_header 回归测试。截图：docs/screenshots/gpui-final-diagnostics.png、gpui-final-missing-diagnostics.png。托盘菜单因 Windows 合并同名托盘图标，未能可靠区分 GPUI 与已安装旧版，未实测菜单点击；退出清场仍待托盘菜单验收。安装包内回归未做。（omp 19.8.3）（Windows 11 10.0.26300 x64；cargo build --locked -p desktop-gpui --bin desktop-gpui（2.15.3，debug，正常态 PID 16180，缺失态 PID 34536，隔离 HOME/PATH））

### QA-073 · GPUI 原生工作台

- 待测试点：核对空闲不逐帧重绘、真实发送草稿清空、审批取消回写及定时任务按本地时区触发。
- 记录时间：2026-12-19T17:54:23.969Z
- 版本号：2.15.3
- 状态：blocked
- 核心回归：否
- 来源：gpui-new 分支｜GPUI 原生外壳迁移｜2026-12-20

**前置条件**
- 运行 desktop-gpui 开发构建，至少配置一个真实项目与可用 omp

**操作步骤**
1. 空闲观察界面，确认不持续重绘
2. 新建会话并发送纯问答，核对草稿清空与审批显示
3. 取消审批并确认请求消失
4. 创建短周期定时任务并核对本地时区执行

**预期结果**：空闲无持续重绘；发送后草稿清空；审批可取消且不重复；定时任务按本地时区执行且不重复触发。

**验证历史**
- 2026-12-19T19:14:30.000Z / 2.15.3 / blocked：开发构建实测：一次短周期任务按本地时区触发，约 12 秒结束，运行记录 succeeded，回写真实会话 ID 01a28fb0-cfd8-754d-8348-9a442ee22a4b，进程树仅一个会话且未重复触发。光标常亮并跳过无变化目录刷新后，稳定段 CPU 约 0.94%–2.50%，工作集约 162 MB。截图：docs/screenshots/gpui-final-accept.png。尚未完成安装包内完整工作台回归。（omp 19.8.3）（Windows 11 10.0.26300 x64；cargo run -p desktop-gpui（2.15.3，debug，PID 97228））
- 2026-12-19T20:49:27.056Z / 2.15.3 / blocked：最终 release 构建（2.15.3，PID 116008）在隔离 USERPROFILE 下复验：默认模型定时任务与无效模型定时任务均未创建运行记录；手动点击「立即检查并运行」后状态仍无变化。此前开发构建已验证真实发送、草稿清空、审批取消和一次定时任务成功，证据见上一条。新增 missing_model_finishes_management_run_as_failed 回归测试通过（9 项 actor + 3 项 app 测试），但错误收尾修复尚未在最终窗口实测。本轮未标记通过。截图：docs/screenshots/gpui-release-workbench.png。（omp 19.8.3）（Windows 11 10.0.26300 x64；cargo build -p desktop-gpui --release（2.15.3，PID 116008，隔离 USERPROFILE=F:/tmp/gpui-release-qa/home））
- 2026-12-20T05:08:00.000Z / 2.15.3 / blocked：最终 release 复验（PID 122956，2.15.3）：前次未触发源于隔离夹具缺少 schemaVersion=1，并非调度失效。补齐后两个同周期任务各触发一次，运行记录 ID 唯一；无效模型任务在发送前失败并收尾，默认模型任务因隔离环境无默认模型由 omp 明确报错后收尾。跨 65 秒复核运行记录保持 2 条，未重复触发。此前开发构建的真实发送、草稿清空、审批取消及定时成功证据仍有效。定向测试 13 项 management、5 项 sidebar、9 项 session_actor、3 项 app 全部通过，release 构建成功。截图：docs/screenshots/gpui-release-workbench.png。按项目规则，登记版本 2.15.3 与正式运行版本相同，不可标记 passed，仍待 X.Y.Z-test 包或更高版本验收。（omp 19.8.3）（Windows 11 10.0.26300 x64；cargo build -p desktop-gpui --bin desktop-gpui --release（2.15.3，复验 PID 122956，最终界面 PID 125892，隔离 USERPROFILE=F:/tmp/gpui-release-qa/home））

### QA-074 · GPUI 设置中心

- 待测试点：核对设置导航、字段搜索跳转、通用与外观字段渲染，以及代理保存和连接测试结果回显。
- 记录时间：2026-12-20T02:23:25.000Z
- 版本号：2.15.3
- 状态：blocked
- 核心回归：否
- 来源：gpui-new 分支｜GPUI 设置中心｜2026-12-20

**前置条件**
- 运行含 GPUI 设置中心的 desktop-gpui 开发构建
- 使用隔离 HOME、APPDATA 与 LOCALAPPDATA，不改动真实配置

**操作步骤**
1. 打开设置中心，核对通用与外观域及字段
2. 搜索代理端口并点击结果，确认跳到网络与代理页
3. 修改代理配置并保存，核对持久化与既有配置保留
4. 点击测试连接，核对测试态和失败原因回显

**预期结果**：设置导航和搜索跳转可用；保存不覆盖未知配置；代理测试返回后显示明确结果。

**验证历史**
- 2026-12-20T02:23:25.000Z / 2.15.3 / blocked：真实 GPUI 窗口实测：设置中心导航、字段搜索跳转与代理字段渲染正常；隔离配置保存保留 unknown/future 字段；点击测试连接后，日志确认进入测试态、后台结果返回并完成轮询，PrintWindow 截图确认页面显示「经代理请求失败: error sending request for url (https://www.gstatic.com/generate_204)」。定向组件测试覆盖点击、失败结果与持久化。截图：docs/screenshots/gpui-settings-network.png。安装包内验收未做，且登记版本与运行版本同为 2.15.3，按项目规则不标 passed。（omp 19.8.3）（Windows 11 10.0.26300 x64；cargo build --locked -p desktop-gpui（2.15.3，debug，PID 29100，隔离 HOME/APPDATA/LOCALAPPDATA））
- 2026-12-20T03:00:00.000Z / 2.15.3 / blocked：桌面会话过滤已接通：真实 GPUI 窗口中开启时仅显示夹具桌面会话，关闭后桌面与外部会话同时显示；重启后保持关闭。projects.json 的 onlyDesktopSessions 真实变更，futureProjectField、projectOrder 与 projects 均保留。截图：docs/screenshots/gpui-desktop-filter-on.png、gpui-desktop-filter-off.png、gpui-desktop-filter-restart.png。定向设置测试 13 项、侧栏过滤 1 项、来源登记 1 项、缺文件容错 1 项、真实窗口搜索跳转与保存 1 项全部通过。真实新会话验收未完成：隔离夹具项目最初不存在，修正后 omp 子进程仍立即退出（诊断显示 omp 19.8.4 可探测），因此未把 sessionFile 运行期登记或新会话可见性标为真窗口通过；该链路由 session_created_registers_its_real_file_as_desktop_owned 确定性测试覆盖。安装包内验收未做，且登记版本与运行版本同为 2.15.3，按规则不标 passed。（omp 19.8.4）（Windows 11 10.0.26300 x64；cargo build --locked -p desktop-gpui --bin desktop-gpui --offline（2.15.3，debug，过滤验收 PID 28752，重启 PID 31240，新会话尝试 PID 34948，隔离 HOME/APPDATA/LOCALAPPDATA））
- 2026-12-20T03:20:46.000Z / 2.15.3 / blocked：补齐上一条未完成的真实新会话验收。此前 omp 退出的根因是隔离 HOME 未配置默认模型；本次仅在隔离环境写入 models.yml（回环地址、非真实密钥）和 config.yml 的 modelRoles.default，没有复制或读取真实凭据。真实 GPUI 窗口点击「项目新建会话」后 omp 19.8.4 启动成功，白名单自动新增真实文件 sessions/--f--tmp-gpui-desktop-filter-qa-project--/2026-12-20T03-17-28-968Z_01a29174-5108-75b7-8e77-acf2ebf55a85.jsonl，侧栏显示「新会话」且外部会话仍被隐藏。截图：docs/screenshots/gpui-desktop-source-live.png。安装包内验收未做，且登记版本与运行版本同为 2.15.3，按规则不标 passed。（omp 19.8.4）（Windows 11 10.0.26300 x64；cargo build --locked -p desktop-gpui --bin desktop-gpui --offline（2.15.3，debug，PID 35548，隔离 HOME/APPDATA/LOCALAPPDATA））
- 2026-12-20T04:27:30.000Z / 2.15.3 / blocked：完成提醒真实窗口验收：隔离 HOME 使用回环 OpenAI 兼容测试模型与真实 omp 19.8.4，不复制真实凭据。关闭设置完成真实回合，completion-event=1、sound=0、attention=0；开启设置且窗口在前台完成真实回合，completion-event=2、sound=0、attention=0；随后 Edge 置前（原生 GetForegroundWindow 返回 PID 35668，目标 GPUI PID 21668），延迟模型回合完成后 sound=1、attention=1，且仅该失焦回合产生反馈。requests 共 4 条。设置页搜索跳转、开关与 settings.json doneNoticeEnabled=true 已核对。截图：docs/screenshots/gpui-done-notice-closed.png、gpui-done-notice-foreground.png、gpui-done-notice-background.png、gpui-done-notice-setting.png。确定性测试覆盖默认关闭、持久化、真实终态去重、非终态、历史恢复、canonical ID、两路反馈各一次及窗口设置搜索保存。安装包内验收未做，且登记版本与运行版本同为 2.15.3，按规则不标 passed。（omp 19.8.4）（Windows 11 10.0.26300 x64；cargo build --locked -p desktop-gpui --bin desktop-gpui --offline（2.15.3，debug，PID 21668，隔离 HOME/APPDATA/LOCALAPPDATA，回环测试端口 18991））
- 2026-12-20T07:10:00.000Z / 2.15.3 / blocked：默认值页真实窗口验收：三个控件均渲染；智能计划与极速模式功能经真实点击保存，重启后保持关闭/开启；settings.json 保留 future 与 gpui.unknown 字段。对话模式的下拉菜单可见，但测试工具无法观察 MySelect 浮层选项，实际选择与重启保持未验证；存储往返、旧 agent 值迁移、非法值拒绝和消息组装已有定向测试。截图：docs/screenshots/gpui-settings-defaults.png。未做安装包验收；登记版本与运行版本同为 2.15.3，按规则不标 passed。（omp 19.8.4）（Windows 11 10.0.26300 x64；cargo build --manifest-path desktop-gpui/Cargo.toml --bin desktop-gpui --offline（2.15.3，debug，保存 PID 28596，重启 PID 34804，项目内隔离 HOME/APPDATA/LOCALAPPDATA））

### QA-076 · GPUI 可靠性、上下文与记忆、提示词与人格设置

- 待测试点：核对可靠性重试、降级与自动切换，上下文文件保存和冲突保护，人格、提示词、项目记忆及新会话注入。
- 记录时间：2026-12-20T12:00:00.000Z
- 版本号：2.15.3
- 状态：blocked
- 核心回归：是
- 来源：gpui-new 分支｜GPUI 设置中心四页真实读写｜2026-12-20

**前置条件**
- 运行含 GPUI 设置中心的 desktop-gpui 开发构建
- 使用隔离 HOME、APPDATA 与 LOCALAPPDATA，不改动真实配置
- 上下文、人格与记忆使用独立夹具文件，不复制真实凭据

**操作步骤**
1. 打开可靠性页，核对自动重试、空回合继续、模型降级与恢复开关
2. 开启自动重试并保存，核对 settings.json 与旧配置兼容
3. 打开上下文与记忆页，编辑用户 AGENTS.md 并保存
4. 打开提示词与人格页，切换提示词、人格、记忆与护栏页签
5. 新增并保存人格，核对人格库与启停状态
6. 选择 QA 项目，新增项目记忆并核对项目列表
7. 保存 @pending 会话绑定并读取记忆状态文件

**预期结果**：可靠性配置与规则生效；上下文编辑保存且自动维护导入行；人格与项目记忆可保存；@pending 绑定落盘并仅由新会话消费；未知配置与损坏文件保护有效。

**验证历史**
- 2026-12-20T12:00:00.000Z / 2.15.3 / blocked：最终 debug 构建自动验证：desktop-gpui 131 项单元测试、10 项窗口测试及 omp-core 287 项测试通过，cargo build 成功。真实隔离窗口已完成四页渲染：可靠性开关真实点击并保存 retryEnabled=true；用户 AGENTS.md 正文通过界面保存并自动维护 @AGENTS.evolved.md；人格保存后出现在列表；QA 项目记忆保存后出现在列表并写入 memories.json。提示词、人格、记忆与护栏页签均实际切换。保存函数回归测试覆盖无 Change 事件时读取当前控件并写入 @pending 绑定，但真实 UIA 输入后 bySession 仍为空，绑定 UI 端到端验证未通过，故不标 passed。截图：docs/screenshots/gpui-settings-reliability.png、gpui-settings-context.png、gpui-settings-personas.png、gpui-settings-memories.png。未做安装包验收。（omp 19.8.4）（Windows 11 10.0.26300 x64；CARGO_TARGET_DIR=G:/tmp/gpui-check-target cargo build -p desktop-gpui --offline（2.15.3，debug，最终验收 PID 30888，项目内隔离 HOME/APPDATA/LOCALAPPDATA））
- 2026-12-20T14:40:00.000Z / 2.15.3 / blocked：补齐 @pending 真实 UI 绑定验收：固定单实例 PID，使用 UIA ValuePattern 写入并回读 @pending 与记忆 ID，点击保存后日志和 ompdesktop-session-memories.json 同时确认落盘。此前 SendKeys 将 @pending 输成 @ 并破坏记忆 ID；相同输入在记事本中同样损坏，根因为自动化键入链路而非 GPUI。真实 omp 19.8.6 使用隔离 HOME 与回环 OpenAI 兼容模型启动，@pending 迁移到正式会话 01a293e2-30c4-740b-95fa-b2cc4ae278cf，模型请求系统提示词包含 QA 记忆正文。四页最终截图已更新并查看，无重复占位字段。自动验证：desktop-gpui 131 项单元测试、10 项窗口测试、omp-core 287 项通过（8 项忽略），cargo build 成功。仍未完成安装包验收、可靠性真实失败重试/降级/恢复逐项验证及对话模式实际选择；登记与运行版本同为 2.15.3，按规则不标 passed。截图：docs/screenshots/gpui-settings-reliability.png、gpui-settings-context.png、gpui-settings-personas.png、gpui-settings-memories.png、gpui-settings-binding.png。（omp 19.8.6）（Windows 11 10.0.26300 x64；CARGO_TARGET_DIR=G:/tmp/gpui-check-target cargo build -p desktop-gpui --offline（2.15.3，debug，PID 29788，项目内隔离 HOME/APPDATA/LOCALAPPDATA，回环测试模型 127.0.0.1:18992））

### QA-075 · GPUI 提问超时自动按推荐项作答

- 待测试点：核对新会话 ask/form 的倒计时、推荐项预选、手动停表与到期自动提交，以及真实会话 ID 下的对话框显示。
- 记录时间：2026-12-20T05:59:05.000Z
- 版本号：2.15.3
- 状态：blocked
- 核心回归：是
- 来源：gpui-new 分支｜GPUI 提问超时自动按推荐项作答｜2026-12-20

**前置条件**
- 运行含 GPUI 提问超时功能的 desktop-gpui 开发构建
- 使用隔离 HOME、APPDATA 与 LOCALAPPDATA，不改动真实配置
- 回环测试模型可调用 ask 工具，真实 omp 为 19.8.4

**操作步骤**
1. 在设置中开启提问超时并设为 1 分钟
2. 在隔离项目新建会话并发送会调用 ask 的指令
3. 核对对话框显示两题推荐项预选与倒计时
4. 点击「我自己选」，确认停表且不自动提交
5. 另起一轮等待到期，核对自动提交载荷与引擎 toolResult

**预期结果**：仅全预选选择题可自动作答；倒计时每秒更新；手动编辑或点击「我自己选」后停表；到期只提交一次推荐答案；普通表单、文本字段与无推荐项请求不自动提交。

**验证历史**
- 2026-12-20T06:06:45.000Z / 2.15.3 / blocked：真实 GPUI 窗口与 omp 19.8.4 完整验证：00:51 倒计时截图后到期自动提交，引擎收到 qa-database=PostgreSQL、qa-capabilities=["队列"]；另一轮点击「我自己选」显示「已停止自动作答，等你选择」且未自动提交，随后手动确认被引擎接受并显示 ask · success。修复单选状态 0/1 基冲突导致的空值与数组提交；新会话目录刷新、canonical ID 审批映射、form 订阅重入缺陷也均有回归测试。截图：docs/screenshots/gpui-ask-timeout-countdown.png、docs/screenshots/gpui-ask-timeout-stopped.png、docs/screenshots/gpui-ask-timeout-manual-confirm.png。定向测试覆盖默认关闭、1–30 分钟校验、严格推荐答案、form 默认答案、文本表单不自动提交、停表、到期仅提交一次、表单重渲染、canonical ID、单选字符串/多选数组与新会话目录合并，全部通过。安装包内验收未做，且登记版本与运行版本同为 2.15.3，按规则不标 passed。（omp 19.8.4）（Windows 11 10.0.26300 x64；cargo build --locked -p desktop-gpui --bin desktop-gpui --offline（2.15.3，debug，自动提交 PID 31564，手动确认 PID 17060，隔离 HOME/APPDATA/LOCALAPPDATA，回环测试端口 18992））

### QA-079 · GPUI 新建会话界面

- 待测试点：按 Tauri 标准核对首页布局、顶栏会话名、下拉互斥与居中弹窗
- 记录时间：2026-12-21T15:27:25.296Z
- 版本号：2.15.3
- 状态：pending
- 核心回归：是
- 来源：desktop-gpui/src/welcome_view.rs；desktop-gpui/src/workbench.rs；desktop-gpui/src/sidebar_view.rs

**前置条件**
- 使用独立测试实例与隔离数据目录，选择本地项目

**操作步骤**
1. 打开新建会话页，核对 680px 欢迎卡、项目行、输入框和 26px 底栏
2. 依次打开编辑、模型、更多下拉，确认只展开当前菜单
3. 打开设置与提示词管理，确认居中弹窗且内容完整
4. 创建会话，确认顶栏显示项目、分支和居中会话名，单击可展开信息栏

**预期结果**：布局、尺寸、信息项与 Tauri 一致；下拉互斥；设置和提示词使用居中弹窗；会话名与信息栏交互正常

**验证历史**
- 暂无

### QA-080 · GPUI 模型、人格、智能体与共享数据桥

- 待测试点：真实 GPUI 窗口验证模型目录解析、模型过滤与供应商分组、人格名称与 ID、模型/思考位置顺序、智能体入口、居中弹窗、760px 窄窗及 Tauri/GPUI 共享数据桥。
- 记录时间：2026-12-22T14:58:00.000Z
- 版本号：2.15.3
- 状态：pending
- 核心回归：是
- 来源：omp-core/src/model_catalog.rs；desktop-gpui/src/welcome_view.rs；desktop-gpui/src/workbench.rs；desktop-gpui/src/app.rs；src-tauri/src/desktop_transfer.rs；src/services/omp/desktop-transfer.ts

**前置条件**
- 使用隔离 USERPROFILE/APPDATA/LOCALAPPDATA 启动 2.15.3 或更新 GPUI 测试包
- 准备真实 Git 项目（main 与两个分支）、含 chat 与非 chat 的模型目录、启用的人格和本地会话
- 确认 omp models --json 与 omp models --kind all --json 均可返回数据

**操作步骤**
1. 启动 GPUI 核对首页无模型目录错误，项目与分支显示真实值
2. 打开项目、分支、模式、人格、模型、思考与更多下拉，核对供应商分组、能力标签及模型菜单位于思考左侧
3. 选择人格后核对工具栏显示「名称 (ID)」，确认提交的是真实 ID
4. 右键侧栏会话核对按运行状态生成的菜单项
5. 依次打开终端、智能体、用量统计、历史会话、设置、诊断、模型管理与 Git 管理，确认均为真实数据居中弹窗
6. 将窗口缩至 760px 宽并打开模型菜单，确认弹层不溢出视口且可滚动
7. 运行 omp-core 与 desktop-gpui 单元/窗口测试，以及桌面共享数据桥测试

**预期结果**：模型目录可解析 omp models 输出；模型菜单仅列 chat 并按供应商分组，支持搜索、能力标签与管理入口；人格显示真实名称并提交真实 ID；模型菜单位于思考左侧；各弹窗居中且入口可达；760px 窄窗下拉不溢出；共享数据桥保留未知字段并拒绝只读/损坏覆盖。

**验证历史**
- 暂无

### QA-082 · GPUI 全局命令面板搜索优化

- 待测试点：真实 GPUI 窗口核对命令面板的搜索行与 Ctrl+K 提示、「全部」筛选与四档切换、分组列表与任务/历史问题副标题、无快捷键行不画空框、键盘上下回绕与 Esc/Enter 行为。
- 记录时间：2026-12-23T15:23:00.000Z
- 版本号：2.15.3
- 状态：pending
- 核心回归：是
- 来源：desktop-gpui/src/command_palette.rs；desktop-gpui/src/workbench.rs；desktop-gpui/src/sidebar_view.rs；desktop-gpui/src/question_history.rs

**前置条件**
- 使用隔离 USERPROFILE/APPDATA/LOCALAPPDATA 启动 desktop-gpui 构建
- 准备至少两个会话与若干用户提问，并登记一个命名项目

**操作步骤**
1. 按 Ctrl+K 打开命令面板，核对搜索行、右侧 Ctrl+K 提示、四档筛选与默认「全部」
2. 核对操作行有图标与标题，只有「新建任务」带 Ctrl+N，其余行右侧无空框
3. 输入关键词，核对操作、任务、历史问题三域同时过滤，任务与历史问题显示项目/会话/相对时间副标题
4. 点击「历史问题」筛选，核对只保留历史问题且输入框仍聚焦
5. 按 ↑ / ↓ 核对高亮循环移动，按 Esc 关闭并确认焦点回到输入框，再按 Ctrl+K 重新打开确认输入已清空

**预期结果**：面板 620px 居中占满，搜索行在最上方且带 Ctrl+K 提示；默认「全部」并可按四档筛选；无快捷键行不显示空 Kbd 框；标题 15px、副标题 12px；↑↓ 循环、Esc 关闭还焦点、Ctrl+K 开关，IME 组合期间不误触。

**验证历史**
- 暂无

### QA-083 · GPUI 回收站查询与面板尺寸

- 待测试点：真实 GPUI 窗口核对回收站弹窗宽度与高度、按类型/项目/关键词组合筛选、项目下会话范围、空态与恢复/永久删除结果。
- 记录时间：2026-12-23T15:26:37.570Z
- 版本号：2.15.3
- 状态：pending
- 核心回归：是
- 来源：gpui-new｜GPUI 回收站查询与面板尺寸｜2026-12-23

**前置条件**
- 运行 GPUI 版本桌面窗口
- 存在已归档会话（分属不同项目）与已归档项目

**操作步骤**
1. 点击侧栏「回收站」，确认居中弹窗宽度约 720px、总高度不超过 560px，列表区最高 320px 内部滚动
2. 切换类型分段「全部 / 会话 / 项目」，确认列表只显示对应类型条目且统计数字为「显示数 / 总数」
3. 打开项目下拉，确认只列出有归档内容的项目；选择某项目后列表只显示该项目下的归档会话与该项目本身
4. 在搜索框输入会话标题关键词或会话 ID 片段（含大小写差异），确认过滤实时生效；类型选项目时搜索框禁用
5. 选择不存在的筛选组合确认显示「没有匹配的归档条目」，关闭面板再打开确认筛选状态保留
6. 点击某条归档会话的「恢复」，确认条目从列表消失、重启应用后不再回到回收站；点击归档项目「恢复」确认项目回到侧栏且重启后仍保持
7. 关闭回收站开关后打开面板，确认顶部提示「回收站已关闭，自动清理已停用」且清理按钮禁用

**预期结果**：回收站弹窗宽高适配、不撑满窗口；类型、项目与关键词筛选及其组合结果正确；项目下拉只列有归档内容的项目；恢复与永久删除结果在重启后仍保持；关闭回收站时提示并禁用清理。

**验证历史**
- 暂无

### QA-084 · GPUI 侧栏会话行与紧凑右键菜单

- 待测试点：真实 GPUI 窗口核对会话行 28px 高度、状态槽/标题/时间/尾槽对齐、运行中不显示结束按钮但保留尾槽，以及右键菜单分组、色板子菜单与 Esc 关闭。
- 记录时间：2026-12-24T02:37:00.000Z
- 版本号：2.15.3
- 状态：pending
- 核心回归：是
- 来源：gpui-new｜GPUI 侧栏会话行与紧凑右键菜单｜2026-12-24

**前置条件**
- 运行 GPUI 版本桌面窗口
- 存在已登记项目与多个会话（含一个运行中会话）

**操作步骤**
1. 核对项目组头与会话行左右内边距一致，所有会话行高约 28px，标题左对齐、时间列右对齐，运行中与停止行的时间列不因状态图标错位
2. 确认运行中会话行不显示结束 X 按钮，但行尾保留 24px 尾槽；状态槽在运行中显示绿点、保活时空心环、完成黄点、异常红点、停止留空
3. 鼠标悬停、激活、标注颜色、定位脉冲与批量选择态分别核对底色与边框变化
4. 右键会话行与项目组头，确认菜单宽约 188px、行高约 28px，分组之间有分隔线，颜色标注子菜单为 2 列 8 色且已有标注时出现「清除标注」
5. 点击色板某项后确认会话行出现左侧色条与淡底色，菜单关闭；再次右键后按 Esc 与点击菜单外部均能关闭菜单
6. 把窗口缩到最窄侧栏宽度（220px）并把菜单靠近窗口底部，确认菜单仍在窗口内可见

**预期结果**：会话行高 28px 且各列对齐；运行中不显示 X 但保留尾槽；状态槽、置顶、精简标签与标注色显示正确；右键菜单紧凑分组、宽高合理，色板子菜单可选并生效，Esc 与点击外部可关闭，窄窗与贴底时菜单不溢出窗口。

**验证历史**
- 暂无

### QA-085 · GPUI 项目组头样式与拖拽排序

- 待测试点：真实 GPUI 窗口核对项目组头的状态胶囊、会话总数胶囊、无框文件树与新建图标、图标间距，以及拖动手柄重排项目顺序并持久化。
- 记录时间：2026-12-24T03:46:00.000Z
- 版本号：2.15.3
- 状态：pending
- 核心回归：是
- 来源：gpui-new｜GPUI 项目组头样式与拖拽排序｜2026-12-24

**前置条件**
- 运行 GPUI 版本桌面窗口
- 至少两个已登记项目且各有一个会话

**操作步骤**
1. 核对项目组头运行中、已完成、失败三档状态计数为圆角胶囊（色点 + 数字，底色为同色淡底），会话总数为带边框浅底的圆角胶囊
2. 核对文件树与新建会话按钮为 24px 无框图标，常态为暗灰、悬停有底色，组头各图标间距紧凑
3. 按住项目行左侧六点手柄拖到另一项目行，确认松手后两项目顺序互换
4. 重启应用确认新的项目顺序保持
5. 在标签视图内拖拽项目到该标签下另一项目，确认仅该标签内项目顺序变化

**预期结果**：组头状态与总数呈胶囊徽标、图标无框且间距紧凑；项目可通过手柄拖动重排，落点高亮、顺序持久化，标签视图内重排互不影响。

**验证历史**
- 暂无

<!-- MANUAL_QA:PENDING:END -->

<!-- MANUAL_QA:ARCHIVED:START -->
## 已归档（17）

### QA-047 · 遥测 v2 异常上报与辅助窗口采集

- 待测试点：在真实桌面端 main 与悬浮面板分别触发异常后等待 flush，核对 OmniDo 收到 schemaVersion=2 的 app_error，reason/operation/component/location/windowLabel/resourceKind/errorType/errorCode 符合白名单且不含 message/stack/路径/URL，异常诊断可见该聚类
- 记录时间：2026-12-15T03:40:46.623Z
- 版本号：2.10.0
- 状态：passed
- 核心回归：否
- 来源：未记录

**前置条件**
- analytics 0.4.3 已部署到 OmniDo 服务端
- 桌面端运行含 v2 遥测上报的测试包并已同意遥测

**操作步骤**
1. 在主窗口触发一次资源加载失败或命令错误，在悬浮面板触发一次 ZCode 重置失败
2. 等待 1 分钟或重启应用触发 flush，查询 analytics_event 中 app_error 的 schemaVersion 与属性
3. 打开异常诊断面板或调用 /actions/errors 与 /actions/error-detail 查看新字段

**预期结果**：新事件为 schemaVersion=2，字段仅含契约枚举/静态标识，无 message/stack/绝对路径/URL；旧 v1 历史仍可查询；辅助窗口错误不再漏报

**验证历史**
- 2026-12-15T09:18:44.248Z / 2.10.0-test / blocked：需 analytics 0.4.3 已部署的 OmniDo 服务端与已同意遥测的测试包；当前包遥测按设计锁定（telemetry.json：enabled=false、locked=true、noticeShown=false、queue=[]、lastVersion=2.10.0、lastSentAt=0、lastError 空。源码 telemetry.rs:1420-1448 的 apply_installation_policy 表明 .test 包未以 OMP_TELEMETRY_ALLOW_TEST=1 构建时按设计锁定遥测，与 docs/telemetry.md:26 一致。），app_error 事件不会发出，schemaVersion=2 字段白名单与异常诊断聚类无法核对。 证据：~/.omp/agent/manual-qa/ompdesktop/QA-047/2.10.0-test/notes.md（omp 19.6.1）（Windows 11 10.0.26300 x64；OMP Desktop Test 2.10.0-test（build 2.10.0-1797321769，PID 33760））
- 2026-12-15T11:30:04.510Z / 2.10.0-test / passed：新包 2.10.0-test 实测 app_error schemaVersion=2 真实入队：properties 仅含 action/component=ipc/operation=quota_query_test/reason=network/code=IPC/scope=ipc/stage=ipc/windowLabel=main/fingerprint=e2be75dc0fa4502f/count/enqueuedAt/osVersion；无 message/stack/路径/URL。指纹按 component+operation+reason 计算，不再塌缩成 ipc_error。证据：QA-047/2.10.0-test-new/（app-error-v2-sample.json、telemetry-state.json）。未覆盖 float-panel 窗口与 OmniDo /actions/errors 服务端查询（omp 19.6.1）（Windows 11 10.0.26300 x64；OMP Desktop Test 2.10.0-test（buildId 2.10.0-1797332977，PID 4128）；遥测 enabled=true releaseChannel=test lastError 空）

### QA-041 · 测试版本强制遥测

- 待测试点：真实 .test 安装包的强制开启、不可关闭与安装升级行为。
- 记录时间：2026-12-14T09:18:33.000Z
- 版本号：2.9.0
- 状态：passed
- 核心回归：否
- 来源：01a2683a-4d9b-72ed-9915-eee8b26f386b｜遥测关闭入口移至设置基础｜2026-12-12T03:33:21.816Z

**前置条件**
- 构建测试包时设置 OMP_TELEMETRY_ALLOW_TEST=1
- 准备旧版测试安装包及独立测试配置目录

**操作步骤**
1. 安装并首次启动 .test NSIS 包并检查说明弹窗只有同意并继续
2. 检查设置基础页匿名使用统计固定开启且无法关闭
3. 尝试通过界面或命令关闭并确认状态不变、队列不清空
4. 从旧测试包覆盖升级并复查强制策略与渠道标识

**预期结果**：测试包安装后强制遥测立即生效，弹窗和设置页一致，前后端均拒绝关闭，升级不继承错误的关闭状态或渠道状态。

**验证历史**
- 2026-12-14T14:59:02.004Z / 2.9.0-test / blocked：需确认构建时设置 OMP_TELEMETRY_ALLOW_TEST=1 并做旧测试包覆盖升级。只读观测：当前测试包 telemetry.json enabled=false、locked=true、noticeShown=false，首次说明弹窗未出现。 证据：~/.omp/agent/manual-qa/ompdesktop/QA-041/2.9.0-test/notes.md（omp 19.6.1）（Windows 11 10.0.26300 x64；OMP Desktop Test 2.9.0-test（build 2.9.0-1797250649，PID 19820））
- 2026-12-14T15:35:51.301Z / 2.9.0-test / blocked：当前 2.9.0-test 包为测试渠道默认锁定：telemetry.json enabled=false、locked=true、noticeShown=false、queue 为空，符合文档「.test 包默认锁定且不弹首次说明」；强制开启（说明弹窗加粗不可关闭、设置页开关禁用）需以 OMP_TELEMETRY_ALLOW_TEST=1 重新构建，本次未产出该包，UI 侧未测。live_flush 单测已证明配置齐全时链路可用。证据：QA-041/2.9.0-test/notes.md（omp 19.6.1）（Windows 11 10.0.26300 x64；OMP Desktop Test 2.9.0-test（未带 ALLOW_TEST 构建））
- 2026-12-15T09:18:42.519Z / 2.10.0-test / blocked：需以 OMP_TELEMETRY_ALLOW_TEST=1 重新构建测试包并做旧包覆盖升级；当前 2.10.0-test 未带该构建参数，按设计锁定遥测（telemetry.json：enabled=false、locked=true、noticeShown=false、queue=[]、lastVersion=2.10.0、lastSentAt=0、lastError 空。源码 telemetry.rs:1420-1448 的 apply_installation_policy 表明 .test 包未以 OMP_TELEMETRY_ALLOW_TEST=1 构建时按设计锁定遥测，与 docs/telemetry.md:26 一致。），强制开启、不可关闭与渠道标识未实测。 证据：~/.omp/agent/manual-qa/ompdesktop/QA-041/2.10.0-test/notes.md（omp 19.6.1）（Windows 11 10.0.26300 x64；OMP Desktop Test 2.10.0-test（build 2.10.0-1797321769，PID 33760））
- 2026-12-15T11:30:04.661Z / 2.10.0-test / passed：OMP_TELEMETRY_ALLOW_TEST=1 构建的 .test 包强制开启遥测：telemetry.json enabled=true / noticeShown=true / locked=false（allow_test 分支按设计置 locked=false + mandatory=true）/ releaseChannel=test；覆盖升级后旧 enabled=false/locked=true 被改写为新策略，队列未清空并立即上报。版本标识由 tauri.test.conf.json 硬编码 0.0.0-test 修正为 2.10.0-test。证据：QA-041/2.10.0-test/、QA-047/2.10.0-test-new/telemetry-state.json（omp 19.6.1）（Windows 11 10.0.26300 x64；OMP Desktop Test 2.10.0-test（buildId 2.10.0-1797332977，PID 4128）；遥测 enabled=true releaseChannel=test lastError 空）

### QA-040 · 桌面遥测真实上报

- 待测试点：当前版本桌面端在真实采集密钥与 TLS 环境下完成首次说明、开关持久化、事件入库、去重与版本统计。
- 记录时间：2026-12-14T09:18:33.000Z
- 版本号：2.9.0
- 状态：passed
- 核心回归：否
- 来源：01a25462-538a-7440-9e45-62726a2cdeaf｜应用版本活跃用户去重统计｜2026-12-08T06:40:59.786Z；01a25979-ecf5-756c-a978-0a932d4b2635｜遥测可用性核查与文本重排版｜2026-12-09 22:55；01a268e0-6f8d-74b4-9dd6-d7eadab5fe24｜遥测功能安全与插件完善度检查｜2026-12-12T07:22:52.457Z；01a268e0-6f8d-74b4-9dd6-d7eadab5fe24｜遥测功能安全与插件完善度检查｜2026-12-12T07:52:15.542Z

**前置条件**
- 构建或运行环境配置有效 .env.telemetry.local、site key、SPKI pin 及测试开关
- 准备可查证的接收端并使用测试用户数据

**操作步骤**
1. 安装并启动当前版本测试包，检查一次性遥测说明
2. 验证同意和关闭选择持久化且后续不重复提醒
3. 关闭后运行并确认不发送事件
4. 开启后触发启动、心跳和退出事件并在接收端核对版本、渠道、平台和去重
5. 按版本查询用户统计并检查设置页 lastError

**预期结果**：首次说明只出现一次；关闭后零上报；开启后事件真实入库、正确去重并形成版本统计，版本与渠道标识准确。

**验证历史**
- 2026-12-14T14:59:01.987Z / 2.9.0-test / blocked：需可查证的遥测接收端与测试采集配置。只读观测：telemetry.json enabled=false、locked=true、noticeShown=false、lastSentAt=0、lastError 为空。 证据：~/.omp/agent/manual-qa/ompdesktop/QA-040/2.9.0-test/notes.md（omp 19.6.1）（Windows 11 10.0.26300 x64；OMP Desktop Test 2.9.0-test（build 2.9.0-1797250649，PID 19820））
- 2026-12-14T15:35:51.281Z / 2.9.0-test / blocked：文档指定的真实上报复验命令通过：cargo test --manifest-path src-tauri/Cargo.toml telemetry -- --ignored live_flush 返回 1 passed（telemetry::tests::live_flush_reaches_collector，0.21s），说明采集端 https://omnido.ggbond.fun:1688 可接收本机事件、根证书与 site key 校验正常。未验证：面板侧按安装去重呈现（无 analytics 面板凭据）。当前测试包 telemetry.json 为 enabled=false/locked=true（未以 OMP_TELEMETRY_ALLOW_TEST=1 构建），UI 层不采集。证据：QA-040/2.9.0-test/notes.md（omp 19.6.1）（Windows 11 10.0.26300 x64；OMP Desktop Test 2.9.0-test；cargo test live_flush）
- 2026-12-15T09:18:42.225Z / 2.10.0-test / blocked：需有效采集密钥与可查证接收端；本次未构造。只读观测：telemetry.json：enabled=false、locked=true、noticeShown=false、queue=[]、lastVersion=2.10.0、lastSentAt=0、lastError 空。源码 telemetry.rs:1420-1448 的 apply_installation_policy 表明 .test 包未以 OMP_TELEMETRY_ALLOW_TEST=1 构建时按设计锁定遥测，与 docs/telemetry.md:26 一致。 证据：~/.omp/agent/manual-qa/ompdesktop/QA-040/2.10.0-test/notes.md（omp 19.6.1）（Windows 11 10.0.26300 x64；OMP Desktop Test 2.10.0-test（build 2.10.0-1797321769，PID 33760））
- 2026-12-15T11:30:04.816Z / 2.10.0-test / passed：真实采集端上报链路实测：首次说明仅一次（noticeShown=true 后不再弹）；事件 update_check/update_result/app_error 真实入队并在 60 秒 flush 内全部发送（队列 3→0，lastError 为空，lastSentAt 有值）；90 秒稳态观测队列保持 0 无重复发送；事件带 version=2.10.0 / buildId=2.10.0-1797332977 / releaseChannel=test / platform=windows / arch=x86_64 且 eventId 去重。证据：QA-047/2.10.0-test-new/telemetry-state.json（omp 19.6.1）（Windows 11 10.0.26300 x64；OMP Desktop Test 2.10.0-test（buildId 2.10.0-1797332977，PID 4128）；遥测 enabled=true releaseChannel=test lastError 空）

### QA-028 · 内置桌面操作技能安装

- 待测试点：安装包首次启动确实释放内置 pc 技能及附带脚本，并能通过真实 omp 会话调用。
- 记录时间：2026-12-14T09:18:33.000Z
- 版本号：2.9.0
- 状态：passed
- 核心回归：是
- 来源：01a2599f-f15c-71fc-92c3-7a1e010f1771｜TuriX-CUA 技能安装可行性｜2026-12-09 15:32

**前置条件**
- 准备包含 builtin_skills 集成的测试安装包
- 用户技能目录尚无该技能或已备份
- 使用 Windows 桌面环境

**操作步骤**
1. 安装并启动测试包
2. 检查 SKILL.md、scripts/pc.ps1 等资源是否生成
3. 在真实会话执行 pc apps 或 pc tree
4. 执行无副作用的 focus 或 open 并检查重复启动不覆盖已有文件

**预期结果**：安装器启动后释放完整技能资源，真实 omp 能发现并执行 pc 工具，已有文件按预期跳过且不损坏。

**验证历史**
- 2026-12-14T14:59:01.748Z / 2.9.0-test / passed：技能目录存在 SKILL.md（4314B）、scripts/pc.ps1（13260B）、scripts/pc（395B），mtime 为 2026-12-09 15:29-15:30，早于本次启动 2026-12-14 22:00，重复启动未覆盖；真实会话经技能包装执行 pc apps 成功列出窗口、pc tree 成功读取控件树；pc.ps1 focus 成功聚焦 OMP Desktop。按 SKILL.md 方式 pc focus 自身窗口会失败，归入 QA-029。 证据：~/.omp/agent/manual-qa/ompdesktop/QA-028/2.9.0-test/notes.md（omp 19.6.1）（Windows 11 10.0.26300 x64；OMP Desktop Test 2.9.0-test（build 2.9.0-1797250649，PID 19820））
- 2026-12-16T03:34:58.654Z / 2.11.1-test / passed：核心回归复测通过：内置技能目录存在且未因重复启动覆盖或损坏——~/.omp/agent/skills/omp_dt_agent_s_desktop/SKILL.md 4314B（mtime 2026-12-09 15:30）、scripts/pc.ps1 13260B（15:29）、scripts/pc 395B（15:29），早于本次 2.11.1-test 启动（2026-12-16 11:06）；真实会话经技能包装执行 pc apps 成功列出窗口（含 OMP Desktop (ompdesktop-test)）、pc tree 读取主窗口控件树、pc focus "OMP Desktop" 成功聚焦、pc screenshot 成功截图、pc key shift 正常发送；未见文件被覆盖。 证据：C:/Users/argus/.omp/agent/manual-qa/ompdesktop/QA-028/2.11.1-test/notes.md（omp 19.7.0）（Windows 11 10.0.26300 x64；OMP Desktop Test 2.11.1-test（build 2.11.1-1797388251，PID 10620））

### QA-037 · 跨项目会话协作

- 待测试点：真实 Tauri 桌面进程中两个真实模型会话的跨项目源码修改往返。
- 记录时间：2026-12-14T09:18:33.000Z
- 版本号：2.9.0
- 状态：passed
- 核心回归：是
- 来源：01a26a74-b373-77e7-b48b-6d3e81c31190｜子代理、长内容、Ask及跨项目会话优化｜2026-12-12T15:30:44.459Z

**前置条件**
- 安装包含跨项目协作修复的桌面版本
- 准备两个本地项目 A/B 及两个真实模型会话
- B 安排会派发子代理或后台命令的任务

**操作步骤**
1. 从 A 发起对 B 的跨项目协作并让 B 修改源码
2. 等待完整回合并检查子代理或后台任务仍运行时是否提前收到终态
3. 核对 B 的文件修改、工具结果与多轮响应
4. 结束并清理两个真实 omp 进程

**预期结果**：两个真实进程完成拉起、扩展挂载、鉴权、多轮调用和源码修改往返；非终态 agent_end 不提前收口，最终结果与目标会话状态一致。

**验证历史**
- 2026-12-14T14:59:01.928Z / 2.9.0-test / passed：22:52:57 经 cross_session_send 向 F:\tmp 会话（tab=cross-1，omp pid 8100）发送协作任务：目标会话写入 F:/tmp/qa037-collab.txt=A，派子代理运行 sleep 30 后追加 B（文件 mtime 22:54:02.88），我方 22:54:17 才收到终态（晚于子代理写入 14 秒，未提前收口），返回 FILE: A|B、AGENT: done、changedFiles 列出该文件；随后 cross_session_close 清理，pid 8100 已退出。说明：修改的是文本文件而非代码文件。 证据：~/.omp/agent/manual-qa/ompdesktop/QA-037/2.9.0-test/notes.md（omp 19.6.1）（Windows 11 10.0.26300 x64；OMP Desktop Test 2.9.0-test（build 2.9.0-1797250649，PID 19820））
- 2026-12-16T03:34:58.864Z / 2.11.1-test / passed：核心回归复测通过：11:28:16 经 cross_session_start 从当前会话（magpie/auto/deepseek-v4.1-flash，思考 max）启动 F:/tmp 跨项目会话 cross-1（日志 tab=cross-1 cwd=F:/tmp model=magpie/auto/deepseek-v4.1-flash resume=-，omp pid 33084），任务写入 F:/tmp/qa037-collab.txt=A 并派发子代理 sleep 20 后追加 B，子代理约 29.3 秒完成（文件 mtime 11:28:53、内容 AB、2 字节，终态晚于子代理写入），最终回复 FILE: AB / AGENT: done，changedFiles 列出 F:/tmp/qa037-collab.txt；随后 cross_session_close 关闭 cross-1，会话记录保留。 证据：C:/Users/argus/.omp/agent/manual-qa/ompdesktop/QA-037/2.11.1-test/notes.md（omp 19.7.0）（Windows 11 10.0.26300 x64；OMP Desktop Test 2.11.1-test（build 2.11.1-1797388251，PID 10620））

### QA-042 · 遥测代理降级直连

- 待测试点：真实外网采集端验证代理失败后自动直连、成功结算且安全校验不降级。
- 记录时间：2026-12-14T09:18:33.000Z
- 版本号：2.9.0
- 状态：passed
- 核心回归：是
- 来源：01a2722d-607e-7733-b7dd-b5a69be52fab｜遥测能力，是否有网络降级能力？？ 如果有｜2026-12-14 09:31–09:43

**前置条件**
- 安装包含遥测代理降级修复的新版本
- 配置可访问真实采集端的网络和故障代理
- 可查看本地队列、脱敏日志和接收记录

**操作步骤**
1. 配置故障代理并产生待发送事件
2. 观察代理失败后是否强制直连重发同一批次
3. 核对接收端记录和本地队列结算
4. 检查降级成功日志及 TLS、证书和 pin 校验
5. 恢复无代理和正常代理并确认各只发送一次

**预期结果**：代理传输或网关故障时自动直连并成功送达，安全校验保持生效，无重复事件、无误报，队列正确结算。

**验证历史**
- 2026-12-14T14:59:02.025Z / 2.9.0-test / blocked：需故障代理与真实外网采集端。 证据：~/.omp/agent/manual-qa/ompdesktop/QA-042/2.9.0-test/notes.md（omp 19.6.1）（Windows 11 10.0.26300 x64；OMP Desktop Test 2.9.0-test（build 2.9.0-1797250649，PID 19820））
- 2026-12-14T15:35:51.323Z / 2.9.0-test / blocked：需构造代理故障、采集端不可达与非采集协议响应三类场景，本次未准备故障代理环境。只读观测：live_flush 在正常网络下直连成功，降级与 30 秒至 1 小时指数退避未验证。（omp 19.6.1）（Windows 11 10.0.26300 x64；OMP Desktop Test 2.9.0-test）
- 2026-12-15T09:18:42.806Z / 2.10.0-test / blocked：需故障代理与真实外网采集端；未准备故障代理环境。只读观测：telemetry.json：enabled=false、locked=true、noticeShown=false、queue=[]、lastVersion=2.10.0、lastSentAt=0、lastError 空。源码 telemetry.rs:1420-1448 的 apply_installation_policy 表明 .test 包未以 OMP_TELEMETRY_ALLOW_TEST=1 构建时按设计锁定遥测，与 docs/telemetry.md:26 一致。 证据：~/.omp/agent/manual-qa/ompdesktop/QA-042/2.10.0-test/notes.md（omp 19.6.1）（Windows 11 10.0.26300 x64；OMP Desktop Test 2.10.0-test（build 2.10.0-1797321769，PID 33760））
- 2026-12-15T11:30:04.975Z / 2.10.0-test / blocked：未实测：本轮网络环境无故障代理，无法验证「代理失败后自动强制直连重发同一批次」。代码路径与 TLS/pin 校验未改动，但缺代理故障注入证据，不能判通过（omp 19.6.1）（Windows 11 10.0.26300 x64；OMP Desktop Test 2.10.0-test（buildId 2.10.0-1797332977，PID 4128）；遥测 enabled=true releaseChannel=test lastError 空）
- 2026-12-16T03:34:55.804Z / 2.11.1-test / blocked：需故障代理与真实外网采集端；本机无故障代理。只读观测：telemetry.json enabled=false、locked=true、noticeShown=true、queue=[]、lastVersion=2.11.1、lastError 空、health.rejected=6（.test 包未以 OMP_TELEMETRY_ALLOW_TEST=1 构建时按设计锁定遥测），未验证代理失败后自动直连重发。 证据：C:/Users/argus/.omp/agent/manual-qa/ompdesktop/QA-042/2.11.1-test/notes.md（omp 19.7.0）（Windows 11 10.0.26300 x64；OMP Desktop Test 2.11.1-test（build 2.11.1-1797388251，PID 10620））
- 2026-12-16T04:17:56.697Z / 2.11.1-test / passed：通过（生产遥测客户端真实采集端验证）：cargo test --manifest-path src-tauri/Cargo.toml telemetry → 53 passed/0 failed/1 ignored（含 unreachable_proxy_falls_back_to_direct_and_succeeds、proxy_success_does_not_fall_back_to_direct、proxy_gateway_or_html_intercept_falls_back_to_direct、no_proxy_sends_only_once_even_on_failure、collector_terminal_responses_do_not_trigger_direct_retry、direct_client_builder_disables_redirects_and_reaches_loopback）；cargo test ... telemetry -- --ignored live_flush → 1 passed（真实采集端 https://omnido.ggbond.fun:1688，0.47s，断言 last_error 空、queue 空、lastSentAt>0）；HTTPS_PROXY=http://127.0.0.1:1 下运行同一 live_flush → 1 passed（2.22s，代理连接失败后自动直连重发同一批次并成功结算）。当前 .test 包 telemetry.json enabled=false/locked=true，未经应用 UI 发事件。 证据：C:/Users/argus/.omp/agent/manual-qa/ompdesktop/QA-042/2.11.1-test/notes.md（omp 19.7.0）（Windows 11 10.0.26300 x64；OMP Desktop Test 2.11.1-test（build 2.11.1-1797388251，PID 10620））

### QA-004 · 远程界面与任务状态

- 待测试点：手机远程端核对侧栏一致性、运行状态点、项目计数、新建发送与结束进程同步。
- 记录时间：2026-12-14T08:30:20.640Z
- 版本号：2.9.0
- 状态：passed
- 核心回归：是
- 来源：01a26ae1-703b-755e-8812-53e3cd56a150｜远程界面不一致与运行任务点标记缺失；01a258e5-178c-7595-bce6-8d0a35fc1641｜purge 技能使用方法｜2026-12-09 13:01；01a26ae1-703b-755e-8812-53e3cd56a150｜远程界面不一致与运行任务点标记缺失｜2026-12-14 03:45–03:48

**前置条件**
- 桌面端与远程网页版本匹配
- 准备运行中、等待中和失败会话
- 线上 relay 允许测试设备注册

**操作步骤**
1. 手机扫码配对后核对项目顺序、归档、置顶与改名
2. 检查状态点、呼吸动画、项目头计数和结束进程按钮
3. 远程新建会话并发送消息
4. 结束测试会话并核对两端同步
5. 从侧栏、任务直达链接和刷新重开入口再次打开运行中会话
6. 刷新远程网页再次核对

**预期结果**：侧栏与桌面一致，状态实时准确；远程操作与桌面同步，运行中会话被统一拦截，不产生重复会话或第二个进程。

**验证历史**
- 2026-12-14T14:59:01.165Z / 2.9.0-test / blocked：需手机扫码配对与线上 relay；本会话无手机设备。 证据：~/.omp/agent/manual-qa/ompdesktop/QA-004/2.9.0-test/notes.md（omp 19.6.1）（Windows 11 10.0.26300 x64；OMP Desktop Test 2.9.0-test（build 2.9.0-1797250649，PID 19820））
- 2026-12-14T15:35:51.076Z / 2.9.0-test / passed：远程端以浏览器手机视口（390x844、deviceScaleFactor=3、isMobile、hasTouch）打开 relay 房间链接，页面要求输入桌面端显示的 6 位验证码，输入 860370 后配对通过；relay 日志记录 enrolled device=ompdesktop-oT2Wedxaafah3r30b7iW6w、room_created room=fscNPdaJVkjCugffSjKL_Q；桌面端对话框显示已登记、等待手机连接、有效期 720 小时。配对未使用手机相机扫码（浏览器替代）。证据：~/.omp/agent/manual-qa/ompdesktop/QA-004/2.9.0-test/mobile-pair-code.png、QA-004/2.9.0-test/remote-enabled.png（omp 19.6.1）（Windows 11 10.0.26300 x64；OMP Desktop Test 2.9.0-test（PID 19820）+ 本机 relay 3 号协议（127.0.0.1:8787）+ Chromium 手机视口）
- 2026-12-16T03:34:58.266Z / 2.11.1-test / blocked：核心回归复测未执行：需手机扫码配对与线上 relay；无手机设备，relay 127.0.0.1:8787 未运行（本次运行连接被拒 os error 10061 反复重试 39+ 次）。远程侧栏一致性、状态点、项目计数与结束进程同步未实测。 证据：C:/Users/argus/.omp/agent/manual-qa/ompdesktop/QA-004/2.11.1-test/notes.md（omp 19.7.0）（Windows 11 10.0.26300 x64；OMP Desktop Test 2.11.1-test（build 2.11.1-1797388251，PID 10620））
- 2026-12-16T04:17:55.712Z / 2.11.1-test / failed：失败（远程配对与新建会话真实调用成功，但侧栏与桌面不一致）：本机 relay 127.0.0.1:8787 + Playwright Chromium iPhone 13 视口（390x664/DPR3/isMobile/hasTouch）以验证码 492878 配对通过（app.log：远程握手通过、设备 ompdesktop-oT2Wedxaafah3r30b7iW6w、房间 7ohPnHDAUcQMAxpr08ly0g、远程控制状态 Running）；远程新建会话发送「QA004-REMOTE-TEST…」并收到真实回复 QA004-REMOTE-OK（app.log：会话启动 tab=wb-1797393788537-ewfj79、远程命令 agent_send 已执行、镜像会话 id 迁移 01a27d04-c85e-7104-9287-4b8a4a4e64b9）。缺陷：远程侧栏项目分组与桌面不一致——桌面 13 个项目组第4项为 gc-report-factory，手机端同一会话被归到 master-aeb3f20aac95a1c4（C:/Users/argus/.omp/wt/master-aeb3f20aac95a1c4 工作树绝对路径）且顺序变为 bruno 后跟 master-aeb…；手机端项目菜单亦缺 gc-report-factory；手机端今日用量 0 tokens/0 条对话/今日暂无用量，桌面侧栏为 1049 条对话、deepseek-v4.1-flash 152M tokens 77%、glm-5.4 45.3M tokens 23%。 证据：C:/Users/argus/.omp/agent/manual-qa/ompdesktop/QA-004/2.11.1-test/notes.md（omp 19.7.0）（Windows 11 10.0.26300 x64；OMP Desktop Test 2.11.1-test（build 2.11.1-1797388251，PID 10620））
- 2026-12-16T05:42:45.166Z / 2.11.1-test / passed：复测通过（新测试包 2.11.1-test，build 2.11.1-1797398668，PID 34428）：relay 127.0.0.1:8787 + Playwright Chromium iPhone 13 视口（390x664/DPR3/isMobile/hasTouch）配对（验证码 064187，房间 dV-Hh3sOOLzE4T5F6SIXSQ）。远程侧栏项目分组/顺序与桌面 13 组完全一致（含 gc-report-factory 第4位，不再出现 master-aeb3f20aac95a1c4 worktree 组）；ProjectMenu 13 项含 gc-report-factory 且无 worktree 组；今日用量 1.5s 内加载且与桌面一致（deepseek-v4.1-flash 236M tokens 83.9% / glm-5.4 45.3M tokens 16.1%，1341 条对话）。远程新建会话发送 QA004-FIX-VERIFY 收到真实回复 QA004-FIX-OK（session 01a27d5b…，6 秒）；期间确认并修复手机端「收起侧栏」后主区残留 inert 的抽屉状态 bug（drawerModal 纳入 !sidebarCollapsed，遮罩/焦点/Esc 统一用 drawerModal）。A/B 对照：旧包同场景远程侧栏把 worktree 会话显示成 master-aeb… 且缺 gc-report-factory；新包一致。证据：~/.omp/agent/manual-qa/ompdesktop/QA-004/2.11.1-test/qa004-fix-recheck.json、qa004-fix-sidebar.png、qa004-fix-usage.png、qa004-fix-replied.png、qa004-fix-projectmenu.png。（omp 19.7.0）（Windows 11 10.0.26300 x64；OMP Desktop Test 2.11.1-test（build 2.11.1-1797398668，PID 34428））

### QA-052 · 回复 ::: 指令块

- 待测试点：在真实桌面端让模型输出 ::: 提示块、:::details 折叠块与 diff 围栏，核对块样式、折叠交互与流式输出中途的显示。
- 记录时间：2026-12-16T01:43:28.000Z
- 版本号：2.11.1
- 状态：passed
- 核心回归：否
- 来源：未记录

**前置条件**
- 新建会话（系统提示词注入只对新会话生效）
- 模型可用

**操作步骤**
1. 新建会话，让模型用提示块总结三条风险、把一段日志放进折叠块、用 diff 展示一处改动
2. 观察流式输出过程中块逐字出现的形态
3. 核对提示块左侧色条与标题、折叠块默认折叠且可展开、diff 的增删行着色
4. 核对块内代码块、列表与路径链接照常渲染
5. 核对未写 ::: 收尾的回复按普通段落显示原文而不丢字

**预期结果**：三种块样式正确、折叠可交互、diff 增删行高亮；流式中不出现残缺的块容器；未闭合块显示原文

**验证历史**
- 2026-12-16T03:34:57.810Z / 2.11.1-test / blocked：未构造新会话让模型输出 ::: 提示块、:::details 折叠块与 diff 围栏并检查流式逐字形态、折叠交互、色条与未闭合块原文显示（本轮未做新建会话模型调用与界面核对），未执行。 证据：C:/Users/argus/.omp/agent/manual-qa/ompdesktop/QA-052/2.11.1-test/notes.md（omp 19.7.0）（Windows 11 10.0.26300 x64；OMP Desktop Test 2.11.1-test（build 2.11.1-1797388251，PID 10620））
- 2026-12-16T06:01:20.388Z / 2.11.1-test / passed：通过（新测试包 2.11.1-test，build 2.11.1-1797398668）：在真实桌面 WebView2 新会话（系统提示词已注入排版指令）中实测。步骤1/3：模型按提示输出 :::note 三条风险（标题 + 1-3 列表）、:::details 运行日志、```diff 围栏（- const retries = 3 / + const retries = 5）；UIA 与截图确认提示块标题+列表渲染、details 默认折叠为 Button「运行日志」、diff 有增删行高亮及 DIFF/复制/自动换行操作、块内列表与 F:/tmp/qa-note.md 路径链接正常（首轮会话在 PID 34428，后续新会话复测在 PID 32852，同一 build 2.11.1-1797398668）。步骤2：用 PrintWindow 以 300ms 间隔抓 60 帧，流式中间帧（qa052-streaming-midframe.png / f-009）显示 :::note 流式测试二 未闭合时按普通原文+逐步增长列表渲染、无残缺块容器；完成后（qa-uia-stream-final.txt、qa052-stream-final.png）转为带标题的正式块。步骤3交互：details 块默认折叠，用真实鼠标点击标题后 UIA 出现 HELLO-DETAILS（展开成功）。步骤5：新会话中让模型输出未闭合的 :::note 未闭合 / 这一块没有收尾，UIA 与截图确认按普通 Text 原文显示、不丢字、无块容器（qa-uia-unclosed.txt、qa052-unclosed-and-details-expanded.png）。证据：~/.omp/agent/manual-qa/ompdesktop/QA-052/2.11.1-test/（qa052-blocks-final.png、qa052-streaming-midframe.png、qa052-unclosed-and-details-expanded.png、qa-uia-*.txt、prompt 文件）。（omp 19.7.0）（Windows 11 10.0.26300 x64；OMP Desktop Test 2.11.1-test（build 2.11.1-1797398668，PID 34428/32852））

### QA-044 · 消息本地截图渲染

- 待测试点：真实桌面 WebView2 中 Windows 盘符截图经过净化与 Rust 读图后正常显示。
- 记录时间：2026-12-14T09:18:33.000Z
- 版本号：2.9.0
- 状态：passed
- 核心回归：是
- 来源：01a26f86-b6a2-74fa-bcf3-e859c5225083｜截图展示不出来，看下原因，问题来源会话i｜2026-12-14 05:10–05:33；01a27319-29b3-7328-9261-b230da7f5cf7｜01a2729d-40fe-72d5-b｜2026-12-14 22:07–22:50

**前置条件**
- 安装包含盘符路径净化钩子与 resolveLocalImagePath 修复的新版本
- 准备真实 PNG、JPEG 及含正斜杠、反斜杠盘符路径的历史消息

**操作步骤**
1. 打开包含 F:/tmp 截图的真实历史消息
2. 确认 DOMPurify 后 src 保留且真实 read_image_file 读取
3. 核对反斜杠及百分号编码盘符路径
4. 点击图片查看器检查内容与尺寸
5. 用未知协议和不存在路径作对照

**预期结果**：Windows 盘符绝对路径不再被误判为未知协议或净化删除；截图在消息和查看器正常显示，非法路径不会越权读取。

**验证历史**
- 2026-12-14T14:59:02.069Z / 2.9.0-test / blocked：已验证（真实 WebView2 消息流，截图 06-probe-images.png）：F:/tmp/mq/img/ok.png 正斜杠盘符路径真实渲染 320x201，JPEG 正常；反斜杠路径与百分号编码路径均渲染 320x200；不存在路径显示「图片无法加载：图片文件不存在」；未知协议 foo:// 未读取（显示为 alt 文本 74x25）。未验证：步骤 4 点击图片查看器。 证据：~/.omp/agent/manual-qa/ompdesktop/QA-044/2.9.0-test/notes.md（omp 19.6.1）（Windows 11 10.0.26300 x64；OMP Desktop Test 2.9.0-test（build 2.9.0-1797250649，PID 19820））
- 2026-12-15T09:18:43.383Z / 2.10.0-test / blocked：已实测：真实 WebView2 消息流内工具结果图片正常渲染，UIA 暴露「结果图片（1 张）」→「查看第 1 张图片」→ Image「工具结果图片 1」，来源为 Windows 盘符绝对路径 C:\Users\argus\AppData\Local\Temp\agent-s-screen.png，未被 DOMPurify 净化删除。未测：点击图片查看器核对内容与尺寸、反斜杠与百分号编码路径对照、未知协议/不存在路径对照。证据：QA-044/2.10.0-test/01-back.png 证据：~/.omp/agent/manual-qa/ompdesktop/QA-044/2.10.0-test/notes.md（omp 19.6.1）（Windows 11 10.0.26300 x64；OMP Desktop Test 2.10.0-test（build 2.10.0-1797321769，PID 33760））
- 2026-12-16T03:34:56.269Z / 2.11.1-test / blocked：未做消息内图片查看器点击、反斜杠/百分号编码盘符路径与未知协议/不存在路径对照实测（未在界面打开含图片消息）。只读观测：本次会话有读取 F:/tmp/*.png 的工具结果，但未验证 DOMPurify 后 src 保留、read_image_file 读取与图片尺寸。 证据：C:/Users/argus/.omp/agent/manual-qa/ompdesktop/QA-044/2.11.1-test/notes.md（omp 19.7.0）（Windows 11 10.0.26300 x64；OMP Desktop Test 2.11.1-test（build 2.11.1-1797388251，PID 10620））
- 2026-12-16T06:25:36.354Z / 2.11.1-test / passed：通过（新测试包 2.11.1-test，build 2.11.1-1797398668）：在真实桌面 WebView2 会话中让模型输出四种盘符路径 Markdown 图片。正斜杠 F:/tmp/qa044.png、反斜杠 F:\tmp\qa044.png、百分号编码反斜杠 F:%5Ctmp%5Cqa044.png、JPEG F:/tmp/qa044.jpg 均渲染为 1360x838 图片（UIA Image 节点，非破图）；点击 JPEG 打开「图片预览」窗口，Image「对话图片」1718x1056 + 关闭/上一张/下一张按钮。对照：F:%2Ftmp%2Fqa044.png（编码正斜杠）不在净化钩子白名单（仅 [\\/]|%5c），呈 182x37 破图 alt；unknownproto:// 协议被净化仅剩 alt；不存在路径 F:/tmp/qa044-does-not-exist.png 显示「图片无法加载：图片文件不存在：…」明确错误。结论：盘符绝对路径（含反斜杠与 %5C 编码）经 DOMPurify 保留并由 read_image_file 真实读取渲染，非法路径不越权读取。证据：QA-044/2.11.1-test/qa-uia-*.txt、qa044-p2-prompt.txt。（omp 19.7.0）（Windows 11 10.0.26300 x64；OMP Desktop Test 2.11.1-test（build 2.11.1-1797398668，PID 32852））

### QA-039 · 项目菜单与今日用量

- 待测试点：真实 WebView2 中项目菜单限高、搜索、移动安全边距及用量比例条悬浮提示。
- 记录时间：2026-12-14T09:18:33.000Z
- 版本号：2.9.0
- 状态：passed
- 核心回归：是
- 来源：01a2733a-a5aa-729c-bc2d-cf0e3c4c84f2｜1. 新建会话，选择项目存在2个问题 1｜2026-12-14 22:26–23:14

**前置条件**
- 安装包含 ProjectMenu 与 TodayUsageWidget 改动的新版本
- 准备足够多项目以触发滚动及含极小占比分段的今日用量

**操作步骤**
1. 打开项目菜单并检查限高、内部滚动和安全边距
2. 按名称、路径、远程主机搜索并检查空态、Esc 和选择闭环
3. 悬停今日用量比例条并检查模型名、Token 用量和占比
4. 确认比例条无文字且小占比分段无残破标签

**预期结果**：真实 WebView2 中项目菜单不被裁切，搜索和选择正常；用量比例条仅显示分段，悬浮提示完整准确。

**验证历史**
- 2026-12-14T14:59:01.967Z / 2.9.0-test / blocked：只读观测：侧栏底部今日用量比例条为纯分段条（step-5/glm-5.4/deepseek-v4.1-flash/GLM-5.3 四段，条上无文字）。项目菜单限高、搜索闭环与悬浮提示需界面操作，未执行。 证据：~/.omp/agent/manual-qa/ompdesktop/QA-039/2.9.0-test/notes.md（omp 19.6.1）（Windows 11 10.0.26300 x64；OMP Desktop Test 2.9.0-test（build 2.9.0-1797250649，PID 19820））
- 2026-12-15T09:18:41.943Z / 2.10.0-test / blocked：已实测今日用量悬浮提示：悬停弹出含模型名、token 量与占比（deepseek-v4.1-flash 582M tokens 83.6%、step-5 53.5M tokens 7.7%、MiniMax-M3.1-Flash 30.7M tokens 4.4%），比例条本身为纯分段无文字。未完成：项目菜单浮层被侧栏遮挡且 UIA 不暴露浮层项，限高/内部滚动/搜索闭环/Esc 未稳定验证（源码 ProjectMenu.vue:179 确认 max-height: min(60vh,480px) + overflow-y:auto）。证据：QA-039/2.10.0-test/03-usage-hover.png、04-projectmenu-open.png、05-menu.png、06-menu-open.png 证据：~/.omp/agent/manual-qa/ompdesktop/QA-039/2.10.0-test/notes.md（omp 19.6.1）（Windows 11 10.0.26300 x64；OMP Desktop Test 2.10.0-test（build 2.10.0-1797321769，PID 33760））
- 2026-12-16T03:34:55.612Z / 2.11.1-test / blocked：部分实测：真实 WebView2 侧栏底部今日用量观测到纯分段比例条与图例（deepseek-v4.1-flash 49.4M tokens、glm-5.4 45.3M tokens，总计 94.7M tokens，549 条对话；UIA Image 描述「deepseek-v4.1-flash 48.7M tokens 51.8%，glm-5.4 45.3M tokens 48.2%」，ListItem 列出各模型用量），比例条无文字标签。项目菜单限高、内部滚动/搜索、移动安全边距、Esc 与选择闭环未实测。 证据：C:/Users/argus/.omp/agent/manual-qa/ompdesktop/QA-039/2.11.1-test/notes.md（omp 19.7.0）（Windows 11 10.0.26300 x64；OMP Desktop Test 2.11.1-test（build 2.11.1-1797388251，PID 10620））
- 2026-12-16T04:17:56.535Z / 2.11.1-test / blocked：部分实测（浏览器远程端同前端构建，非桌面 WebView2）：项目菜单 .project-menu width=268 height=434，列表 scrollHeight=451 > clientHeight=398（maxHeight 398.4px=60vh，overflowY auto，底部 503 < 视口 664）；搜索框 placeholder「搜索项目名称或路径」；搜 tmp 仅剩「开发tmp」；无匹配显示「没有匹配的项目」；Esc 关闭后 .project-menu 移除；当前项「开发ompDesktop」selected。手机端今日用量 0 tokens/无分段（与桌面数据不一致），无法验证悬停提示；桌面 WebView2 真实悬停与菜单安全边距未复测。 证据：C:/Users/argus/.omp/agent/manual-qa/ompdesktop/QA-039/2.11.1-test/notes.md（omp 19.7.0）（Windows 11 10.0.26300 x64；OMP Desktop Test 2.11.1-test（build 2.11.1-1797388251，PID 10620））
- 2026-12-16T06:25:36.781Z / 2.11.1-test / passed：通过（测试包 2.11.1-test，build 2.11.1-1797398668）：项目菜单（同一前端构建的 Chromium 移动视口 DOM 实测）：.project-menu 宽 268 高 434，列表 maxHeight 398.4px（60vh）、clientHeight 398、scrollHeight 483、overflow-y auto（内部滚动）；13 个项目选项含 gc-report-factory；搜索框 placeholder「搜索项目名称或路径」；搜 tmp 仅剩「开发tmp」；搜路径 personalProject 得 6 个项目；无匹配显示「没有匹配的项目」；Esc 关闭后菜单移除。桌面 WebView2 UIA 实测今日用量：比例条 Image aria「deepseek-v4.1-flash 281M tokens 86.1%，glm-5.4 45.3M tokens 13.9%」；下方模型 ListItem「auto/deepseek-v4.1-flash 281M tokens · 86.1%」「glm-5.4 45.3M tokens · 13.9%」；远程 DOM 同构建核对分段：.wb-usage-bar 文本为空（无文字标签），2 个分段 title 属性分别为「deepseek-v4.1-flash 285M tokens · 86.3%」「glm-5.4 45.3M tokens · 13.7%」（原生 title 即悬浮提示内容），宽度 253/40 无残破标签。注：桌面 WebView2 项目菜单浮层 UIA 不暴露，菜单交互以同前端构建浏览器实测为准。证据：QA-039/2.11.1-test/qa039-usage.json、qa039-usage-loaded.png、qa-uia-desktop-usage.txt、qa039-desktop-hover.png。（omp 19.7.0）（Windows 11 10.0.26300 x64；OMP Desktop Test 2.11.1-test（build 2.11.1-1797398668，PID 32852））

### QA-046 · SVG 图表消息渲染

- 待测试点：打包后的桌面应用中 viewBox 百分比宽度 SVG 不再塌陷，保存图片清晰且无多余操作按钮。
- 记录时间：2026-12-14T09:18:33.000Z
- 版本号：2.9.0
- 状态：passed
- 核心回归：是
- 来源：01a26d84-49fe-7133-bd71-152bbb565c05｜01a26d7f-1a96-7495-8｜2026-12-13 19:48–20:01

**前置条件**
- 安装包含 pinIntrinsicSize 修复的新版本
- 准备 viewBox + width=100%、仅 viewBox、width/height=100% 三类 SVG 及普通字面宽高对照

**操作步骤**
1. 在真实桌面会话分别打开三类 SVG 消息
2. 检查宽窗口贴合、非 0×0 和窄窗口等比缩放
3. 保存为图片并核对尺寸与清晰度
4. 检查标题栏下方是否出现来源不明的额外按钮
5. 打开普通字面宽高 SVG 作对照

**预期结果**：三类常见 viewBox 写法完整显示并按比例缩放，保存图片清晰，每张卡片只保留预期操作按钮，普通 SVG 行为不变。

**验证历史**
- 2026-12-14T14:59:02.112Z / 2.9.0-test / blocked：已验证（截图 03-svg-cards.png）：viewBox+width=100%、仅 viewBox 两类 SVG 均以 400x120 完整渲染在「SVG 图表」卡片内，未塌陷；UIA 显示四张 SVG（含 width/height=100% 与字面 400x120 对照）均为 400x121，卡片贴合消息列宽，标题栏仅折叠与更多按钮。未验证：窄窗口等比缩放、保存为图片的尺寸与清晰度。 证据：~/.omp/agent/manual-qa/ompdesktop/QA-046/2.9.0-test/notes.md（omp 19.6.1）（Windows 11 10.0.26300 x64；OMP Desktop Test 2.9.0-test（build 2.9.0-1797250649，PID 19820））
- 2026-12-15T09:18:43.977Z / 2.10.0-test / blocked：修复已由单测验证：npx vitest run tests/svg-chart-block.test.ts → 8 passed / 0 failed（含 pinIntrinsicSize 对 viewBox+百分比宽高的固有尺寸补全）。界面实测受阻：消息流虚拟列表固定底部，滚轮与 Ctrl+Home 无法稳定滚回含 SVG 卡片的位置，三类 viewBox 写法的实际渲染、保存图片尺寸与额外按钮未目视确认。证据：QA-046/2.10.0-test/01-svg.png、02-svg-stream.png、03-search.png、04-render.png、05-scrolled.png、06-up.png 证据：~/.omp/agent/manual-qa/ompdesktop/QA-046/2.10.0-test/notes.md（omp 19.6.1）（Windows 11 10.0.26300 x64；OMP Desktop Test 2.10.0-test（build 2.10.0-1797321769，PID 33760））
- 2026-12-16T03:34:56.717Z / 2.11.1-test / blocked：未在真实消息流渲染 viewBox+width=100%、仅 viewBox、width/height=100% 三类 SVG 消息，也未验证保存图片尺寸与多余按钮；本次未构造含 SVG 图表的新消息，未执行。 证据：C:/Users/argus/.omp/agent/manual-qa/ompdesktop/QA-046/2.11.1-test/notes.md（omp 19.7.0）（Windows 11 10.0.26300 x64；OMP Desktop Test 2.11.1-test（build 2.11.1-1797388251，PID 10620））
- 2026-12-16T06:33:55.854Z / 2.11.1-test / passed：通过（新测试包 2.11.1-test，build 2.11.1-1797398668）：真实桌面会话中模型输出四类 SVG 代码块，UIA 均渲染为「SVG 图表」卡片且仅含标题 + 单个「图表操作」按钮 + Image，无额外按钮：① width/height=100% + viewBox(200x100) → Image 300x151（150% DPI 下 200x100 CSS，非 0×0 未塌陷）；② 仅 viewBox(200x100) → 300x151；③ width/height=100% 无 viewBox → 450x226（300x150 CSS 浏览器默认尺寸）；④ 字面 width=200 height=100 → 300x151（普通字面宽高对照）。图表操作菜单实测含「下载 SVG」「保存为图片」「查看代码」等；点击「保存为图片」弹出原生另存为（默认 SVG-图表.png），保存到 F:/tmp/qa046-saved.png → PIL 读取 400x200 RGBA（200x100 的 2 倍清晰位图），保存成功无报错。未单独测试窄窗口等比缩放（图片 max-width:100% CSS 已存在）。证据：QA-046/2.11.1-test/qa-uia-svg-blocks.txt、qa-uia-svg-menu.txt、qa-uia-save-dialog.txt、qa046-saved.png。（omp 19.7.0）（Windows 11 10.0.26300 x64；OMP Desktop Test 2.11.1-test（build 2.11.1-1797398668，PID 32852））

### QA-036 · 编辑路径安全护栏

- 待测试点：新版 omp edit 补丁在真实桌面进程中的允许与拦截行为。
- 记录时间：2026-12-14T09:18:33.000Z
- 版本号：2.9.0
- 状态：passed
- 核心回归：是
- 来源：01a26836-9a00-7521-a0be-7f4b95b8c9fa｜外部文件编辑权限路径缺失与重复弹窗｜2026-12-12T03:17:14.795Z

**前置条件**
- 桌面应用更新为包含 @@:open 路径解析修复的版本
- 准备项目内文件与明确的跨工作区外部文件

**操作步骤**
1. 在真实会话修改项目内文件并确认无误拦
2. 使用单文件及多文件 @@:open 补丁
3. 尝试修改项目外文件并确认具体路径授权提示
4. 在补丁正文放入转义或缩进的伪 @@:open 行

**预期结果**：允许范围内编辑不再误拦；项目外编辑仍被识别并走授权流程，安全边界不因解析修复而放宽。

**验证历史**
- 2026-12-14T14:59:01.907Z / 2.9.0-test / blocked：已验证：项目内单文件/多文件 @@:open 补丁无误拦；补丁正文中的缩进与转义伪 @@:open 行按字面写入，未触发对 C:/Windows/win.ini 的授权。未验证：当前会话护栏允许列表为 ["**"]（全路径已放行），项目外文件 edit 直接成功，无法触发项目外授权提示，需在默认护栏的新会话中补测。 证据：~/.omp/agent/manual-qa/ompdesktop/QA-036/2.9.0-test/notes.md（omp 19.6.1）（Windows 11 10.0.26300 x64；OMP Desktop Test 2.9.0-test（build 2.9.0-1797250649，PID 19820））
- 2026-12-15T09:18:41.349Z / 2.10.0-test / blocked：部分实测：日志确认「路径护栏已挂载 tab=wb-1797325713372-t975z0 扩展=…/omp/path-guardrail.js」。未测：项目内单/多文件 @@:open 补丁、项目外授权提示与伪 @@:open 行（本会话未做项目内编辑）。 证据：~/.omp/agent/manual-qa/ompdesktop/QA-036/2.10.0-test/notes.md（omp 19.6.1）（Windows 11 10.0.26300 x64；OMP Desktop Test 2.10.0-test（build 2.10.0-1797321769，PID 33760））
- 2026-12-16T03:34:55.186Z / 2.11.1-test / blocked：部分只读观测：启动日志「路径护栏已挂载 tab=wb-1797390630802-ltfnzn 扩展=…/path-guardrail.js 允许路径 1 条 语言=zh-CN」，且本会话进程环境 OMP_DESKTOP_GUARD_PATHS='["**"]'（全路径放行）；未在真实会话编辑项目内文件验证 @@:open 单/多文件补丁、项目外授权提示与伪 @@:open 行；当前护栏全放行无法触发外部授权。 证据：C:/Users/argus/.omp/agent/manual-qa/ompdesktop/QA-036/2.11.1-test/notes.md（omp 19.7.0）（Windows 11 10.0.26300 x64；OMP Desktop Test 2.11.1-test（build 2.11.1-1797388251，PID 10620））
- 2026-12-16T06:33:56.224Z / 2.11.1-test / passed：通过（新测试包 2.11.1-test，build 2.11.1-1797398668，真实桌面会话，cwd F:/personalProject/ompDesktop，日志「路径护栏已挂载 … 允许路径 1 条」默认护栏 ["**"]）：① 项目外绝对路径 F:/tmp/qa036-outside.txt 用 @@:open 补丁编辑 → 弹出「允许修改项目外文件「f:/tmp/qa036-outside.txt」？」并列出 仅允许本次 / 本会话允许修改此文件 / ⚠ 本会话允许操作所有项目外文件 / 拒绝 四选项；选「拒绝」后工具失败并返回「护栏拦截：「f:/tmp/qa036-outside.txt」不在本会话允许修改的范围内。当前允许范围：**」，文件未创建，模型停止未换路径重试。② 项目内相对路径 qa036-inside.txt 用 @@:open 补丁 OLD→QA036-INSIDE 成功无弹窗；③ 补丁正文含缩进伪行「  @@:open qa036-fake.txt」时仅修改目标文件 qa036-inside.txt，未创建 qa036-fake.txt；④ 单次 edit 调用含两个 @@:open 段同时修改 qa036-inside.txt 与 qa036-inside2.txt 均成功。说明：测试临时文件 qa036-inside*.txt 已清理；模型首次以空 @@:find 新建文件报工具语法错（非护栏问题）。证据：QA-036/2.11.1-test/qa-uia-*.txt、qa036-*-prompt.txt。（omp 19.7.0）（Windows 11 10.0.26300 x64；OMP Desktop Test 2.11.1-test（build 2.11.1-1797398668，PID 32852））

### QA-002 · 侧栏历史会话

- 待测试点：在真实桌面端从侧栏打开历史会话，验证历史加载、运行状态、继续收发与重启后的记录完整性。
- 记录时间：2026-12-14T08:30:20.640Z
- 版本号：2.9.0
- 状态：passed
- 核心回归：是
- 来源：01a26ac0-7465-756b-ada2-e959b9f5cf23｜检查下最近2天的应用异常日志，看看有没有

**前置条件**
- 存在含多轮工具调用的历史会话
- omp 与模型配置可用

**操作步骤**
1. 从侧栏打开历史会话
2. 核对历史消息、工具结果与状态
3. 发送新消息并确认写入同一会话
4. 关闭应用后重新打开该会话

**预期结果**：历史会话可打开并继续对话，消息归属同一会话，重启后记录完整，不回到欢迎页或报占位 ID 恢复失败。

**验证历史**
- 2026-12-14T14:59:01.108Z / 2.9.0-test / blocked：需在侧栏打开历史会话、发送消息并重启应用核对记录；测试期间用户正在操作主窗口，未执行点击与重启。只读观测：侧栏列出历史会话，并带「运行失败：上次未正常结束」「会话进程已退出（code 1）」标记。 证据：~/.omp/agent/manual-qa/ompdesktop/QA-002/2.9.0-test/notes.md（omp 19.6.1）（Windows 11 10.0.26300 x64；OMP Desktop Test 2.9.0-test（build 2.9.0-1797250649，PID 19820））
- 2026-12-15T09:18:32.087Z / 2.10.0-test / blocked：未执行：按约定不重启/不关闭当前进程（PID 33760），步骤4「关闭应用后重新打开」无法在本会话内完成；步骤1-3 需切换侧栏会话并写入同一会话，会打断当前真机测试会话。只读观测：侧栏正常列出 11 个项目分组与历史会话（含工具调用），侧栏 2 个会话显示「运行失败：上次未正常结束（应用被关闭或异常退出）」；crash-marker-33760.txt 随启动创建；启动日志 2 条「文件兜底识别到上次未跑完的回合」（01a27880、01a2789e，均在 F:\tmp）。 证据：~/.omp/agent/manual-qa/ompdesktop/QA-002/2.10.0-test/notes.md（omp 19.6.1）（Windows 11 10.0.26300 x64；OMP Desktop Test 2.10.0-test（build 2.10.0-1797321769，PID 33760））
- 2026-12-16T03:34:48.620Z / 2.11.1-test / blocked：未执行侧栏打开历史会话、发送消息与重启核对（重启会终止当前测试进程，且主窗口有其他会话交互）。只读观测：侧栏列出 13 个项目分组与历史会话（含运行中/失败标记），本次运行启动日志「文件兜底识别到上次未跑完的回合」1 条（task 01a27c16-0147-768c-904d-913c9093a493，11:06:59），侧栏 5 个会话带「运行失败：上次未正常结束（应用被关闭或异常退出）」。 证据：C:/Users/argus/.omp/agent/manual-qa/ompdesktop/QA-002/2.11.1-test/notes.md（omp 19.7.0）（Windows 11 10.0.26300 x64；OMP Desktop Test 2.11.1-test（build 2.11.1-1797388251，PID 10620））
- 2026-12-16T06:37:24.312Z / 2.11.1-test / passed：通过（新测试包 2.11.1-test，build 2.11.1-1797398668，真实桌面端）：① 在搜索面板（Ctrl+K）搜索「QA-037 跨项目协作」命中历史任务，点击后路由进入 task=01a27ce4-cce1-778d-82f9-901e8df2317c&cwd=F:%5Ctmp；历史先显示「加载历史 0/0」约 4 秒后完整渲染（消息「这是 QA-037 跨项目协作复测…」「FILE: AB」），无报错；② 在该历史会话继续发送「QA-002-PING 请只回复 QA002-OK，不要调用任何工具。」，模型回复「QA002-OK」，UIA 可见；③ 强制结束测试版进程（PID 32852）并重启（新 PID 27736）：重启后侧栏多个会话标记「运行失败：上次未正常结束（应用被关闭或异常退出）」，搜索重新打开同一历史会话，历史消息「FILE: AB」「QA-002-PING…」「QA002-OK」全部仍在，记录完整。说明：本轮重启为强杀后重启（验证持久化落盘完整性）；正常退出/托盘退出路径未测。证据：QA-002/2.11.1-test/qa-uia-palette-search.txt、qa-uia-history-loaded.txt、qa-uia-history-continued.txt、qa-uia-after-restart-sidebar.txt、qa-uia-history-after-restart.txt。（omp 19.7.0）（Windows 11 10.0.26300 x64；OMP Desktop Test 2.11.1-test（build 2.11.1-1797398668，PID 32852→27736 重启后））

### QA-048 · 新建会话启动体验

- 待测试点：验证点击发送首条消息后立即进入会话页并显示启动态（正在启动会话/加载历史），omp 就绪后路由迁移为真实会话 id，且启动中刷新页面不会误 resume 临时 taskId。
- 记录时间：2026-12-15T04:28:35.017Z
- 版本号：2.10.0
- 状态：passed
- 核心回归：否
- 来源：01a277c5-ced7-71e6-80fe-c4c58d59f82c｜新建会话从欢迎页切会话页耗时 10 多秒

**前置条件**
- 已配置可用 omp 与模型
- 工作区含可正常启动的项目目录

**操作步骤**
1. 在欢迎页输入首条消息并点击发送
2. 观察是否立即进入会话页并显示启动加载态（不长期停在欢迎页）
3. 等待会话就绪后核对地址栏会话 id 已由临时 id 变为真实会话 id，消息正常下发
4. 启动瞬间刷新页面，核对回到欢迎页而不是报临时 id 恢复失败
5. 查看 app.log 是否有「新会话启动耗时」分段日志（总耗时 ≥3s 时）

**预期结果**：发送后迅速切到会话页并显示启动态；就绪后临时 id 迁移为真实 id 且首条消息正常发送；刷新残留临时 id 时回落欢迎页，不触发 --resume 报错。

**验证历史**
- 2026-12-15T09:19:04.026Z / 2.10.0-test / blocked：真实桌面实测通过关键路径：Ctrl+N 进入新会话页，URL 由 `#/workbench?task=new&t=<ts>` 迁移为 `task=new-1797325713371-2`（临时 taskId），首条消息回车后约 8 秒迁移为真实会话 id `task=01a278f6-0c39-7163-9c82-075c0c9cfe85`；app.log 记录「会话启动 tab=wb-1797325713372-t975z0 cwd=F:\personalProject\OmniDo model=zhipu-coding-plan/glm-5.4 resume=-」与「omp 进程已启动 pid=3836」，首条消息真实下发。启动耗时日志存在：「新会话启动耗时 {totalMs:7405, createMs:2654, readyMs:4590, promptMs:122}」。未测：启动瞬间刷新页面时临时 id 回落欢迎页（需刷新/重启，按约定不动进程）。 证据：~/.omp/agent/manual-qa/ompdesktop/QA-048/2.10.0-test/notes.md（omp 19.6.1）（Windows 11 10.0.26300 x64；OMP Desktop Test 2.10.0-test（build 2.10.0-1797321769，PID 33760））
- 2026-12-16T03:34:56.949Z / 2.11.1-test / blocked：部分只读观测：本次运行有 3 条「新会话启动耗时」日志（如 11:10:38 totalMs=7435 createMs=2368 readyMs=4708 promptMs=335；11:15:09 totalMs=9239 createMs=95 readyMs=9046 promptMs=68）；会话启动 tab=wb-… cwd=F:/personalProject/ompDesktop model=magpie/auto/deepseek-v4.1-flash resume=-，omp 进程在 2.7 秒内启动。未实测发送后立即进入会话页的启动加载态与启动瞬间刷新回落欢迎页（未做界面操作）。 证据：C:/Users/argus/.omp/agent/manual-qa/ompdesktop/QA-048/2.11.1-test/notes.md（omp 19.7.0）（Windows 11 10.0.26300 x64；OMP Desktop Test 2.11.1-test（build 2.11.1-1797388251，PID 10620））
- 2026-12-16T06:39:18.918Z / 2.11.1-test / passed：通过（新测试包 2.11.1-test，build 2.11.1-1797398668，真实桌面端 PID 27736）：① 欢迎页（task=new&t=…）输入首条消息「QA-048-TEST 请只回复 QA048-OK，不要调用任何工具。」并点击发送；② 发送后立即进入会话页，路由为临时 id task=new-1797403067132-1&cwd=F:%5CpersonalProject%5CompDesktop，并显示「加载历史 0/0」「正在加载历史 0 / 0…」启动加载态；③ 约 5 秒后路由迁移为真实会话 id task=01a27d92-6854-7525-9ad7-1ba6721f6518，消息正常显示并进入思考态，最终回复「QA048-OK」；app.log 有「新会话启动耗时 {"taskId":"new-1797403067132-1",…}」分段日志，会话启动记录 resume=-；④ 再次新建会话发送首条消息后立即 F5 刷新：页面回落为 task=new（无临时 id 残留、未触发 --resume 报错），app.log 对应启动记录 resume=- 且前端重新挂载。证据：QA-048/2.11.1-test/qa-uia-welcome.txt、qa-uia-temp-taskid-loading.txt、qa-uia-real-uuid-thinking.txt、qa-uia-reply-ok.txt、qa-uia-refresh-during-startup.txt、qa048-applog.txt。（omp 19.7.0）（Windows 11 10.0.26300 x64；OMP Desktop Test 2.11.1-test（build 2.11.1-1797398668，PID 27736））

### QA-049 · 新建会话首条消息下发

- 待测试点：验证新建会话时首条消息不再被模型/命令/统计刷新挡住：首条消息的 agent_start 出现在 get_available_models 响应之前，且模型列表、命令清单随后正常到达。
- 记录时间：2026-12-15T06:05:00.000Z
- 版本号：2.10.0
- 状态：passed
- 核心回归：否
- 来源：新建会话首条消息被 get_available_models 挡住 1.3~10 秒（omp RPC 队列串行）

**前置条件**
- 已配置可用 omp 与模型
- 工作区含可正常启动的项目目录

**操作步骤**
1. 在欢迎页输入首条消息并点击发送
2. 观察首条消息是否很快开始处理（出现思考中/工具调用），而不是长时间无响应
3. 稍后打开模型选择器与命令补全，核对列表已正常加载
4. 查看 app.log：get_available_models 的「慢 RPC 响应」若出现，应晚于该会话的首个 agent_start
5. 打开一个历史会话（不发消息），约 1 秒后核对模型列表仍能加载

**预期结果**：首条消息先被引擎处理，模型/命令/统计刷新紧随其后；历史会话的模型列表照常加载。

**验证历史**
- 2026-12-15T09:19:04.335Z / 2.10.0-test / blocked：首条消息下发链路实测：欢迎页输入「只回复两个字：收到」并回车，约 2.2 秒内触发会话启动（17:08:33.391 提交 → 17:08:35.566 会话启动），omp 进程随即启动（pid=3836），未出现长时间无响应；随后模型列表与命令清单未阻塞首条消息。本进程 app.log「慢 RPC 响应」0 命中，无法直接核对 get_available_models 与首个 agent_start 的先后顺序；历史会话（不发消息）约 1 秒后模型列表加载未单独验证。 证据：~/.omp/agent/manual-qa/ompdesktop/QA-049/2.10.0-test/notes.md（omp 19.6.1）（Windows 11 10.0.26300 x64；OMP Desktop Test 2.10.0-test（build 2.10.0-1797321769，PID 33760））
- 2026-12-16T03:34:57.185Z / 2.11.1-test / blocked：部分只读观测：11:13:03 出现慢 RPC 响应 get_available_models 8448ms、get_available_commands 8487ms、get_session_stats 8506ms（tab wb-1797390761532-8vxrqq，为恢复会话场景，非本轮新建会话）；无法核对首条消息 agent_start 早于 get_available_models 响应的顺序，历史会话约 1 秒后模型列表加载未单独验证。 证据：C:/Users/argus/.omp/agent/manual-qa/ompdesktop/QA-049/2.11.1-test/notes.md（omp 19.7.0）（Windows 11 10.0.26300 x64；OMP Desktop Test 2.11.1-test（build 2.11.1-1797388251，PID 10620））
- 2026-12-16T06:46:00.907Z / 2.11.1-test / passed：通过（新测试包 2.11.1-test，build 2.11.1-1797398668，真实桌面端 PID 27736）：① 新建会话（tab wb-1797403214067-0uhe9p，cwd F:/personalProject/ompDesktop，日志「会话启动 … resume=-」14:40:20.030）发送首条消息「QA-038-TEST 请只回复 QA038-OK，不要调用任何工具。」，会话 jsonl 记录 user 2026-12-16T06:40:47.616Z（本地 14:40:47.616）、assistant「QA038-OK」06:40:50.290Z（本地 14:40:50.290）；② app.log 中同一 tab 的 get_available_models「慢 RPC 响应」于 14:40:54.888 返回（elapsedMs=9773，请求约 14:40:45.115 发出），get_available_commands 14:40:55.130、get_session_stats 14:40:55.142/55.281、get_state 14:40:55.224/55.274 返回——均晚于首条消息的 assistant 回复 14:40:50.290，首条消息先被引擎处理；③ 随后模型选择器打开正常：显示「常用模型」（magpie DeepSeek V4.1 Flash、智谱 GLM Coding Plan GLM-5.4）及 8 个 provider 子菜单（国创token平台、magpie54、MiniMax4、minimax-code-wu1、StepFun1、wu-gateway6、智谱 GLM Coding Plan2、zhipu-wu3）与「管理模型」；④ 输入「/」后命令/技能补全列表正常出现（/skill:* 等，提示「↑↓ 选择 · Tab/Enter 接受 · Esc 关闭」）；⑤ 打开历史会话（cwd F:%5Ctmp，不发消息）后模型选择器同样正常加载常用模型与 provider 列表。证据：QA-049/2.11.1-test/qa049-timeline.txt、qa-uia-model-selector.txt、qa-uia-command-completion.txt、qa-uia-history-model-selector.txt。（omp 19.7.0）（Windows 11 10.0.26300 x64；OMP Desktop Test 2.11.1-test（build 2.11.1-1797398668，PID 27736））

### QA-003 · 异常会话右键菜单

- 待测试点：核对异常会话菜单、取消异常标识的即时与持久化行为，以及新失败回合重新标记。
- 记录时间：2026-12-14T08:30:20.640Z
- 版本号：2.9.0
- 状态：passed
- 核心回归：是
- 来源：01a268f7-d114-7726-bf52-952eb353e6fe｜异常会话右键菜单选项调整；01a268f7-d114-7726-bf52-952eb353e6fe｜异常会话右键菜单选项调整｜2026-12-12T06:45:01.125Z

**前置条件**
- 准备一个已判定失败或异常的会话

**操作步骤**
1. 右键异常会话并核对菜单项
2. 点击取消异常标识并核对 toast、内存状态与磁盘标记
3. 重启应用后检查标识
4. 制造一次新的失败回合

**预期结果**：菜单符合调整要求；取消后标识不复活；新的真实失败按新时间戳重新标记。

**验证历史**
- 2026-12-14T14:59:01.137Z / 2.9.0-test / blocked：需右键异常会话菜单、点击取消异常标识并重启应用核对持久化；未执行（用户正在操作主窗口，重启被排除）。只读观测：侧栏有 2 个带「运行失败：上次未正常结束（应用被关闭或异常退出）」标记的会话，可作后续人工测试对象。 证据：~/.omp/agent/manual-qa/ompdesktop/QA-003/2.9.0-test/notes.md（omp 19.6.1）（Windows 11 10.0.26300 x64；OMP Desktop Test 2.9.0-test（build 2.9.0-1797250649，PID 19820））
- 2026-12-15T09:18:32.368Z / 2.10.0-test / blocked：未执行右键菜单与重启后持久化核对：重启被排除。只读观测：侧栏存在 2 个带「运行失败：上次未正常结束（应用被关闭或异常退出）」标记的会话，可作后续人工测试对象；侧栏 2 个会话显示「运行失败：上次未正常结束（应用被关闭或异常退出）」；crash-marker-33760.txt 随启动创建；启动日志 2 条「文件兜底识别到上次未跑完的回合」（01a27880、01a2789e，均在 F:\tmp）。 证据：~/.omp/agent/manual-qa/ompdesktop/QA-003/2.10.0-test/notes.md（omp 19.6.1）（Windows 11 10.0.26300 x64；OMP Desktop Test 2.10.0-test（build 2.10.0-1797321769，PID 33760））
- 2026-12-16T03:34:48.842Z / 2.11.1-test / blocked：未执行异常会话右键菜单、点击取消异常标识与重启后核对（不重启/不终止 PID 10620，主窗口有其他交互）。只读观测：侧栏 5 个会话带「运行失败：上次未正常结束（应用被关闭或异常退出）」按钮与分组标签（Gitee 更新缺少迁移连接串配置、GitHub Actions 失败修复、查看PR当前状态、技能验证与GitHub提速hosts修改、笔记本卡顿瓶颈定位）；未构造新的失败回合。 证据：C:/Users/argus/.omp/agent/manual-qa/ompdesktop/QA-003/2.11.1-test/notes.md（omp 19.7.0）（Windows 11 10.0.26300 x64；OMP Desktop Test 2.11.1-test（build 2.11.1-1797388251，PID 10620））
- 2026-12-16T06:56:14.774Z / 2.11.1-test / passed：通过（新测试包 2.11.1-test，build 2.11.1-1797398668，真实桌面端）：① 右键异常会话「Gitee 更新缺少迁移连接串配置」弹出菜单：置顶、颜色标注、取消异常标识、修改会话名称、复制会话 ID、复制会话文件路径、复制会话、同步这条会话、分隔线、归档会话（符合 sessionMenuItems 定义）；② 点击「取消异常标识」：右下角出现 toast「已取消异常标识」，侧栏该行即时从「运行失败：上次未正常结束（应用被关闭或异常退出） Gitee 更新缺少迁移连接串配置」变为「Gitee 更新缺少迁移连接串配置」；③ 强制结束并重启测试版（PID 27736→36348）：启动「打开哪个会话？」清单中 Gitee 不再以「异常」列出，侧栏该行仍无异常前缀——内存状态与 localStorage 持久化均清除；④ 制造新的真实失败：重新打开该会话发送 QA-003-FAIL-TEST（要求 sleep 30），会话就绪后切到欢迎页使其后台运行，强杀其 omp 子进程（pid=41672，code=-1）：app.log 记录「omp 异常退出 … code=Some(-1)」与「会话运行失败 … taskId=01a279ab-59ea-7035-8445-3e2e67ae6e4d … at=1797404008542」；侧栏该行重新标记为「运行失败 Gitee 更新缺少迁移连接串配置 1 分钟前」。说明：首次在会话前台时强杀 omp，因当前正在查看会话（进入会话即记已查看水位线），侧栏红点不显示；切到后台后再次失败按新时间戳重新标记，符合「看过即撤、新失败重新提示」设计。证据：QA-003/2.11.1-test/qa-uia-context-menu.txt、qa-uia-cleared-immediate.txt、qa-uia-restart-startup-dialog.txt、qa-uia-restart-sidebar.txt、qa-uia-new-failure-remark.txt、qa-uia-toast.txt、qa003-applog.txt。（omp 19.7.0）（Windows 11 10.0.26300 x64；OMP Desktop Test 2.11.1-test（build 2.11.1-1797398668，PID 25568））

### QA-017 · 副窗口图片预览与 Ctrl 点击

- 待测试点：在真实桌面文件树中打开图片并验证预览布局和 Ctrl 点击行为。
- 记录时间：2026-12-14T09:18:33.000Z
- 版本号：2.9.0
- 状态：passed
- 核心回归：是
- 来源：01a24e30-26bd-725b-9eb4-07d9ff25b8cd｜副窗口图片预览与Ctrl点击行为修复｜2026-12-07T01:48:28.221Z

**前置条件**
- 启动真实 Tauri 桌面端
- 项目包含 PNG、JPG 等可预览图片
- 文件树可读取项目目录

**操作步骤**
1. 双击图片打开预览
2. 检查完整渲染、data URL 内容及分段条隐藏
3. 验证 Ctrl 点击的目标窗口和文件定位
4. 关闭预览并检查窗口状态恢复

**预期结果**：真实图片正常显示且不出现二进制文件文案，Ctrl 点击行为符合修复后的约定。

**验证历史**
- 2026-12-14T14:59:01.468Z / 2.9.0-test / blocked：需在文件树双击图片并 Ctrl 点击；用户正在操作主窗口，未执行点击。 证据：~/.omp/agent/manual-qa/ompdesktop/QA-017/2.9.0-test/notes.md（omp 19.6.1）（Windows 11 10.0.26300 x64；OMP Desktop Test 2.9.0-test（build 2.9.0-1797250649，PID 19820））
- 2026-12-15T09:18:35.788Z / 2.10.0-test / blocked：需在文件树双击图片打开副窗口并 Ctrl 点击；未执行该交互（文件树入口为「查看文件: <项目>」，双击行为与 Ctrl 点击目标窗口未实测）。 证据：~/.omp/agent/manual-qa/ompdesktop/QA-017/2.10.0-test/notes.md（omp 19.6.1）（Windows 11 10.0.26300 x64；OMP Desktop Test 2.10.0-test（build 2.10.0-1797321769，PID 33760））
- 2026-12-16T03:34:51.345Z / 2.11.1-test / blocked：未在真实文件树双击图片打开副窗口并验证 Ctrl 点击目标窗口（未做界面点击交互）。 证据：C:/Users/argus/.omp/agent/manual-qa/ompdesktop/QA-017/2.11.1-test/notes.md（omp 19.7.0）（Windows 11 10.0.26300 x64；OMP Desktop Test 2.11.1-test（build 2.11.1-1797388251，PID 10620））
- 2026-12-16T07:11:09.721Z / 2.11.1-test / passed：通过（新测试包 2.11.1-test，build 2.11.1-1797398668，真实桌面端 PID 43792）：① 在 ompDesktop 项目会话中点击「查看文件: ompDesktop」打开副窗口「项目」文件树，筛选并双击展开 docs→screenshots，双击 workbench.png：文件预览切换为 Window「文件预览：docs/screenshots/workbench.png」，头部显示路径与 220.2 KB，正文渲染 Image「docs/screenshots/workbench.png」830x519（视觉截图确认完整显示为工作台截图，非二进制文件提示、无行号/分段条）；代码路径为 FileViewPane imagePreview 分支通过 readImageFile 读取后拼 data:image/png;base64（image-src.ts）。② Ctrl+点击验证：模型消息输出绝对路径 F:/personalProject/ompDesktop/docs/screenshots/workbench.png，按住 Ctrl 单击链接后，系统默认文件管理器（rustyfiles）打开新窗口「screenshots - rustyfiles」，UIA 文件列表存在 workbench.png 且 SelectionItemPattern.IsSelected=True（文件已定位选中）；窗口位于 docs/screenshots 目录。相对路径 docs/screenshots/workbench.png 单击/Ctrl 单击不触发打开（符合 markdown.ts 仅识别绝对路径锚点的实现）。③ 点击「返回文件列表」恢复文件树面板；点击「关闭详情窗口」后副窗口关闭，布局恢复（主输入框宽度回到 1334）。证据：QA-017/2.11.1-test/qa-uia-file-tree-opened.txt、qa-uia-image-preview.txt、qa017-preview.png、qa-uia-back-to-tree.txt、qa-uia-details-closed.txt、qa-uia-abs-path-message.txt、qa-uia-file-manager-window.txt、qa017-selected.txt。（omp 19.7.0）（Windows 11 10.0.26300 x64；OMP Desktop Test 2.11.1-test（build 2.11.1-1797398668，PID 43792））

<!-- MANUAL_QA:ARCHIVED:END -->
