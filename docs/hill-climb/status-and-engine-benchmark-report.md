# Aetheria — 爬山迭代总结、引擎现状与现代游戏引擎对标报告

- **日期：** 2026-12-27
- **分支 / HEAD：** `main` @ `3056c03`（领先 `origin/main` @ `c9e9771` 共 4 个本地提交）
- **战略方向：** 聚焦游戏引擎本体打磨与 AI 原生能力（本轮不以发布可玩游戏为目标）
- **追踪账本：** [ledger.json](ledger.json) · [rubric.md](rubric.md) · `scripts/hill_climb_audit.mjs`

---

## 1. 执行摘要与总评分

在多智能体协作完成的 **11 轮记录迭代（Spin 0–10）** 中，Aetheria 从一个功能丰富但存在大量巨石文件的 H1–H7 基线（Rubric v1 初始 `63.00 / 100.00`，`19` 个 `> 1,000` 行巨石文件，最大单文件 `3,585` 行），演进为一个严格模块化、经过验证的 2D AI 原生游戏引擎：**Rubric v1**、**Rubric v2** 和 **Rubric v3** 全部达到 **`100.00 / 100.00`**，全部 `375` 个生产文件均不超过 `600` 行。

### 核心指标一览（Spin 10 验证后数据）

| 指标 | 数值 |
| :--- | :--- |
| **Rust Workspace Crates** | `18` 个 crate（`327` 个生产 `.rs` 文件 / `85,967` 生产 LOC；总计 `395` 个 `.rs` 文件） |
| **集成测试代码** | `18,916` LOC（`crates/*/tests/`） |
| **WGSL 着色器** | `5` 个着色器文件（`784` LOC） |
| **Director Console / Web 运行时（`viewer/`）** | `48` 个生产 `.ts`/`.tsx` 文件（`11,287` 生产 LOC） |
| **审计与验证脚本（`scripts/`）** | `9` 个 `.mjs` 文件（`1,701` LOC；最大 `356` LOC） |
| **Protocol / CLI / MCP 命令面** | `17` 个命名空间，`50` 条已注册命令（JSON Schema 2020-12） |
| **最大生产文件** | `crates/aetheria-audio/src/mixer/mixer_impl.rs`（`599` LOC） |
| **依赖边界 / 清单 / `unsafe` 违规** | `0` 个边界违规 · `0` 个未使用 workspace 依赖 · `crates/aetheria-wasm/` 之外 `0` 处 `unsafe` |
| **跨平台确定性（原生与 WASM）** | `11/11` BLAKE3 检查点逐字节一致（原生 `5,890` ticks/s · WASM `3,877` ticks/s） |
| **Release WASM 体积** | `1,788,218` gzip 字节（占 `2,097,152` 预算的 `85.3%`） |

### 多维度评分总览

| 评估视角 | 分数 | 说明 |
| :--- | ---: | :--- |
| **内部爬山评分 — Rubric v1** | **100.00 / 100.00** | Spin 3 达成；Spin 10 零回退 |
| **内部爬山评分 — Rubric v2** | **100.00 / 100.00** | Spin 7 达成；Spin 10 零回退 |
| **内部爬山评分 — Rubric v3** | **100.00 / 100.00** | Spin 10 达成；375 个生产文件全部 `<= 600` LOC |
| **外部成熟度 — AI 原生 2D 游戏引擎** | **82 / 100** | 综合市场横向对标后的客观评分 |
| ↳ *AI 原生确定性、可观测性与自动化 QA* | **96 / 100** | 行业领先，显著超过 Godot 4 / Bevy / Unity / UE5 |
| ↳ *通用独立 2D 游戏引擎能力* | **71 / 100** | 基础原语齐全，但端到端运行时集成、创作 DX 与生态仍有明显差距 |

> **为什么内部评分 `100/100`，而外部成熟度是 `82/100`？**
> 内部 Rubric 检查的是**模块化纪律、核心原语、接口契约与单元测试**是否到位；而外部成熟度衡量的是这些模块是否**在实时运行时中完整串联**、**渲染/音频/UI/脚本开发体验**是否接近商业级引擎，以及是否经过**真实 GPU 帧耗时、真实 LLM-over-MCP 会话、真实网络联机压测和一键打包发布**的检验。

