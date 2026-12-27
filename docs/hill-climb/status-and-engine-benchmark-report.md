# Aetheria — 爬山迭代总结、引擎现状、现代引擎对标与 Rubric v5 提案

- **日期：** 2026-12-27
- **分支 / HEAD：** `main` @ `65fd7a1`（与 `origin/main` 同步）
- **战略方向：** 聚焦游戏引擎本体打磨与 AI 原生能力（不以发布可玩游戏为目标）
- **追踪账本：** [ledger.json](ledger.json) · [rubric.md](rubric.md) · [hill_climb_audit.mjs](../../scripts/hill_climb_audit.mjs) · [rubric_v5.mjs](../../scripts/hill_climb/rubric_v5.mjs)

---

## 1. 执行摘要与总评分

在多智能体与主流程协作完成的 **16 轮记录迭代（Spin 0–15）** 中，Aetheria 从一个存在 `19` 个 `> 1,000` 行巨石文件（最大单文件 `3,585` 行）的 H1–H7 基线，演进为一个严格模块化、主循环已全链路串联、具备真实热重载与性能/压测门禁的 2D AI 原生游戏引擎：**Rubric v1、v2、v3、v4 全部达到 `100.00 / 100.00`**，全部 `389` 个生产文件与 `11` 个脚本文件均严格不超过 `600` 行。

### 核心指标一览（Spin 15 验证后实测数据）

| 指标 | 数值 |
| :--- | :--- |
| **Rust Workspace Crates** | **`19`** 个 crate（`340` 个生产 `.rs` 文件 / `91,398` 生产 LOC；Spin 12 新增 `aetheria-guest-sdk`） |
| **集成测试代码** | `23,062` LOC（`crates/*/tests/`） |
| **WGSL 着色器** | `5` 个着色器文件（`841` LOC） |
| **Director Console / Web 运行时（`viewer/`）** | `49` 个生产 `.ts`/`.tsx` 文件（`12,526` 生产 LOC） |
| **审计与验证脚本（`scripts/`）** | `11` 个 `.mjs` 文件（`2,367` LOC；最大 `356` LOC，含新增 `rubric_v5.mjs`） |
| **Protocol / CLI / MCP 命令面** | `17` 个命名空间，`50` 条核心注册命令（JSON Schema 2020-12）+ CLI `bench mcp-eval` / `daemon --watch` |
| **最大生产文件** | `crates/aetheria-verify/src/mcp_eval.rs`（`600` LOC） |
| **依赖边界 / 清单 / `unsafe` 违规** | `0` 个边界违规 · `0` 个未使用 workspace 依赖 · `19/19` crate 具 `//!` 文档 · `crates/aetheria-wasm/` 之外 `0` 处 `unsafe` |
| **跨平台确定性（原生与 WASM）** | `11/11` BLAKE3 检查点逐字节一致（原生 `5,618` ticks/s · WASM `2,619` ticks/s） |
| **Release WASM 体积** | `4,418,127` 原始字节 / **`1,375,994` gzip 字节**（占 `2,097,152` 预算的 **`65.6%`**，较 Spin 10 的 `85.3%` 降低 `19.7` 个百分点，余量约 `721 KB`） |

### 多维度评分总览

| 评估视角 | 分数 | 说明 |
| :--- | ---: | :--- |
| **内部爬山评分 — Rubric v1** | **100.00 / 100.00** | Spin 3 达成；Spin 15 零回退 |
| **内部爬山评分 — Rubric v2** | **100.00 / 100.00** | Spin 7 达成；Spin 15 零回退 |
| **内部爬山评分 — Rubric v3** | **100.00 / 100.00** | Spin 10 达成；Spin 15 零回退 |
| **内部爬山评分 — Rubric v4** | **100.00 / 100.00** | Spin 15 登顶；主循环集成、热重载、压测与一键 Web 包收口 |
| **内部爬山评分 — Rubric v5（已定义待审阅）** | **10.00 / 100.00** | 轻量化 P1 基线自动通过 `10/10`；P2–P6 共 `90` 分待晋升后攀爬 |
| **外部成熟度 — AI 原生 2D 游戏引擎** | **88 / 100** | 较 Spin 10（`82 / 100`）提升 **`+6` 分** |
| ↳ *AI 原生确定性、可观测性与自动化 QA* | **97 / 100** | 较 Spin 10（`96 / 100`）提升 `+1`：新增 `SpecWatcher`、`McpAgentEvalHarness` 与反事实追踪 UI |
| ↳ *通用独立 2D 游戏引擎能力* | **78 / 100** | 较 Spin 10（`71 / 100`）提升 **`+7`**：`EngineApp`、`NavMesh2D`、CCD、`guest-sdk`、渲染/音频实时串联、`TextShaper`、流式 BGM、UDP/WebRTC 压测与一键 `runtime.js` 包 |

> **为什么内部 Rubric v1–v4 全满，外部成熟度是 `88/100`？**
> Rubric v4 已经消除了上一轮最大的短板——将孤立模块串联进实时渲染/音频/仿真主循环、压低 WASM 体积到 `65.6%`、补齐 `EngineApp`/`NavMesh2D`/`guest-sdk`/热重载守护/压测与 `runtime.js` Web 包。但距离商业级 2D 引擎（Godot 4 / Unity 2D）的创作工艺与 AI 自主创作闭环，仍缺少 **二进制内容寻址资产包（`.apkg`）、复合碰撞与单向斜坡、RVO 群体避障、2D 骨骼动画/IK、数据驱动材质、可交互 UI 控件、确定性 PCG、MCP 一等根因定位命令与语义场景补丁**——这些正是 **Rubric v5** 的目标。

---

## 2. 团队在爬山迭代中完成了什么（Spins 0–15）

### 2.1 完整 Spin 演进表（[ledger.json](ledger.json)）

| Spin | Rubric | 得分 | 增量 | 生产文件 | `>1000` | `>800` | `>600` | 最大文件（LOC） | 核心交付内容 | 提交 |
| ---: | :---: | ---: | ---: | ---: | ---: | ---: | ---: | :--- | :--- | :--- |
| **0** | v1 | `63.00` | 基线 | 178 | 19 | 26 | — | `aetheria-wasm/src/lib.rs` (3,585) | 基线审计、Rubric v1、`hill_climb_audit.mjs` | `2d5ba7d` |
| **1** | v1 | `85.04` | `+22.04` | 242 | 11 | 18 | — | `webgpuPresenter.ts` (1,649) | 拆分 8 个巨石模块；新增 ECS `SceneHierarchy` 与 `ChangeTracker`；CI/文档/`wasm-check` 达到 P6 `10/10` | `2d5ba7d` |
| **2** | v1 | `90.25` | `+5.21` | 249 | 11 | 17 | — | `webgpuPresenter.ts` (1,649) | ECS `EventBus` 与 `ObserverRegistry`；物理 `cast_shape` 与 `JointDesc`/`add_joint`；拆分 `rapier2d_backend.rs` | `2d5ba7d` |
| **3** | v1 | **`100.00`** | `+9.75` | 309 | **0** | **0** | — | `viewer/src/App.tsx` (796) | 拆完剩余全部 11 个巨石文件与 6 个 `>800` 行违规文件 | `2d5ba7d` |
| **4** | v2 | `9.00` | 基线 | 309 | 0 | 0 | 12 | `viewer/src/App.tsx` (796) | 升级 **Rubric v2**（严格 `<= 600` 行上限、现代 2D 原语、AI 原生调试、WASM 预算） | `2d5ba7d` |
| **5** | v2 | `20.00` | `+11.00` | 339 | 0 | 0 | **0** | `ABCompareView.tsx` (594) | 拆完剩余 12 个 `>600` 行文件；新增 `MAX_WASM_GZIP_BYTES` 门禁 | `2d5ba7d` |
| **6** | v2 | `70.00` | `+50.00` | 352 | 0 | 0 | 0 | `mixer_impl.rs` (599) | 18 个 crate 补齐 `//!`；`Query2`；`KinematicCharacterController2D`；`JointMotorDesc`；`NormalPointLight2D` 与 `VoicePriority`/遮挡双端对齐；`TilemapBatcher`；`CameraRig`；WIT 查询/事件；`NetTelemetry` | `2d5ba7d` |
| **7** | v2 | **`100.00`** | `+30.00` | 357 | 0 | 0 | 0 | `mixer_impl.rs` (599) | `CausalTrace` 与 `world.trace`；`SpatialNavHint`；`bisect_first_violation`；原子 `world.batch`；WASM `i64→u64` 对齐；Rubric v2 文档同步 | `2d5ba7d` |
| **8** | v3 | `10.00` | 基线 | 357 | 0 | 0 | 0 | `mixer_impl.rs` (599) | 拆分 `hill_climb_audit.mjs`（`1,107 → 170` 行，6 个子模块）；升级 **Rubric v3** | `60da671` |
| **9** | v3 | `60.00` | `+50.00` | 369 | 0 | 0 | 0 | `mixer_impl.rs` (599) | ECS `Query3` + `SystemSchedule` DAG；Prefab `extends`；`CollisionLayerMatrix` + `SensorZone`；`SimTimer`/`CooldownBank`/`Hsm`；`RenderSortKey`；`ColorGradingConfig` + `ScreenTransition`；`AnimationTrack`/`TimelinePlayer`；`MixerSnapshot`；`ScriptKvStore`（`AKV1`）；`SpectatorSession` | `af1dd67` |
| **10** | v3 | **`100.00`** | `+40.00` | 375 | 0 | 0 | 0 | `mixer_impl.rs` (599) | `VisualDiffReport`；`ReplayBranchReport`；`SNAPSHOT_MAX_BYTES`；`SpecHotReloader`/`SpecDiffReport`；`qa.audit`/`spec.diff`/`world.query_filtered`（`47 → 50` 命令）；CI/文档 v3 同步 | `3056c03` |
| **11** | v4 | `10.00` | 基线 | 375 | 0 | 0 | 0 | `mixer_impl.rs` (599) | 晋升 **Rubric v4**；启用 Release LTO 与 `aetheria-verify` `default-features = false`，WASM gzip 体积 `85.3% →` **`65.6%`**（`< 70%`） | `0318ced` |
| **12** | v4 | `33.00` | `+23.00` | 381 | 0 | 0 | 0 | `mixer_impl.rs` (599) | `EngineApp`/`EnginePlugin`/`EngineAppBuilder`；确定性 `NavMesh2D`/`find_navmesh_path`；物理运行时 CCD 开关；新增 crate `aetheria-guest-sdk` + `ScriptHostApi` `kv_get`/`kv_set`；同步 `wasm-check` | `927830d` |
| **13** | v4 | `60.00` | `+27.00` | 386 | 0 | 0 | 0 | `scriptBridge/session.ts` (597) | 将 `ColorGradingConfig`、`ScreenTransition`、`RenderSortKey`、`TilemapBatcher`、`MixerSnapshot` 全链路接入 `wgpu_backend`/`webgpuPresenter`/`PlayerRuntime`（P1 `15/15`）；新增 `TextShaper`/`GlyphAtlas`/`FontFallbackChain` 与 `StreamingAudioTrack`/`RingBufferedBgmStream` | `b494eec` |
| **14** | v4 | `85.00` | `+25.00` | 389 | 0 | 0 | 0 | `mcp_eval.rs` (600) | `SpecWatcher`/`run_daemon_with_watcher` 热重载守护；`McpAgentEvalHarness` + `aetheria bench mcp-eval`；`CounterfactualTracePanel` 与协议 `ReplayBranchReport` | `f1ad775` |
| **15** | v4 | **`100.00`** | `+15.00` | **389** | **0** | **0** | **0** | `mcp_eval.rs` (600) | `udp_webrtc_soak.rs` + `webrtcSoak.test.ts` 多端与观战压测；CPU `p50`/`p95`/`p99` + 条件编译 `wgpu` `gpu_bench.rs`；一键 `runtime.js` Web 包 + 测试；CI/文档 v4 同步 | `65fd7a1` |