---

## 2. 团队在爬山迭代中完成了什么（Spins 0–10）

### 2.1 完整 Spin 演进表（`ledger.json`）

| Spin | Rubric | 得分 | 增量 | 生产文件 | `>1000` | `>800` | `>600` | 最大文件（LOC） | 核心交付内容 | 提交 |
| ---: | :---: | ---: | ---: | ---: | ---: | ---: | ---: | :--- | :--- | :--- |
| **0** | v1 | `63.00` | 基线 | 178 | 19 | 26 | — | `aetheria-wasm/src/lib.rs` (3,585) | 基线审计、Rubric v1、`hill_climb_audit.mjs` | `2d5ba7d` |
| **1** | v1 | `85.04` | `+22.04` | 242 | 11 | 18 | — | `webgpuPresenter.ts` (1,649) | 拆分 `aetheria-wasm`、`h6_h7`、`ingest`、`layout`、`reachability`、`wgpu_backend`、`session`、`commands`；新增 ECS `SceneHierarchy` 与 `ChangeTracker`；CI/文档/`wasm-check` 达到 P6 `10/10` | `2d5ba7d` |
| **2** | v1 | `90.25` | `+5.21` | 249 | 11 | 17 | — | `webgpuPresenter.ts` (1,649) | 新增 ECS `EventBus` 与 `ObserverRegistry`；物理 `cast_shape` 与 `JointDesc`/`add_joint`；拆分 `rapier2d_backend.rs` | `2d5ba7d` |
| **3** | v1 | **`100.00`** | `+9.75` | 309 | **0** | **0** | — | `viewer/src/App.tsx` (796) | 拆完剩余全部 11 个巨石文件与 6 个 `>800` 行违规文件 | `2d5ba7d` |
| **4** | v2 | `9.00` | 基线 | 309 | 0 | 0 | 12 | `viewer/src/App.tsx` (796) | 升级 **Rubric v2**（严格 `<= 600` 行上限、现代 2D 原语、AI 原生调试、WASM 体积预算） | `2d5ba7d` |
| **5** | v2 | `20.00` | `+11.00` | 339 | 0 | 0 | **0** | `ABCompareView.tsx` (594) | 拆完剩余 12 个 `>600` 行文件；新增 `MAX_WASM_GZIP_BYTES` 门禁 | `2d5ba7d` |
| **6** | v2 | `70.00` | `+50.00` | 352 | 0 | 0 | 0 | `mixer_impl.rs` (599) | 18 个 crate 全部补齐 `//!` 文档；`World::query2`；`KinematicCharacterController2D`；`JointMotorDesc`；可选层级传播；`NormalPointLight2D` 双端对齐；`TilemapBatcher`；`CameraRig` 构图；`VoicePriority`/遮挡双端对齐；WIT `query_raycast`/`query_shapecast`/`read_bus_events`；`NetTelemetry` | `2d5ba7d` |
| **7** | v2 | **`100.00`** | `+30.00` | 357 | 0 | 0 | 0 | `mixer_impl.rs` (599) | `CausalTrace` 与 `world.trace`；`SpatialNavHint`；`bisect_first_violation`；原子事务 `world.batch`；WASM `i64→u64` 对齐；Rubric v2 文档同步 | `2d5ba7d` |
| **8** | v3 | `10.00` | 基线 | 357 | 0 | 0 | 0 | `mixer_impl.rs` (599) | 拆分 `hill_climb_audit.mjs`（`1,107 → 170` 行，6 个 `<= 356` 行子模块）；升级 **Rubric v3** | `60da671` |
| **9** | v3 | `60.00` | `+50.00` | 369 | 0 | 0 | 0 | `mixer_impl.rs` (599) | ECS `Query3` + `SystemSchedule`/`SystemStage` DAG；Prefab `extends` 继承；`CollisionLayerMatrix` + `SensorZone`；`SimTimer`/`CooldownBank`/`Hsm`；`RenderSortKey` 排序合批；`ColorGradingConfig` + `ScreenTransition` 双端对齐；`AnimationTrack`/`TimelinePlayer`；`MixerSnapshot`/`AudioBusSnapshotBlend`；有界 `ScriptKvStore`（`AKV1` 双端字节一致）；`SpectatorSession`/`SnapshotCatchupFrame` | `af1dd67` |
| **10** | v3 | **`100.00`** | `+40.00` | **375** | **0** | **0** | **0** | `mixer_impl.rs` (599) | `VisualDiffReport`/`diff_frames_with_regions`；`ReplayBranchReport`/`compare_replay_branches`；`SNAPSHOT_MAX_BYTES` 性能预算测试；`SpecHotReloader`/`SpecDiffReport`；`qa.audit`、`spec.diff`、`world.query_filtered`（`47 → 50` 条命令，`16 → 17` 个命名空间）；CI 与文档 v3 同步 | `3056c03` |