### 2.2 Project QA 模块化治理前后对比

| Project QA 指标 | Spin 0（治理前） | Spin 15（当前） | 改善幅度 |
| :--- | ---: | ---: | :--- |
| 严重巨石文件（`> 1,000` LOC） | `19` | **`0`** | `-100%` |
| 违规文件（`> 800` LOC） | `26` | **`0`** | `-100%` |
| 超出 800 行的冗余总行数 | `17,357` | **`0`** | `-100%` |
| 单文件巨石 crate | `1`（`aetheria-wasm`） | **`0`** | `-100%` |
| 超过 600 行的生产文件 | `> 40` | **`0`**（共 `389` 个） | `-100%` |
| 超过 600 行的脚本 | `1`（`1,107` LOC） | **`0`**（共 `11` 个，最大 `356` LOC） | `-100%` |
| 最大单文件行数 | `3,585` LOC | **`600` LOC** | `-83.3%` |
| 单向仿真依赖违规 | `0` | **`0`** | 保持清零 |
| 未使用的 workspace 依赖 | `1`（`aetheria-player`） | **`0`** | 已清理 |
| Crate 级 `//!` 文档覆盖率 | 不完整 | **`19 / 19` crate** | `100%` |

---

## 3. 当前游戏引擎现状（全模块盘点）

### 3.1 Workspace Crates 与子系统清单（19 个 Crate + Viewer + Scripts）