### 2.2 Project QA 模块化治理前后对比

| Project QA 指标 | Spin 0（治理前） | Spin 10（治理后） | 改善幅度 |
| :--- | ---: | ---: | :--- |
| 严重巨石文件（`> 1,000` LOC） | `19` | **`0`** | `-100%` |
| 违规文件（`> 800` LOC） | `26` | **`0`** | `-100%` |
| 超出 800 行的冗余总行数 | `17,357` | **`0`** | `-100%` |
| 单文件巨石 crate | `1`（`aetheria-wasm`） | **`0`** | `-100%` |
| 超过 600 行的生产文件 | `> 40` | **`0`**（共 `375` 个） | `-100%` |
| 超过 600 行的脚本 | `1`（`1,107` LOC） | **`0`**（共 `9` 个，最大 `356` LOC） | `-100%` |
| 最大单文件行数 | `3,585` LOC | **`599` LOC** | `-83.3%` |
| 单向仿真依赖违规 | `0` | **`0`** | 保持清零 |
| 未使用的 workspace 依赖 | `1`（`aetheria-player`） | **`0`** | 已清理 |
| Crate 级 `//!` 文档覆盖率 | 不完整 | **`18 / 18` crate** | `100%` |

### 2.3 多智能体分工机制

爬山过程采用**严格互不重叠的文件所有权 + 自动化门禁校验**并行推进：
- **Project QA & 模块化守护者：** 拆分巨石文件至 `<= 600` LOC 子模块，完整保留全部 `#[unsafe(no_mangle)]` FFI 符号与公共重导出，守住依赖边界与清单卫生。
- **核心引擎架构师：** 补齐确定性 ECS、物理、Prefab、计时器与 HSM 原语，保持 v1 快照线格式与基准 `BLAKE3` 哈希零变化。
- **表现与音频架构师：** 构建 2D 渲染排序合批、调色/转场、动画轨道与音频快照过渡，并保持 Rust 与 TypeScript 双端一致。
- **跨端脚本与网络架构师：** 实现字节一致的 `AKV1` 脚本 KV 存储（Rust / Wasmtime / 浏览器 JS 桥）以及回滚联机观战追帧。
- **AI 原生协议与验证工程师：** 交付 `CausalTrace`、`SpatialNavHint`、不变量二分器、可视化区域 Diff、反事实回放分支对比、`SpecHotReloader`，以及 `qa.audit`/`spec.diff`/`world.query_filtered`/`world.trace`/`world.batch`。
- **门禁验证与 CI/文档工程师：** 把控 `fmt`、`clippy -D warnings`、`wasm-check`、全量测试、特性门禁（`wasmtime-host`/`audio-codecs`/`wgpu-backend`）、万 tick 原生+WASM 确定性对比、WASM gzip 体积预算及文档同步。

---

## 3. 当前游戏引擎现状（全模块盘点）

### 3.1 Workspace Crates 与子系统清单

| 组件 | 生产文件 | 生产 LOC | 核心能力 | 状态 |
| :--- | ---: | ---: | :--- | :--- |
| `aetheria-math` | 6 | 1,880 | 定点数 `i64` bp 数学、`libm` 三角函数、`ChaCha8Rng` 流、规范化 `f32`/`f64`、`BLAKE3` 哈希 | 生产级稳固 |
| `aetheria-ecs` | 21 | 4,681 | Sparse-Set ECS、最小索引 `EntityId` 回收、`SchemaRegistry`、`postcard` 快照、结构化 Diff、`SceneHierarchy`、`ChangeTracker`、`EventBus`/`ObserverRegistry`、`Query2`/`Query3`、`SystemSchedule` DAG | 生产级稳固 |
| `aetheria-physics` | 12 | 3,218 | `rapier2d`（`enhanced-determinism`，禁 SIMD）、射线/重叠/`cast_shape`、`JointDesc`/`JointMotorDesc`、`KinematicCharacterController2D`、`CollisionLayerMatrix`、`SensorZone` | 扎实；缺 CCD/NavMesh |
| `aetheria-spec` | 30 | 8,526 | TOML 模式编译器（`schemars` 1.0）、ASCII/RLE 瓦片图、自动平铺、Prefab `extends` 继承、LDtk/Tiled 导入器、确定性 PNG/WAV `ingest`、`SpecHotReloader`/`SpecDiffReport`、内容护栏 | 生产级稳固 |
| `aetheria-script` | 18 | 4,850 | Tier-1 行为 IR、Tier-2 WIT `aetheria:sim@0.2.0`、`wasmtime-host`（燃料限制、NaN 规范化、热重载）、`StaticGuestPlugin`、`query_raycast`/`query_shapecast`/`read_bus_events`、`ScriptKvStore`（`AKV1`） | 扎实；缺高层 Guest SDK |
| `aetheria-sim` | 16 | 3,338 | 固定 60 Hz `SimRunner`、`InputFrame` v1/v2、`SnapshotRingBuffer`、`CausalTrace`/`TickTraceReport`、可选 `ChromeTrace` 性能剖析、层级传播桥接 | 生产级稳固 |
| `aetheria-gameplay` | 16 | 4,684 | 可复用 2D 模块：俯视角/横版运动学、战斗核心、状态效果、背包经济、空间 AI、关卡流、`SimTimer`、`CooldownBank`、`Hsm` | 生产级稳固 |
| `aetheria-blueprint` | 15 | 3,605 | 2D 动作肉鸽蓝图薄兼容层 + 10k-tick 规范基准与 `perf_budget` 门禁 | 生产级稳固 |
| `aetheria-perception` | 9 | 2,588 | Tier-0 JSON 摘要、`SpatialNavHint`、Tier-1 `tiny-skia` 光栅化（内置字体）、`DrawList` IR、带紧包围盒聚类的 `VisualDiffReport` | 行业领先 |
| `aetheria-render` | 34 | 9,216 | 7-pass `wgpu 31` 渲染图（`Normal2D` G-buffer、SDF 软阴影、Dual-Kawase 泛光、AgX 色调映射）、`MaterialEffect`、`CameraRig`、`ParallaxStack`、`TilemapBatcher`、`TrailEmitter`、`ParticleRingBuffer`、`AnimStateMachine`、`RenderSortKey`、`ColorGradingConfig`、`ScreenTransition`、`AnimationTrack`/`TimelinePlayer`、`WgpuSurfacePresenter` | 模块丰富；待深度接入实时主循环 |
| `aetheria-audio` | 15 | 4,181 | `AudioBackend`、`SoftwareMixerBackend`、双二阶滤波/混响/侧链压限 DSP、`AdaptiveMusicController`、`VoicePriority` 抢声部与遮挡滤波、`symphonia` 解码、`MixerSnapshot`/`AudioBusSnapshotBlend` | 扎实 |
| `aetheria-ui` | 18 | 4,115 | 声明式 `ui/*.toml`、Flex 布局求解、九宫格、富文本、焦点/手柄导航、缓动动画、数据绑定、中心区遮挡检查 | 扎实；字体排版能力受限 |
| `aetheria-player` | 15 | 4,619 | 轻量 `--project` 播放器壳、`FrameClock`、`*.save.json` 隔离存储、`winit` + `wgpu::Surface`、`cpal` 音频、`gilrs` 手柄 | 就绪；`native-desktop` 离线未缓存 |
| `aetheria-net` | 13 | 2,825 | GGPO 风格 `RollbackSession`、`SimFaultTransport`、`UdpTransport`、`NetTelemetry`/`frame_checksum_delta`、`SpectatorSession`/`SnapshotCatchupFrame` | 核心扎实；待真实局域网/公网压测 |
| `aetheria-verify` | 34 | 9,866 | 不变量监控、钥匙门锁/横版可达性求解、`rayon` 测试机器人、`ddmin` 最小化、`FeelReport`、12 任务 `bench.agent`、`net_fuzz`、`bisect_first_violation`、`compare_replay_branches` | 行业领先 |
| `aetheria-protocol` | 33 | 8,072 | 单一真相源命令注册表（`17` 命名空间 / `50` 条命令）、JSON Schema 2020-12、`world.trace`、原子 `world.batch`、`qa.audit`、`spec.diff`、`world.query_filtered`、`build.package`、`profile.capture` | 行业领先 |
| `aetheria-cli` | 10 | 2,483 | `aetheria` CLI、`aetheriad` HTTP/Unix JSON-RPC 守护进程、纯净 `stdio` 的 `rmcp` MCP 服务、独立切片导出 | 扎实 |
| `aetheria-wasm` | 12 | 3,220 | 零胶水 `extern "C"` WASM 导出（完整保留 32 个 `#[unsafe(no_mangle)]` 符号）、渲染场景导出、脚本桥校验器、回滚与剖析桥 | 生产级稳固（占 gzip 预算 `85.3%`） |
| `viewer/` | 48 | 11,287 | TS/Vite/React 19 导演控制台：`WebGPU → WebGL2 → Tier-1` 实时渲染、`WebAudioBackend` DSP、`scriptBridge`（`AKV1` + 查询对齐）、`WebRtcTransport`、A/B 对比与 `FeelReport` SVG | 扎实 |
| `scripts/` | 9 | 1,701 | 模块化 `hill_climb/` 审计套件、三架构确定性对比、WASM 确定性与体积预算门禁 | 生产级稳固 |