| 组件 | 生产文件 | 生产 LOC | 核心能力 | 状态 |
| :--- | ---: | ---: | :--- | :--- |
| `aetheria-math` | 6 | 1,880 | 定点数 `i64` bp 数学、`libm` 三角函数、`ChaCha8Rng` 流、规范化 `f32`/`f64`、`BLAKE3` 哈希 | 生产级稳固 |
| `aetheria-ecs` | 21 | 4,681 | Sparse-Set ECS、最小索引 `EntityId` 回收、`SchemaRegistry`、`postcard` 快照、结构化 Diff、`SceneHierarchy`、`ChangeTracker`、`EventBus`/`ObserverRegistry`、`Query2`/`Query3`、`SystemSchedule` DAG | 生产级稳固 |
| `aetheria-physics` | 12 | 3,250 | `rapier2d`（`enhanced-determinism`，禁 SIMD）、射线/重叠/`cast_shape`、`JointDesc`/`JointMotorDesc`、`KinematicCharacterController2D`、`CollisionLayerMatrix`、`SensorZone`、运行时 CCD 开关（`set_ccd_enabled`/`is_ccd_enabled`） | 扎实；待补复合碰撞与单向斜坡 |
| `aetheria-spec` | 30 | 8,526 | TOML 模式编译器（`schemars` 1.0）、ASCII/RLE 瓦片图、自动平铺、Prefab `extends` 继承、LDtk/Tiled 导入器、确定性 PNG/WAV `ingest`、`SpecHotReloader`/`SpecDiffReport` | 扎实；待补 `.apkg` 资产包与材质资产 |
| `aetheria-script` | 19 | 4,921 | Tier-1 行为 IR、Tier-2 WIT `aetheria:sim@0.2.0`、`wasmtime-host`（燃料限制、NaN 规范化、热重载）、`StaticGuestPlugin`、查询/事件/`ScriptKvStore`（`AKV1`） | 生产级稳固 |
| `aetheria-guest-sdk` | 3 | 519 | *Spin 12 新增*：高层插件 SDK（`GuestPlugin`/`GuestHost`/`define_guest_plugin!`），屏蔽底层 WIT 样板并支持 `wasm32` | 生产就绪（轻薄清晰） |
| `aetheria-sim` | 17 | 3,792 | 统一 `EngineApp`/`EnginePlugin`/`EngineAppBuilder`、固定 60 Hz `SimRunner`、`InputFrame` v1/v2、`SnapshotRingBuffer`、`CausalTrace`/`TickTraceReport`、可选 `ChromeTrace` | 生产级稳固；待补回放增量压缩 |
| `aetheria-gameplay` | 17 | 5,243 | 俯视角/横版运动学、战斗核心、状态效果、背包经济、空间 AI、确定性 `NavMesh2D`/`NavPolygon`/`find_navmesh_path`、`SimTimer`/`CooldownBank`/`Hsm` | 扎实；待补 RVO 群体避障与 PCG |
| `aetheria-blueprint` | 15 | 3,605 | 2D 动作肉鸽蓝图薄兼容层 + 10k-tick 规范基准与 CPU `p50`/`p95`/`p99` `perf_budget` 门禁 | 生产级稳固 |
| `aetheria-perception` | 9 | 2,588 | Tier-0 JSON 摘要、`SpatialNavHint`、Tier-1 `tiny-skia` 光栅化、DrawList IR、紧包围盒聚类 `VisualDiffReport` | 行业领先 |
| `aetheria-render` | 35 | 9,476 | 7-pass `wgpu 31` 渲染图、`Normal2D` G-buffer、SDF 软阴影、Bloom/AgX、`RenderSortKey`/`TilemapBatcher`/`ColorGradingConfig`/`ScreenTransition` 已接入主循环、`AnimationTrack`/`TimelinePlayer`、条件编译 `gpu_bench` | 扎实；待补 2D 骨骼/IK 与材质注册表 |
| `aetheria-audio` | 17 | 5,176 | `SoftwareMixerBackend`、双二阶滤波/混响/侧链压限 DSP、`AdaptiveMusicController`、`VoicePriority`/遮挡、`symphonia` 解码、`MixerSnapshot` 已串联、`StreamingAudioTrack`/`RingBufferedBgmStream` 流式 BGM | 扎实；待补总线图与程序化合成 |
| `aetheria-ui` | 19 | 4,786 | 声明式 `ui/*.toml`、Flex 布局、九宫格、富文本、焦点/手柄导航、缓动、数据绑定、`TextShaper`/`ShapedText`/`GlyphAtlas`/`FontFallbackChain`（Spin 13） | 扎实；待补交互控件（滚动/输入/滑块） |
| `aetheria-player` | 16 | 4,871 | `PlayerRuntime` 已接入调色/转场/瓦片合批/音频快照、`FrameClock`、`*.save.json`、`winit`+`wgpu::Surface`+`cpal`+`gilrs` | 就绪；`native-desktop` 离线缓存缺失 |
| `aetheria-net` | 13 | 2,825 | GGPO `RollbackSession`、`SimFaultTransport`、`UdpTransport`、`NetTelemetry`、`SpectatorSession`/`SnapshotCatchupFrame`、`udp_webrtc_soak.rs` 多端与晚加入压测 | 扎实；待补断线重连压测 |
| `aetheria-verify` | 35 | 10,496 | 不变量监控、可达性求解、`rayon` 机器人、`ddmin`、`FeelReport`、`McpAgentEvalHarness`（`pass_at_1`/`total_tokens`）、`net_fuzz`、`bisect_first_violation`、`compare_replay_branches` | 行业领先 |
| `aetheria-protocol` | 33 | 8,586 | 单一真相源注册表（`17` 命名空间 / `50` 条核心命令）、JSON Schema 2020-12、`world.trace`/原子 `world.batch`/`qa.audit`/`spec.diff`/`world.query_filtered`/`ReplayBranchReport`、一键 `runtime.js` `build.package` | 行业领先；待晋升 `pcg.generate`/`verify.bisect`/`scene.patch`/`ui.inspect` |
| `aetheria-cli` | 11 | 2,957 | `aetheria` CLI、`aetheriad` HTTP/Unix JSON-RPC + `SpecWatcher`/`run_daemon_with_watcher` 热重载守护、纯净 `stdio` `rmcp` MCP 服务、`bench mcp-eval` | 扎实 |
| `aetheria-wasm` | 12 | 3,220 | 零胶水 `extern "C"` WASM 导出（32 个 `#[unsafe(no_mangle)]` 符号）、Release LTO + 精简特征，gzip 仅占预算 **`65.6%`** | 生产级稳固 |
| `viewer/` | 49 | 12,526 | React 19 + TS/Vite 导演控制台：`WebGPU → WebGL2 → Tier-1`、已串联调色/转场/排序、`WebAudioBackend`、`scriptBridge`（`AKV1`）、`CounterfactualTracePanel`、`webrtcSoak.test.ts` | 扎实 |
| `scripts/` | 11 | 2,367 | 模块化 `hill_climb/` 审计套件（v1–v5，最大 `356` LOC）、三架构确定性对比、WASM 确定性与 `< 70%` 体积门禁 | 生产级稳固 |