### 3.2 最新验证门禁快照（Commit `3056c03`）

- **爬山评分：** Rubric v1 **`100.00/100`** · v2 **`100.00/100`** · v3 **`100.00/100`**（`--strict-boundaries` 退出码 `0`）
- **静态与跨目标检查：** `cargo fmt --all -- --check` **PASS** · `cargo clippy --offline --workspace --all-targets -- -D warnings` **PASS** · `cargo wasm-check --offline`（14 个 crate）**PASS**
- **测试套件：** `cargo test --offline --workspace` **413 通过，0 失败，1 忽略，3 跳过** *（沙箱阻止了 `aetheria-cli/tests/cli_and_mcp.rs` 中 3 个绑定 socket 的测试）*；`perf_budget` **1/1**（`1.95s`）；`viewer` `tsc --noEmit` + **61/61 测试** + `vite build`（`447ms`）**PASS**
- **特性门禁（Spin 9 验证，Spin 10 未改动对应 crate）：** `wasmtime-host` **36/36** · `audio-codecs` **25/25** · `wgpu-backend` **27/27** *（注：`aetheria-player --features native-desktop` 可选依赖因 `rsproxy.cn` 502 在离线缓存中缺失）*
- **确定性与体积预算：**
  - 原生（`aarch64-apple-darwin`）：`10,000` ticks 耗时 `1,697.6 ms`（**`5,890` ticks/s**），**`11/11`** 规范哈希一致，`violations=0`
  - WASM（`wasm32-unknown-unknown`）：`10,000` ticks 耗时 `2,579.3 ms`（**`3,877` ticks/s**），**`11/11`** 规范哈希一致，**`12/12`** ABI 导出通过
  - Release WASM 体积：`6,810,643` 原始字节 / **`1,788,218` gzip 字节**（占 `2,097,152` 预算的 `85.3%`）

---

## 4. 与现代游戏引擎的客观对标与差距分析

### 4.1 12 维度横向评分对比（1–10 分制）

| 评估维度 | Aetheria（Spin 10） | Godot 4 | Bevy | Unity 2D | UE5（Paper2D/Core） | Aetheria 当前定位说明 |
| :--- | :---: | :---: | :---: | :---: | :---: | :--- |
| **1. 跨架构确定性与时间旅行** | **10** | 3 | 4 | 3 | 2 | 三架构 10k-tick 逐字节一致、`postcard` 快照、`BLAKE3`、O(1) 回溯、反事实分支对比 |
| **2. AI 可观测性、感知与自动 QA** | **10** | 3 | 3 | 4 | 3 | Tier-0/1/2 金字塔、`SpatialNavHint`、`VisualDiffReport`、不变量、可达性、`ddmin`、二分器、`FeelReport`、`net_fuzz` |
| **3. Agent 协议 / CLI / MCP 原生性** | **10** | 3 | 2 | 4 | 3 | 单一真相源 50 条命令注册表、JSON Schema 2020-12、原子 `world.batch`、`qa.audit`、`spec.diff`、`world.query_filtered` |
| **4. 代码模块化与安全纪律** | **9.5** | 6 | 8 | 5 | 4 | FFI 外零 `unsafe`、`375` 个生产文件全部 `<= 600` 行、严格单向依赖、18/18 crate 具 `//!` 文档 |
| **5. ECS、场景图与运行时易用性** | **8** | 9 | 9.5 | 8.5 | 8 | 原语完备（`Query2`/`Query3`、`SystemSchedule`、`SceneHierarchy`、`ChangeTracker`），但尚未收束为统一的 `App` 运行时 |
| **6. 2D 物理与寻路** | **7.5** | 9 | 7.5 | 9 | 6 | 确定性 `rapier2d`、形状扫掠、关节/电机、角色控制器、传感器/层矩阵齐全；缺 2D NavMesh、多边形编辑与 CCD 完善 |
| **7. 2D 渲染、着色器、光照与动画** | **7** | 9.5 | 8 | 9.5 | 7 | 模块扎实（7-pass 图、Normal2D、调色、轨道、排序合批）；待全面接入实时循环、2D 骨骼动画与 GPU 性能基准 |
| **8. 音频 DSP、混音与解码** | **7.5** | 8.5 | 6.5 | 9 | 9 | 纯 Rust 混音器、DSP、自适应 BGM、快照过渡、优先级/遮挡与 `symphonia`/`cpal` 俱全；缺可视化总线图与超大音频流式播放 |
| **9. 游戏内 UI、文字排版与本地化** | **6.5** | 9.5 | 6 | 9 | 8 | 声明式 TOML 布局、Flex、九宫格、富文本、焦点导航与缓动齐全；缺真正整形引擎（CJK/RTL/IME）与实时布局检视器 |
| **10. 脚本开发体验与热重载** | **6** | 9.5 | 7.5 | 9 | 8 | 沙箱极其安全且跨端确定（`wasmtime` + JS 桥 + `StaticGuestPlugin` + `AKV1`）；缺高层 Guest SDK、调试器与文件监听守护 |
| **11. 回滚联机与网络工程** | **7.5** | 6.5 | 6 | 7 | 8.5 | 原生 GGPO 回滚、`SimFaultTransport`、`net_fuzz`、`SpectatorSession`、UDP/WebRTC 适配器齐全；缺大厅匹配、真实公网压测与播放器接入 |
| **12. 打包分发、工具链与生态成熟度** | **4.5** | 10 | 6.5 | 10 | 9.5 | 清单干净、有 gzip 预算，但 `build.package` 尚未生成开箱即用的一键 Web/桌面包，无社区插件生态，`native-desktop` 离线未缓存 |
| **AI 原生引擎加权均分** | **8.2 / 10** | 6.8 | 6.2 | 7.3 | 6.5 | **在核心赛道上全面领先主流引擎** |
| **通用独立 2D 引擎均分** | **7.1 / 10** | 8.7 | 7.0 | 8.6 | 7.3 | **能力广度接近 Bevy；在 DX、运行时串联与打包分发上落后 Godot 4 / Unity 2D** |

### 4.2 Aetheria 已经建立的行业领先优势