### 3.2 最新验证门禁快照（Commit `65fd7a1`）

- **爬山评分：** Rubric v1 **`100.00/100`** · v2 **`100.00/100`** · v3 **`100.00/100`** · v4 **`100.00/100`**（`--strict-boundaries` 退出码 `0`）；v5 基线 **`10.00/100`**（P1 轻量化约束 `10/10` 通过）
- **静态与跨目标检查：** `cargo fmt --all -- --check` **PASS** · `cargo clippy --offline --workspace --all-targets -- -D warnings` **PASS** · `cargo wasm-check --offline`（15 个 crate，含 `aetheria-guest-sdk`）**PASS** · `feature-guard` & `unsafe-check` **PASS**
- **测试套件：**
  - Rust（workspace + `wasmtime-host` + `audio-codecs` + `wgpu-backend`）：**565 通过，0 失败，1 忽略，3 跳过** *（沙箱阻止了 `aetheria-cli/tests/cli_and_mcp.rs` 中 3 个绑定 socket 的测试）*
  - `viewer`：`tsc --noEmit` + **69/69 测试** + `vite build`（`396ms`）**PASS**
  - *注：`aetheria-player --features native-desktop` 可选依赖（`gilrs`/`winit`/`cpal`）在离线环境中缺失缓存，在联网 CI 中验证。*
- **确定性与体积预算：**
  - 原生（`aarch64-apple-darwin`）：`10,000` ticks 耗时 `1,780.0 ms`（**`5,618` ticks/s**），**`11/11`** 规范哈希一致，`violations=0`
  - WASM（`wasm32-unknown-unknown`）：`10,000` ticks 耗时 `3,817.9 ms`（**`2,619` ticks/s**），**`11/11`** 规范哈希一致，**`12/12`** ABI 导出通过
  - Release WASM 体积：`4,418,127` 原始字节 / **`1,375,994` gzip 字节**（占 `2,097,152` 预算的 **`65.6%`**，余量约 **`721 KB`**）

---

## 4. 与现代游戏引擎的客观对标与剩余差距

### 4.1 12 维度横向评分对比（1–10 分制）

| 评估维度 | Aetheria（Spin 15） | 较 Spin 10 | Godot 4 | Bevy | Unity 2D | UE5 | Aetheria 当前定位说明 |
| :--- | :---: | :---: | :---: | :---: | :---: | :---: | :--- |
| **1. 跨架构确定性与时间旅行** | **10** | — | 3 | 4 | 3 | 2 | 三架构 10k-tick 逐字节一致、`postcard` 快照、O(1) 回溯、反事实分支对比 |
| **2. AI 可观测性、感知与自动 QA** | **10** | — | 3 | 3 | 4 | 3 | Tier-0/1/2 金字塔、`SpatialNavHint`、`VisualDiffReport`、二分器、`McpAgentEvalHarness`、`FeelReport`、`net_fuzz` |
| **3. Agent 协议 / CLI / MCP 原生性** | **10** | — | 3 | 2 | 4 | 3 | 单一真相源 50 命令 + `SpecWatcher` 热重载守护 + `CounterfactualTracePanel` + `bench mcp-eval` |
| **4. 代码模块化与安全纪律** | **9.5** | — | 6 | 8 | 5 | 4 | FFI 外零 `unsafe`、`389` 个生产文件与 `11` 个脚本全部 `<= 600` 行、`19/19` crate 具 `//!` 文档 |
| **5. ECS、场景图与统一运行时** | **8.5** | `+0.5` | 9 | 9.5 | 8.5 | 8 | 新增 `EngineApp`/`EnginePlugin`/`EngineAppBuilder` 统一生命周期并串联 `SystemSchedule`/`SceneHierarchy`/`SensorZone` |
| **6. 2D 物理与寻路** | **8.5** | `+1.0` | 9 | 7.5 | 9 | 6 | 新增确定性 `NavMesh2D` + 漏斗平滑与运行时 CCD 开关；缺复合碰撞、单向斜坡与 RVO 群体避障 |
| **7. 2D 渲染、着色器、光照与动画** | **8.0** | `+1.0` | 9.5 | 8 | 9.5 | 7 | `RenderSortKey`/`ColorGradingConfig`/`ScreenTransition`/`TilemapBatcher` 已全链路串联 + `gpu_bench`；缺 2D 骨骼/IK 与材质资产注册表 |
| **8. 音频 DSP、混音与流式播放** | **8.5** | `+1.0` | 8.5 | 6.5 | 9 | 9 | `MixerSnapshot` 已接入 `PlayerRuntime`，新增 `StreamingAudioTrack` 环形缓冲流式 BGM；缺子混音总线图与零资产程序化合成 |
| **9. 游戏内 UI、文字排版与本地化** | **7.5** | `+1.0` | 9.5 | 6 | 9 | 8 | 新增 `TextShaper`/`ShapedText`/`GlyphAtlas`/`FontFallbackChain`；缺可交互控件（滚动/输入/滑块）与实时 `ui.inspect` |
| **10. 脚本开发体验与热重载** | **7.5** | `+1.5` | 9.5 | 7.5 | 9 | 8 | 新增 `aetheria-guest-sdk`（`define_guest_plugin!`）与 `SpecWatcher` 守护热重载；距商业级调试器/热更新体验仍有差距 |
| **11. 回滚联机与网络工程** | **8.0** | `+0.5` | 6.5 | 6 | 7 | 8.5 | 新增回环 UDP + `SpectatorSession` 与 WebRTC 多端长时压测；待补断线重连压测与回放增量压缩 |
| **12. 打包分发、资产与生态成熟度** | **6.5** | `+2.0` | 10 | 6.5 | 10 | 9.5 | 新增一键 `runtime.js` Web 包且 WASM 降至 `65.6%`；缺 `.apkg` 二进制资产包、无头启动冒烟脚本与社区生态 |
| **AI 原生引擎加权均分** | **8.8 / 10** | **`+0.6`** | 6.8 | 6.2 | 7.3 | 6.5 | **AI 原生核心护城河持续扩大** |
| **通用独立 2D 引擎均分** | **7.8 / 10** | **`+0.7`** | 8.7 | 7.0 | 8.6 | 7.3 | **已明显超越 Bevy 2D 基础体验，逐步逼近 Godot 4 / Unity 2D** |

### 4.2 当前仍存在的 6 个下一阶段差距（驱动 Rubric v5）