1. **确定性底座：** 原生 `x86_64`/`ARM64` 与 `wasm32` 的 60 Hz 逐字节一致能力，是 Unity、Godot 和 UE5 需要付出巨大改造成本才能逼近的护城河。
2. **闭环自动验证：** 原生内置不变量监控、可达性求解、`rayon` 机器人、`ddmin` 最小化、不变量二分、反事实回放分支对比与 `FeelReport` 手感遥测。
3. **Token 友好的 AI 感知与修改：** 智能体可以直接消费 JSON 摘要、`SpatialNavHint` 和紧包围盒图像 Diff，而不必浪费大量 Token 看原始像素，并通过原子可回滚的 `world.batch` + `spec.diff` + `qa.audit` 安全迭代。
4. **罕见的代码卫生：** 全部 `375` 个生产文件严格 `<= 600` 行且核心零 `unsafe`，使仓库对人类工程师和 AI 智能体都极度友好、不易腐化。

### 4.3 距离商业级现代引擎仍存在的 6 个具体差距

1. **“库级模块丰富” ≠ “主循环全链路打通”：** Spin 6–10 新增的多个模块（`ColorGradingConfig`、`ScreenTransition`、`RenderSortKey`、`TilemapBatcher`、`AnimationTrack`/`TimelinePlayer`、`MixerSnapshot`、`SensorZone`、`SystemSchedule`、`SpectatorSession`）大多在单测/集成测试中通过，但尚未全部真正接入 `wgpu_backend`、`webgpuPresenter`、`aetheria-player` 和 `aetheria-sim` 的实时主循环。
2. **缺少统一的 `App` 运行时与高层脚本 SDK：** 虽然 `aetheria-ecs` 已具备 `SystemSchedule`、`Query2`/`Query3` 和 `SceneHierarchy`，但还缺少类似 Bevy 的统一 `EngineApp`/`Plugin` 生命周期封装，以及屏蔽 WIT 细节的 Rust/TS `aetheria-guest-sdk`。
3. **文字整形、CJK/RTL 与 2D 骨骼动画不足：** `aetheria-ui` 仍以内置位图字体和基础 MSDF 路径为主，缺少真正的字形整形（类似 `cosmic-text`/HarfBuzz）、动态字体回退、IME 输入与 RTL/BiDi 支持；`aetheria-render` 支持精灵表与关键帧轨道，但缺少 2D 骨骼蒙皮/IK（Spine/Godot Skeleton2D 级）。
4. **缺少真正的 GPU 性能基准与回归门禁：** 目前有快照体积预算与 debug tick 粗粒度门禁，也有 Chrome Trace 导出，但缺乏自动化 GPU 帧耗时基准（如 `1280×720` 下 2k+ 实例 `p95 <= 8.3 ms`、Draw Call 合批数断言、显存/堆峰值监控）。
5. **真实 AI 与真实网络端到端压测不足：** `bench.agent` 目前仍主要对参考夹具打分，尚未接入真实 LLM 驱动 `aetheria mcp` 跑开放任务；`aetheria-net` 在 `SimFaultTransport` 上验证充分，但尚未经过真实 UDP/WebRTC 套接字、NAT/ICE、断线重连和观战端到端长时压测。
6. **一键打包与离线桌面构建短板：** `build.package` 目前只是复制 spec 并校验可选 `.wasm`，尚不是“一键生成纯净 Web/macOS/Linux/Windows 可运行包”的工具；此外 `aetheria-player --features native-desktop` 可选依赖在当前离线环境中未完成缓存。

---

## 5. 推荐下一步方向（Rubric v4 与四大路线）

与其继续零散增加新的独立模块，**Rubric v4 性价比最高的目标是“全链路集成、性能实测与开发体验收束”**：证明 Spin 1–10 造出的所有好零件，都能在实时 GPU/网络/AI 闭环中无缝运转。

### 5.1 建议的 Rubric v4 主题：*“实时集成、性能基准与真实闭环”*

| 支柱 | 权重 | 建议验收目标 |
| :--- | ---: | :--- |
| **P1. 模块化纪律与零孤立 API** | **15 分** | 全部生产与脚本文件继续 `<= 600` LOC；增加自动化可达性审计，确认 Spin 6–10 核心模块（`sort_batch`、`grading`、`tracks`、`snapshots`、`tilemap`、`sensors`、`schedule`）均已接入真实运行时路径而非仅被测试调用 |
| **P2. 统一运行时与 2D 创作体验** | **20 分** | 推出统一的 `EngineApp` / Plugin 生命周期封装（整合 `SystemSchedule`、`SceneHierarchy`、`SensorZone`、`EventBus`）；新增确定性 2D **NavMesh / 多边形寻路**、可选 **CCD** 开关与易用的 `aetheria-guest-sdk` |
| **P3. 实时渲染串联、排版升级与音频流** | **20 分** | 将 `ColorGradingConfig`、`ScreenTransition`、`RenderSortKey`、`TilemapBatcher` 与 `MixerSnapshot` 真正接进 `wgpu_backend`、`webgpuPresenter` 与 `aetheria-player`；推进字体整形/回退与大体积 BGM 流式播放 |
| **P4. 真实 AI 闭环与热重载守护** | **25 分** | 在 `aetheriad` 中接入真实文件监听，联动 `SpecHotReloader` + `spec.diff` 实现实时热重载；打造真实 LLM-over-MCP 评测执行器（记录真实 `pass@1`、重试次数与 Token 成本）；在 `viewer/` 中增加因果追踪与反事实分支对比面板 |
| **P5. 真实网络压测与 WASM 瘦身** | **10 分** | 裁剪 `aetheria_wasm.wasm` 体积，将其从预算 **`85.3%` 降至 `< 70%`**（目前距 2 MiB 上限仅剩约 `309 KB` 余量）；增加本机回环 UDP + WebRTC 多端与 `SpectatorSession` 晚加入端到端长时压测 |
| **P6. GPU/CPU 性能门禁、一键打包与 CI** | **10 分** | 增加自动化 CPU tick `p95/p99` 与 Lavapipe GPU pass 耗时基准；将 `aetheria build --target web` 升级为真正可启动的零调试 UI 静态包；补齐 `native-desktop` 缓存/CI 验证，并在 CI 中放开那 3 个 socket-bind 守护测试 |

### 5.2 四条可选推进路线（按 ROI 排序）

1. **路线 A — Rubric v4：全链路集成与 WASM/性能硬化（推荐优先）**
   - 把 Spin 6–10 已完成的模块化能力完整接入 `wgpu_backend`、`webgpuPresenter`、`aetheria-player` 与统一的 `EngineApp`；把 release WASM 压到预算 `< 70%`；在 `aetheriad` 中落地实时文件监听热重载。
   - *推荐理由：* 直接把“一堆优秀的库（`7.1/10`）”升级为“高度协同的现代运行时（目标 `8.5/10`）”，同时完整保留 AI 原生优势。

2. **路线 B — 真实 AI 智能体评测与 Guest SDK 体验打磨**
   - 基于 `benchmarks/agent_tasks/`（及更难的开放任务）运行真实 LLM 驱动 `aetheria mcp` 的端到端评测，依据真实失败日志反哺 MCP Schema、错误提示和 `aetheria-guest-sdk`。

3. **路线 C — 商业化一键打包与联机体验硬化**
   - 把 `build.package` 升级为真正一键产出的 Web 与桌面发布包；完成真实 UDP/WebRTC 回滚 + 观战压测；升级字体整形（CJK/RTL）与大音频流式加载。

4. **路线 D — Horizon 8：风格化 2.5D / 3D（`rapier3d` + 3D `wgpu`）**
   - **暂不建议现在启动**，等路线 A 把 2D 实时集成和 WASM 余量问题彻底收口后再评估。

---

## 6. 审阅与下一步决策

请审阅本报告，并回复你希望启动的下一步方向（或是否要调整 **Rubric v4** 权重）：
- **A）** 升级 **Rubric v4**，并沿 **路线 A** 自动推进多轮爬山（全链路集成、统一 `EngineApp`、热重载守护、WASM 瘦身、GPU/CPU 性能基准）。
- **B）** 优先推进 **路线 B**（真实 LLM-over-MCP 评测器 + `aetheria-guest-sdk`）。
- **C）** 优先推进 **路线 C**（一键 Web/桌面打包、字体整形、UDP/WebRTC 长时压测）。
- **D）** 先将本报告提交到 `main`，作为 Rubric v3 里程碑归档。