1. **缺少内容寻址二进制资产包（`.apkg`）与 VFS：** 目前资产仍依赖散落文件/TOML 路径加载，缺少统一的 `AssetPack`、内容哈希校验、`AssetServer`/`AssetHandle` 热失效机制以及打包进 Web/桌面产物的单一 `assets.apkg`。
2. **缺少 2D 骨骼动画/IK 与数据驱动自定义材质：** 帧序列与关键帧轨道已齐全，但缺少现代 2D 角色常用的 `Skeleton2D`/`Bone2D`/`TwoBoneIk2D`；着色器与后处理参数也还缺乏 TOML 驱动的 `MaterialAsset`/`ShaderUniformBlock`/`MaterialRegistry`。
3. **缺少复合碰撞体、单向平台/斜坡与 RVO 群体避障：** `KinematicCharacterController2D` 与 `NavMesh2D` 已就绪，但复杂地形与多单位战斗仍需要 `Compound` 碰撞体、最大坡角/单向平台处理，以及与寻路联动的确定性 `RvoSolver2D` 群体局部避障。
4. **缺少可交互 UI 控件与实时检视命令：** `aetheria-ui` 已具备字体整形回退，但表单/列表/设置界面常用的有状态 `ScrollView`、`TextInput`、`Slider` 及供 AI 实时检查焦点/树结构的 `ui.inspect` 仍待补齐；音频侧同样缺 `AudioBusGraph` 与零资产 `ProceduralSynth`。
5. **AI 自主创作与根因定位命令面还可以更强：** 引擎已有 `bisect_first_violation` 与 `compare_replay_branches` 底层函数，但尚未提升为一等 MCP/CLI 命令（`verify.bisect`、`verify.branch_compare`）；同时缺乏确定性程序化关卡生成（`Wfc2D`/`BspDungeonGenerator` + `pcg.generate`）以及支持 dry-run 预览与不变量预检的语义级 `scene.patch`。
6. **打包产物无头启动冒烟与回放增量压缩：** `runtime.js` 虽已通过静态生成测试，但还缺少在 Node.js 中真正实例化打包后的 `aetheria_player.wasm` 并步进 60 tick 的冒烟脚本；回放数据也缺少紧凑无损的 RLE/Delta 编解码，以及 release 吞吐量下限门禁。

---

## 5. Rubric v5 完整定义（待审阅，未晋升）

遵循你的要求，**Pillar 1 保持极度轻量化（仅 10 分，基线自动 `10/10` 通过）**，零代码卫生折腾，将 **`90%` 的精力集中在 2D 创作工艺、资产包、程序化生成与 AI 自主根因定位**。

- **评测实现：** [rubric_v5.mjs](../../scripts/hill_climb/rubric_v5.mjs)（`206` LOC）
- **规格文档：** [rubric.md](rubric.md)
- **当前可用命令：** `node scripts/hill_climb_audit.mjs --rubric 5 --strict-boundaries`（当前得分 **`10.00 / 100.00`**）
- **晋升命令（审批后执行）：** `node scripts/hill_climb_audit.mjs --promote-v5`（要求 v1–v4 全部 `100.00 / 100.00` 且零违规）

### Rubric v5 主题：*“2D 创作工艺、资产包、PCG 与自主根因定位”*（100 分）

| 支柱 | 权重 | 检查项 ID | 验收目标 |
| :--- | ---: | :--- | :--- |
| **P1. 轻量模块化与运行时卫生** | **10 分** | `qa5.v4_invariants` (`10`) | 保持 v4 巅峰卫生：0 生产/脚本文件 `> 600` LOC、0 边界/依赖违规、19/19 crate 文档、`wasm-check` 同步（当前自动通过） |
| **P2. 资产包、复合物理与群体避障** | **20 分** | `core5.asset_pack_vfs` (`7`) | `aetheria-spec` 确定性内容寻址 `AssetPack`（`.apkg`）、`AssetServer`、`AssetHandle`（含热重载失效）+ 集成测试 |
| | | `core5.physics_compound_slopes` (`7`) | `aetheria-physics` 新增 `Compound` 复合碰撞体及角色控制器 `max_slope` / `one_way` 单向平台处理 + 测试 |
| | | `core5.crowd_steering_rvo` (`6`) | `aetheria-gameplay` 确定性 2D 局部避障 `CrowdAgent2D`/`RvoSolver2D`/`step_crowd_avoidance`（衔接 `NavMesh2D`）+ 测试 |
| **P3. 2D 骨骼、材质、交互 UI 与音频图** | **25 分** | `pres5.skeletal_2d_ik` (`7`) | `aetheria-render` 确定性 `Skeleton2D`、`Bone2D`、`TwoBoneIk2D`、`evaluate_skeleton_2d` + 测试 |
| | | `pres5.material_asset_registry` (`6`) | `aetheria-spec` 数据驱动 `MaterialAsset`/`ShaderUniformBlock` + `aetheria-render` `MaterialRegistry` + 测试 |
| | | `pres5.interactive_ui_widgets` (`6`) | `aetheria-ui` 有状态 `ScrollView`、`TextInput`、`Slider` + `aetheria-protocol` 实时 `ui.inspect` + 测试 |
| | | `pres5.audio_bus_graph_synth` (`6`) | `aetheria-audio` 子混音/发送路由 `AudioBusGraph` 与零资产确定性 `ProceduralSynth` + 集成测试 |
| **P4. AI 原生 PCG、根因 MCP 与场景补丁** | **25 分** | `ai5.deterministic_pcg` (`9`) | `Wfc2D` 与 `BspDungeonGenerator` + 协议/CLI `pcg.generate`（含可达性自检）+ 测试 |
| | | `ai5.mcp_root_cause_tools` (`8`) | 将 `verify.bisect` 与 `verify.branch_compare` 暴露为一等协议/CLI/MCP 命令 + 测试 |
| | | `ai5.semantic_scene_patch` (`8`) | `scene.patch`（`ScenePatchParams`/`ScenePatchResult`：批量 spawn/reparent/transform/component，支持 dry-run 与不变量预检）+ 测试 |
| **P5. 多端确定性、回放压缩与 WASM 余量** | **10 分** | `xtarget5.replay_delta_codec` (`5`) | `aetheria-sim` 无损紧凑 `ReplayDeltaCodec`（`encode_replay_delta`/`decode_replay_delta`）+ 往返测试 |
| | | `xtarget5.wasm_headroom_68pct` (`5`) | 收紧 `MAX_WASM_GZIP_BUDGET_PCT` 至 `0.68`（`<= 68%`）+ `aetheria-net/tests` `reconnect_resync_soak` 断线重连压测 |
| **P6. `.apkg` 一键打包、无头冒烟与性能底线** | **10 分** | `ci5.turnkey_apkg_boot_smoke` (`6`) | `build_package.rs` 嵌入 `assets.apkg` + `scripts/verify_web_bundle_boot.mjs` 实际实例化打包 WASM 并步进 `aetheria_step` |
| | | `ci5.rubric_v5_ci_docs_perf` (`4`) | `perf_budget.rs` 新增 `MIN_RELEASE_TICKS_PER_SEC` 吞吐底线；CI 运行 `--rubric 5 --strict-boundaries`；同步文档 |

### 推荐 4 轮登顶路径（审批后执行）

- **Spin 16（晋升 + P2，`10 → 30`）：** `--promote-v5`；并行实现 `AssetPack`/`AssetServer`、`Compound` + 单向斜坡、`RvoSolver2D` 群体避障。
- **Spin 17（P3，`30 → 55`）：** 2D 骨骼/IK、数据驱动材质注册表、`ScrollView`/`TextInput`/`Slider` + `ui.inspect`、`AudioBusGraph` + `ProceduralSynth`。
- **Spin 18（P4，`55 → 80`）：** 确定性 `Wfc2D`/`BspDungeonGenerator` + `pcg.generate`、一等 `verify.bisect`/`verify.branch_compare`、语义级 `scene.patch`。
- **Spin 19（P5 + P6，`80 → 100`）：** `ReplayDeltaCodec`、WASM `<= 68%` 预算与 `reconnect_resync_soak`、`.apkg` 打包与无头 WASM 启动冒烟脚本、`MIN_RELEASE_TICKS_PER_SEC` 与 CI/文档 v5 同步。

> **注：** Horizon 8（风格化 2.5D/3D：`rapier3d` + 3D `wgpu`）建议继续延后，待 Rubric v5 将 2D 创作工艺与 AI 自主 PCG/根因闭环完全夯实后再启动。

---

## 6. 审阅与下一步决策

请审阅本报告与 [rubric.md](rubric.md) 中的 **Rubric v5** 定义（当前 `ledger.json` 尚未晋升，仍停留在 Rubric v4 Spin 15 巅峰状态），并回复你的选择：
- **A）** 批准 **Rubric v5**，执行 `--promote-v5` 并按 Spin 16–19 自动攀爬至 `100.00 / 100.00`。
- **B）** 先调整 Rubric v5 某些支柱的检查项或权重（请告知具体修改意见）。
- **C）** 先将本次更新的中文报告与 Rubric v5 定义提交到 `main`（暂不启动 Spin 16）。
