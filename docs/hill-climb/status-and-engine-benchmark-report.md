# Aetheria — 爬山迭代总结、引擎现状、现代引擎对标与 Rubric v6 提案

- **日期：** 2026-12-27
- **分支 / HEAD：** `main` @ `598f1a6`（领先 `origin/main` @ `4f55a22` 共 5 个本地提交）
- **战略方向：** 聚焦游戏引擎本体打磨与 AI 原生能力（不以发布可玩游戏为目标）
- **追踪账本：** [ledger.json](ledger.json) · [rubric.md](rubric.md) · [hill_climb_audit.mjs](../../scripts/hill_climb_audit.mjs) · [rubric_v6.mjs](../../scripts/hill_climb/rubric_v6.mjs)

---

## 1. 执行摘要与总评分

在多智能体与主流程协作完成的 **20 轮记录迭代（Spin 0–19）+ 1 轮评审加固提交（`598f1a6`）** 中，Aetheria 已从存在 `19` 个 `> 1,000` 行巨石文件（最大 `3,585` 行）的 H1–H7 基线，演进为一个严格模块化、跨架构位级确定、具备完整 2D 创作原语与 AI 原生闭环的游戏引擎：**Rubric v1–v5 全部达成 `100.00 / 100.00`**，全部 `421` 个生产文件与 `13` 个脚本文件均严格不超过 `600` 行。

### 核心指标一览（`598f1a6` 实测验证数据）

| 指标 | 数值 |
| :--- | :--- |
| **Rust Workspace Crates** | **`19`** 个 crate（`372` 个生产 `.rs` 文件 / `102,633` 生产 LOC） |
| **集成测试代码** | `31,287` LOC（`crates/*/tests/`） |
| **WGSL 着色器** | `5` 个着色器文件（`841` LOC） |
| **Director Console / Web 运行时（`viewer/`）** | `49` 个生产 `.ts`/`.tsx` 文件（`12,526` 生产 LOC） |
| **审计与验证脚本（`scripts/`）** | `13` 个 `.mjs` 文件（`3,216` LOC；最大 `592` LOC，含新增 `rubric_v6.mjs`） |
| **Protocol / CLI / MCP 命令面** | **`19`** 个命名空间，**`55`** 条核心注册命令（JSON Schema 2020-12） |
| **最大生产文件** | `crates/aetheria-sim/src/replay_delta.rs`（`600` LOC）· `crates/aetheria-verify/src/mcp_eval.rs`（`600` LOC） |
| **依赖边界 / 清单 / `unsafe` 违规** | `0` 个边界违规 · `0` 个未使用 workspace 依赖 · `19/19` crate 具 `//!` 文档 · `crates/aetheria-wasm/` 之外 `0` 处 `unsafe` |
| **跨平台确定性（原生与 WASM）** | `11/11` BLAKE3 检查点逐字节一致（原生 `5,723` ticks/s · WASM `2,657` ticks/s） |
| **Release CPU 性能预算（`perf_budget`）** | `600` ticks 耗时 `106 ms`（**`5,638.4` ticks/s** · `p50=175us` · `p95=196us` · `p99=203us`） |
| **Release WASM 体积** | `4,437,283` 原始字节 / **`1,380,572` gzip 字节**（占 `2,097,152` 预算的 **`65.8%`**，严守 `<= 68%`） |

### 多维度评分总览

| 评估视角 | 分数 | 说明 |
| :--- | ---: | :--- |
| **内部爬山评分 — Rubric v1** | **100.00 / 100.00** | Spin 3 达成；`598f1a6` 零回退 |
| **内部爬山评分 — Rubric v2** | **100.00 / 100.00** | Spin 7 达成；`598f1a6` 零回退 |
| **内部爬山评分 — Rubric v3** | **100.00 / 100.00** | Spin 10 达成；`598f1a6` 零回退 |
| **内部爬山评分 — Rubric v4** | **100.00 / 100.00** | Spin 15 达成；`598f1a6` 零回退 |
| **内部爬山评分 — Rubric v5** | **100.00 / 100.00** | Spin 19 登顶；`598f1a6` 完成评审缺陷加固 |
| **内部爬山评分 — Rubric v6（已定义待审阅）** | **10.00 / 100.00** | 轻量化 P1 基线自动通过 `10/10`；P2–P6 共 `90` 分待晋升后攀爬 |
| **外部成熟度 — AI 原生 2D 游戏引擎** | **92 / 100** | 较 Spin 15（`88 / 100`）提升 **`+4` 分** |
| ↳ *AI 原生确定性、可观测性与自动化 QA* | **98.5 / 100** | 较 Spin 15（`97 / 100`）提升 `+1.5`：新增 `pcg.generate`、`verify.bisect`/`verify.branch_compare`、原子 `scene.patch` 与 `ui.inspect` |
| ↳ *通用独立 2D 游戏引擎能力* | **84 / 100** | 较 Spin 15（`78 / 100`）提升 **`+6`**：`.apkg` 资产包、复合物理/单向斜坡、RVO 避障、2D 骨骼/IK、材质注册表、交互 UI 控件、编译期无分配音频总线图 + 合成器、`ReplayDeltaCodec`、断线重连压测与真实 `runtime.js` 冒烟 |

> **从 `88` 到 `92` 之后，距离商业级巅峰还差什么？**
> Rubric v5 + `598f1a6` 已经把 2D 核心能力、资产打包与安全纪律推到接近工业级水准。下一阶段（**Rubric v6**）的最高 ROI 方向是把“静态/单模块原语”继续推进为 **可扩展运行态系统与真正闭环的 AI 自主工作流**：流式分块世界、2D 可见性/视线多边形、输入缓冲/土狼时间、骨骼动画混合树、精灵图集打包、TOML 驱动的交互 UI 路由、实时混音图/效果链、语义世界图（`perceive.graph`）、行为树/GOAP、自主修复循环（`verify.auto_repair`）、4 人回滚增量快照以及 WASM 内置 `.apkg` 加载与桌面端一键启动冒烟。

---

## 2. 团队在爬山迭代中完成了什么（Spins 0–19 + 加固）

### 2.1 完整 Spin 演进表（[ledger.json](ledger.json)）

| Spin | Rubric | 得分 | 增量 | 生产文件 | `>1000` | `>800` | `>600` | 最大文件（LOC） | 核心交付内容 | 提交 |
| ---: | :---: | ---: | ---: | ---: | ---: | ---: | ---: | :--- | :--- | :--- |
| **0** | v1 | `63.00` | 基线 | 178 | 19 | 26 | — | `aetheria-wasm/src/lib.rs` (3,585) | 基线审计、Rubric v1、`hill_climb_audit.mjs` | `2d5ba7d` |
| **1–3** | v1 | **`100.00`** | `+37.00` | 309 | **0** | **0** | — | `viewer/src/App.tsx` (796) | 拆完 19 个巨石与 26 个 `>800` 文件；ECS `SceneHierarchy`/`ChangeTracker`/`EventBus`/`ObserverRegistry`；物理 `cast_shape`/关节；CI/文档 v1 | `2d5ba7d` |
| **4–7** | v2 | **`100.00`** | 基线 `9→100` | 357 | 0 | 0 | **0** | `mixer_impl.rs` (599) | 全量 `<=600` LOC；18 crate `//!` 文档；`Query2`、角色控制器、电机、Normal2D 光照/音频遮挡双端对齐、`CausalTrace`/`SpatialNavHint`/`bisect`/`world.batch` | `2d5ba7d` |
| **8–10** | v3 | **`100.00`** | 基线 `10→100` | 375 | 0 | 0 | 0 | `mixer_impl.rs` (599) | 拆分 `hill_climb_audit.mjs`；`Query3`/`SystemSchedule`/Prefab `extends`/`SensorZone`/`Hsm`、`RenderSortKey`/调色/轨道/`MixerSnapshot`/`AKV1`/`SpectatorSession`、`qa.audit`/`spec.diff`/`world.query_filtered` | `60da671`–`3056c03` |
| **11–15** | v4 | **`100.00`** | 基线 `10→100` | 389 | 0 | 0 | 0 | `mcp_eval.rs` (600) | WASM LTO 瘦身 `85.3%→65.6%`；`EngineApp`/`NavMesh2D`/CCD/`aetheria-guest-sdk`；全链路渲染/音频串联；`TextShaper` & 流式 BGM；`SpecWatcher`/`McpAgentEvalHarness`/`CounterfactualTracePanel`；UDP/WebRTC 压测；`gpu_bench` & `runtime.js` | `0318ced`–`65fd7a1` |
| **16** | v5 | `30.00` | 晋升+P2 | 395 | 0 | 0 | 0 | `mcp_eval.rs` (600) | 内容寻址 `AssetPack`（`.apkg`）/`AssetServer`/`AssetHandle`；`Compound` 复合碰撞体 + `max_slope`/`one_way` 单向平台（含 v1/v2 物理快照兼容）；`CrowdAgent2D`/`RvoSolver2D`/`step_crowd_avoidance` | `7535b15` |
| **17** | v5 | `55.00` | `+25.00` | 409 | 0 | 0 | 0 | `mcp_eval.rs` (600) | `Skeleton2D`/`Bone2D`/`TwoBoneIk2D`/`evaluate_skeleton_2d`；TOML `MaterialAsset`/`ShaderUniformBlock` + `MaterialRegistry`；`ScrollView`/`TextInput`/`Slider` + `ui.inspect`；`AudioBusGraph` + `ProceduralSynth` | `cf2746f` |
| **18** | v5 | `80.00` | `+25.00` | 417 | 0 | 0 | 0 | `mcp_eval.rs` (600) | `Wfc2D` + `BspDungeonGenerator` + `pcg.generate`（含可达性校验）；一等 `verify.bisect` / `verify.branch_compare`；语义级原子 `scene.patch`（dry-run + 不变量预检） | `498745b` |
| **19** | v5 | **`100.00`** | `+20.00` | 418 | 0 | 0 | 0 | `mcp_eval.rs` (600) | 无损 `ReplayDeltaCodec`（`AERD`）；WASM 门禁收紧至 `<=68%` + `reconnect_resync_soak`；`build_package.rs` 嵌入 `assets.apkg` + `verify_web_bundle_boot.mjs`；`MIN_RELEASE_TICKS_PER_SEC` 与 CI/文档 v5 同步 | `820f2a3` |
| **加固** | v5 | **`100.00`** | 审查修复 | **421** | **0** | **0** | **0** | `replay_delta.rs` & `mcp_eval.rs` (600) | 修复 `ReplayDeltaCodec` 多人 `player_id` 合并 bug；修复 `runtime.js` 7 参数 `aetheria_step` ABI + `assets.apkg` 校验 + `vm.Script` 冒烟；编译期无分配 `MixPlan` 音频混音（`0.75s→0.17s`）；`AssetPack::from_entries` 降至 `O(N)`；CI 接入 release `perf_budget` 与 boot smoke；BSP 门放置、WFC 初始 AC-3、P3 运行时接入 | `598f1a6` |

### 2.2 Project QA 模块化治理前后对比

| Project QA 指标 | Spin 0（治理前） | `598f1a6`（当前） | 改善幅度 |
| :--- | ---: | ---: | :--- |
| 严重巨石文件（`> 1,000` LOC） | `19` | **`0`** | `-100%` |
| 违规文件（`> 800` LOC） | `26` | **`0`** | `-100%` |
| 超出 800 行的冗余总行数 | `17,357` | **`0`** | `-100%` |
| 单文件巨石 crate | `1`（`aetheria-wasm`） | **`0`** | `-100%` |
| 超过 600 行的生产文件 | `> 40` | **`0`**（共 `421` 个） | `-100%` |
| 超过 600 行的脚本 | `1`（`1,107` LOC） | **`0`**（共 `13` 个，最大 `592` LOC） | `-100%` |
| 最大单文件行数 | `3,585` LOC | **`600` LOC** | `-83.3%` |
| 单向仿真依赖违规 / 未使用依赖 | `0` / `1` | **`0` / `0`** | 清零 |
| Crate 级 `//!` 文档覆盖率 | 不完整 | **`19 / 19` crate** | `100%` |

---

## 3. 当前游戏引擎现状（全模块盘点）

### 3.1 Workspace Crates 与子系统清单（19 个 Crate + Viewer + Scripts）

| 组件 | 生产文件 | 生产 LOC | 核心能力 | 状态 |
| :--- | ---: | ---: | :--- | :--- |
| `aetheria-math` | 6 | 1,880 | 定点数 `i64` bp 数学、`libm` 三角函数、`ChaCha8Rng`、规范化 `f32`/`f64`、`BLAKE3` 哈希 | 生产级稳固 |
| `aetheria-ecs` | 21 | 4,681 | Sparse-Set ECS、`EntityId` 回收、`SchemaRegistry`、`postcard` 快照、Diff、`SceneHierarchy`、`ChangeTracker`、`EventBus`/`ObserverRegistry`、`Query2`/`Query3`、`SystemSchedule` DAG | 生产级稳固 |
| `aetheria-physics` | 13 | 3,793 | 确定性 `rapier2d`、射线/重叠/`cast_shape`、关节/电机、角色控制器（含 `max_slope`/`one_way` 单向平台）、`Compound` 复合碰撞体、传感器/层矩阵、CCD 开关 | 扎实；待补 2D 可见性/视线多边形 |
| `aetheria-spec` | 36 | 10,793 | TOML 编译、瓦片图、Prefab `extends`、LDtk/Tiled、`ingest`、`SpecHotReloader`、**`AssetPack`/`AssetServer`/`AssetHandle`（`O(N)`）**、**`MaterialAsset`/`ShaderUniformBlock`**、**`Wfc2D`（含初始 AC-3）** | 生产级稳固 |
| `aetheria-script` | 19 | 4,921 | Tier-1 IR、WIT `aetheria:sim@0.2.0`、`wasmtime-host`（燃料/NaN/热重载）、`StaticGuestPlugin`、查询/事件/`ScriptKvStore`（`AKV1`） | 生产级稳固 |
| `aetheria-guest-sdk` | 3 | 519 | 高层插件 SDK（`GuestPlugin`/`GuestHost`/`define_guest_plugin!`），支持 `wasm32` | 生产就绪 |
| `aetheria-sim` | 18 | 4,396 | `EngineApp`/`EnginePlugin`、60 Hz `SimRunner`、`SnapshotRingBuffer`、`CausalTrace`、`ChromeTrace`、**`ReplayDeltaCodec`（`AERD` 多人安全无损 RLE/Delta）** | 扎实；待补流式分块世界 |
| `aetheria-gameplay` | 19 | 6,442 | 运动学、战斗/状态/背包/空间 AI、`NavMesh2D`、**`CrowdAgent2D`/`RvoSolver2D`**、**`BspDungeonGenerator`（含 `BspTile::Door`）**、`SimTimer`/`CooldownBank`/`Hsm` | 扎实；待补输入缓冲/土狼时间、BT/GOAP |
| `aetheria-blueprint` | 15 | 3,605 | 2D 蓝图薄兼容层、10k-tick 规范基准与 release `perf_budget`（`5,638.4 ticks/s`） | 生产级稳固 |
| `aetheria-perception` | 9 | 2,588 | Tier-0 JSON 摘要、`SpatialNavHint`、`tiny-skia` 光栅化、DrawList IR、紧包围盒 `VisualDiffReport` | 扎实；待补 `SemanticWorldGraph` |
| `aetheria-render` | 38 | 10,627 | 7-pass `wgpu 31`、`Normal2D`、SDF 软阴影、Bloom/AgX、排序合批/调色/转场/瓦片合批、**`Skeleton2D`/IK**、**`MaterialRegistry`**、`runtime_wiring`、`gpu_bench` | 扎实；待补骨骼剪辑混合树与图集打包 |
| `aetheria-audio` | 22 | 6,700 | `SoftwareMixerBackend`（已接 `register_synthesized_clip`）、DSP/混响/侧链、自适应 BGM、快照过渡、流式 BGM、**编译期无分配 `AudioBusGraph`/`MixPlan`**、**`ProceduralSynth`** | 扎实；待补实时 `set_bus_graph` 与效果链 |
| `aetheria-ui` | 23 | 5,951 | 声明式 `ui/*.toml`、Flex、九宫格、富文本、焦点导航、`TextShaper`/`GlyphAtlas` 回退、**有状态 `ScrollView`/`TextInput`/`Slider`** | 扎实；待补 TOML 控件枚举与 `UiEventRouter` |
| `aetheria-player` | 16 | 4,871 | `PlayerRuntime`、`FrameClock`、`*.save.json`、`winit`+`wgpu::Surface`+`cpal`+`gilrs` | 就绪；`native-desktop` 联网 CI 验证 |
| `aetheria-net` | 13 | 2,825 | GGPO `RollbackSession`、`SimFaultTransport`、`UdpTransport`、`NetTelemetry`、`SpectatorSession`、`udp_webrtc_soak.rs` + **`reconnect_resync_soak`** | 扎实；待补快照增量编解码与 4 人压测 |
| `aetheria-verify` | 35 | 10,496 | 不变量、可达性、机器人、`ddmin`、`FeelReport`、`McpAgentEvalHarness`、`net_fuzz`、`bisect`、`branch_compare` | 行业领先；待补 `AutoRepairEngine` |
| `aetheria-protocol` | 41 | 11,149 | 单一真相源注册表（**`19` 命名空间 / `55` 命令**）、`pcg.generate`、`verify.bisect`/`verify.branch_compare`、`scene.patch`、`ui.inspect`、**`.apkg` + 已修复 7 参数 `runtime.js` `build.package`** | 行业领先 |
| `aetheria-cli` | 13 | 3,176 | `aetheria` CLI、`aetheriad` HTTP/Unix + `SpecWatcher` 热重载、`rmcp` MCP 服务、`bench mcp-eval`、`pcg`/`ui`/`verify` 分发 | 扎实 |
| `aetheria-wasm` | 12 | 3,220 | 零胶水 `extern "C"` WASM 导出（32 个 `#[unsafe(no_mangle)]`），gzip 占预算 **`65.8%`** | 扎实；待补 `aetheria_load_apkg` |
| `viewer/` | 49 | 12,526 | React 19 + TS/Vite 导演控制台、`WebGPU → WebGL2 → Tier-1`、`WebAudioBackend`、`scriptBridge`（`AKV1`）、`CounterfactualTracePanel`、`webrtcSoak.test.ts` | 扎实 |
| `scripts/` | 13 | 3,216 | 模块化 `hill_climb/`（v1–v6）、三架构确定性对比、WASM `<=68%` 预算门禁、**含 `vm.Script` 实跑的 `verify_web_bundle_boot.mjs`（592 LOC）** | 生产级稳固 |

### 3.2 最新验证门禁快照（Commit `598f1a6`）

- **爬山评分：** Rubric v1–v5 全部 **`100.00 / 100.00`**（`--strict-boundaries` 退出码 `0`）；Rubric v6 基线 **`10.00 / 100.00`**（P1 轻量化约束 `10/10` 通过）
- **静态与跨目标检查：** `cargo fmt --all -- --check` **PASS** · `cargo clippy --offline --workspace --all-targets -- -D warnings` **PASS** · `cargo wasm-check --offline` **PASS** · `feature-guard` **PASS**
- **测试套件：**
  - Rust（workspace + `wasmtime-host` + `audio-codecs` + `wgpu-backend`）：**`753` 通过，`0` 失败，`1` 忽略**（沙箱跳过 3 个 socket-bind 测试；`bus_graph_synth.rs` 加速至 `0.17s`）
  - `viewer`：`tsc --noEmit` + **`69/69` 测试** + `vite build`（`414ms`）**PASS**
- **性能、确定性与打包冒烟：**
  - Release `perf_budget`：`600` ticks **`106 ms`（`5,638.4 ticks/s` · `p50=175us` · `p95=196us` · `p99=203us`）**，远高于 `1,000 ticks/s` 门禁
  - 原生确定性（`aarch64-apple-darwin`）：`10,000` ticks `1,747.5 ms`（**`5,723 ticks/s`**），**`11/11`** 一致
  - WASM 确定性（`wasm32-unknown-unknown`）：`10,000` ticks `3,763.3 ms`（**`2,657 ticks/s`**），**`11/11`** 一致，`12/12` ABI 导出通过
  - Release WASM 体积：`4,437,283` 原始字节 / **`1,380,572` gzip 字节（`65.8%` `<= 68%`）**
  - `verify_web_bundle_boot.mjs`：**PASS**（60 ticks 60 个不同哈希、64×36 RGBA OK、`runtime.js` `vm.Script` 实跑 1 帧 5 ticks、`putImageData x1`、`230,400` 非零像素、`assets.apkg v1 10,176 B` 8 条目）

---

## 4. 与现代游戏引擎的客观对标与剩余差距

### 4.1 12 维度横向评分对比（1–10 分制）

| 评估维度 | Aetheria（`598f1a6`） | 较 Spin 15 | Godot 4 | Bevy | Unity 2D | UE5 | Aetheria 当前定位说明 |
| :--- | :---: | :---: | :---: | :---: | :---: | :---: | :--- |
| **1. 跨架构确定性与时间旅行** | **10** | — | 3 | 4 | 3 | 2 | 三架构 10k-tick 逐字节一致、无损 `ReplayDeltaCodec`（`AERD`）、O(1) 回溯、反事实分支对比 |
| **2. AI 可观测性、感知与自动 QA** | **10** | — | 3 | 3 | 4 | 3 | 金字塔感知、`VisualDiffReport`、一等 `verify.bisect`/`verify.branch_compare`、`McpAgentEvalHarness`、`FeelReport`、`net_fuzz` |
| **3. Agent 协议 / CLI / MCP 原生性** | **10** | — | 3 | 2 | 4 | 3 | 19 命名空间 55 命令：`pcg.generate`、原子 `scene.patch`、`ui.inspect`、`SpecWatcher` 热重载守护 |
| **4. 代码模块化与安全纪律** | **9.5** | — | 6 | 8 | 5 | 4 | FFI 外零 `unsafe`、421 生产文件 + 13 脚本全部 `<= 600` LOC、19/19 crate 具 `//!` 文档 |
| **5. ECS、场景图与统一运行时** | **8.5** | — | 9 | 9.5 | 8.5 | 8 | `EngineApp`/Plugin + `SceneHierarchy` 稳固；待补流式分块世界 `ChunkStreamer` |
| **6. 2D 物理、寻路与手感控制** | **9.0** | `+0.5` | 9 | 7.5 | 9 | 6 | `NavMesh2D` + `RvoSolver2D`、`Compound` + `max_slope`/`one_way`、CCD；待补 2D 可见性/LOS 与输入缓冲/土狼时间 |
| **7. 2D 渲染、着色器、光照与动画** | **8.5** | `+0.5` | 9.5 | 8 | 9.5 | 7 | 新增 `Skeleton2D`/IK 与 `MaterialRegistry`（已接入 `RenderScene`）；待补动画剪辑混合树与图集打包器 |
| **8. 音频 DSP、混音与合成** | **9.0** | `+0.5` | 8.5 | 6.5 | 9 | 9 | 新增无分配 `MixPlan` `AudioBusGraph` 与 `ProceduralSynth`（已接入 `SoftwareMixerBackend`）；待补实时 `set_bus_graph` 与效果链 |
| **9. 游戏内 UI、文字排版与交互** | **8.0** | `+0.5` | 9.5 | 6 | 9 | 8 | 新增 `ScrollView`/`TextInput`/`Slider` + `ui.inspect`；待补 TOML `UiWidgetKind` 与 `UiEventRouter` |
| **10. 脚本开发体验与热重载** | **7.5** | — | 9.5 | 7.5 | 9 | 8 | `aetheria-guest-sdk` + `SpecWatcher`；待补更丰富的 BT/GOAP 行为工具链 |
| **11. 回滚联机与网络工程** | **8.5** | `+0.5` | 6.5 | 6 | 7 | 8.5 | 新增 `reconnect_resync_soak` 断线重连压测；待补快照增量编解码与 4 人回滚压测 |
| **12. 打包分发、资产与生态成熟度** | **8.0** | `+1.5` | 10 | 6.5 | 10 | 9.5 | `.apkg`（`O(N)`）嵌入、7 参数 `runtime.js` + `vm.Script` 实跑冒烟、CI 接入；待补 WASM 内置 `.apkg` 加载与桌面启动冒烟 |
| **AI 原生引擎加权均分** | **9.2 / 10** | **`+0.4`** | 6.8 | 6.2 | 7.3 | 6.5 | **AI 原生赛道遥遥领先** |
| **通用独立 2D 引擎均分** | **8.4 / 10** | **`+0.6`** | 8.7 | 7.0 | 8.6 | 7.3 | **已追近 Godot 4 / Unity 2D，全面领先 Bevy 2D 基础能力** |

### 4.2 下一阶段 6 个高价值差距（驱动 Rubric v6）

1. **缺少大世界分块流式加载、2D 可见性/LOS 与手感缓冲原语：** 缺少确定性 `ChunkStreamer`（支持开放/多房间大场景）、几何级 `VisibilityPolygon2D`（潜行/视野/动态阴影），以及动作游戏必备的 `InputBuffer`/`CoyoteTimer`/`ActionGesture`。
2. **缺少骨骼动画剪辑混合树与精灵图集自动打包：** `Skeleton2D`/IK 能解算单帧姿态，但还缺少 `SkeletonClip2D`/`SkeletonBlendTree`/`blend_skeleton_poses`；资产端也缺少确定性 `SpriteAtlasPacker`（`AtlasRect`/`AtlasPage`）。
3. **UI 与音频“最后一步”运行态集成：** `ScrollView`/`TextInput`/`Slider` 尚未注册进 `UiWidgetKind` TOML 解析与统一 `UiEventRouter`；`SoftwareMixerBackend` 尚未提供实时 `set_bus_graph` 与可串联 `AudioEffectChain`（`ParametricEq`/`DelayLine`）。
4. **AI 原生闭环可升级至“图感知 + 自主规划 + 自动修复”：** 缺少实体/空间关系图 `SemanticWorldGraph`（`perceive.graph`）、确定性 `BehaviorTree`/`GoapPlanner`（含可解释 `BtTrace`），以及消费不变量/二分结果提出并预演补丁的 `AutoRepairEngine`（`verify.auto_repair`）。
5. **联机快照增量与 WASM 运行时 `.apkg` 直读：** 缺少针对回滚/晚加入的 `NetSnapshotDelta` 与 4 人压测（`four_peer_rollback_soak`）；`runtime.js` 虽已校验 `.apkg` 头部，但 WASM 模块本身尚未暴露 `aetheria_load_apkg` 直接挂载资产包。
6. **桌面端打包冒烟与更严格的性能底线：** CI 已实跑 Web 包冒烟与 `1,000 ticks/s` 门禁（实测 `5,638 ticks/s`），下一步应补充桌面端 launcher 产物与 `scripts/verify_desktop_bundle.mjs`，并将 release 吞吐底线提高至 `2,000 ticks/s`。

---

## 5. Rubric v6 完整定义（待审阅，未晋升）

遵循你的轻量化 P1 原则，**Pillar 1 仅占 10 分且当前基线自动 `10/10` 通过**，其余 **`90` 分全部投入可扩展世界系统、动画混合、实时 UI/音频、语义图与自主修复、4 人联机增量与桌面/WASM 打包闭环**。

- **评测实现：** [rubric_v6.mjs](../../scripts/hill_climb/rubric_v6.mjs)（`213` LOC）
- **规格文档：** [rubric.md](rubric.md)
- **当前可用命令：** `node scripts/hill_climb_audit.mjs --rubric 6 --strict-boundaries`（当前得分 **`10.00 / 100.00`**）
- **晋升命令（审批后执行）：** `node scripts/hill_climb_audit.mjs --promote-v6`（要求 v1–v5 全部 `100.00 / 100.00` 且零违规）

### Rubric v6 主题：*“大世界流式、混合动画、实时运行态工艺与自主 AI 修复”*（100 分）

| 支柱 | 权重 | 检查项 ID | 验收目标 |
| :--- | ---: | :--- | :--- |
| **P1. 轻量模块化与运行时卫生** | **10 分** | `qa6.v5_invariants` (`10`) | 保持 v5 巅峰卫生：0 生产/脚本 `> 600` LOC、0 违规、19/19 crate 文档、`wasm-check` 同步（自动通过） |
| **P2. 大世界流式、2D 视线与手感缓冲** | **20 分** | `core6.world_streaming_chunks` (`7`) | `aetheria-sim` 确定性 `WorldStreamingRegion`、`SceneChunk`、`ChunkStreamer` + 测试 |
| | | `core6.visibility_polygon_2d` (`7`) | `aetheria-physics` 确定性 `VisibilityPolygon2D`、`OccluderSegment2D`、`compute_visibility_2d` + 测试 |
| | | `core6.input_buffer_coyote` (`6`) | `aetheria-gameplay` 响应手感原语 `InputBuffer`、`CoyoteTimer`、`ActionGesture` + 测试 |
| **P3. 骨骼混合、图集打包、UI 路由与音频效果链** | **25 分** | `pres6.skeletal_blend_tree` (`7`) | `aetheria-render` 确定性 `SkeletonClip2D`、`SkeletonBlendTree`、`blend_skeleton_poses` + 测试 |
| | | `pres6.sprite_atlas_packer` (`6`) | `aetheria-render` 确定性 `SpriteAtlasPacker`、`AtlasRect`、`AtlasPage` + 测试 |
| | | `pres6.ui_event_router_toml` (`6`) | `aetheria-ui` `UiEventRouter` + 将 `ScrollView`/`TextInput`/`Slider` 接入 `UiWidgetKind` TOML 解析 + 测试 |
| | | `pres6.audio_live_graph_fx` (`6`) | `aetheria-audio` 实时 `SoftwareMixerBackend::set_bus_graph` + `AudioEffectChain`（`ParametricEq`/`DelayLine`）+ 测试 |
| **P4. 语义世界图、BT/GOAP 与自主修复闭环** | **25 分** | `ai6.semantic_world_graph` (`9`) | `aetheria-perception` `SemanticWorldGraph`/`WorldGraphEdge` + 协议/CLI `perceive.graph` + 测试 |
| | | `ai6.behavior_tree_goap` (`8`) | `aetheria-gameplay` 确定性 `BehaviorTree`/`BtNode`/`BtTrace` 与 `GoapPlanner` + 测试 |
| | | `ai6.autonomous_repair_loop` (`8`) | `aetheria-verify` `AutoRepairEngine`/`RepairProposal` + 协议/CLI `verify.auto_repair` + 测试 |
| **P5. 4 人回滚增量快照与 WASM `.apkg` 直读** | **10 分** | `xtarget6.net_delta_and_4peer` (`5`) | `aetheria-net` `NetSnapshotDelta`（`encode_snapshot_delta`/`decode_snapshot_delta`）+ `four_peer_rollback_soak` |
| | | `xtarget6.wasm_apkg_loader` (`5`) | `aetheria-wasm` 导出 `aetheria_load_apkg`，接入 `runtime.js` 并由 `verify_web_bundle_boot.mjs` 验证（保持 `<= 68%` gzip） |
| **P6. 桌面打包冒烟、性能底线与 CI/文档** | **10 分** | `ci6.desktop_bundle_smoke` (`5`) | `build_package.rs` 输出桌面 `launcher` 产物 + CLI 测试 + `scripts/verify_desktop_bundle.mjs` |
| | | `ci6.rubric_v6_ci_docs_perf` (`5`) | `MIN_RELEASE_TICKS_PER_SEC` 提升至 `2_000.0`；CI 运行 `--rubric 6 --strict-boundaries` 与 `verify_desktop_bundle.mjs`；同步文档 |

### 推荐 4 轮登顶路径（Spin 20–23）

- **Spin 20（晋升 + P2，`10 → 30`）：** `--promote-v6`；并行实现 `ChunkStreamer`、`VisibilityPolygon2D`、`InputBuffer`/`CoyoteTimer`。
- **Spin 21（P3，`30 → 55`）：** `SkeletonBlendTree`、`SpriteAtlasPacker`、`UiEventRouter` + TOML 控件枚举、`set_bus_graph` + `AudioEffectChain`。
- **Spin 22（P4，`55 → 80`）：** `SemanticWorldGraph` + `perceive.graph`、`BehaviorTree`/`GoapPlanner`、`AutoRepairEngine` + `verify.auto_repair`。
- **Spin 23（P5 + P6，`80 → 100`）：** `NetSnapshotDelta` + 4 人压测、`aetheria_load_apkg`、`launcher` + `verify_desktop_bundle.mjs`、`2,000 ticks/s` 底线与 CI/文档 v6 同步。

---

## 6. 审阅与下一步决策

请审阅本报告与 [rubric.md](rubric.md) 中的 **Rubric v6** 定义（当前 `ledger.json` 尚未晋升，仍停留在 Rubric v5 Spin 19 巅峰状态），并回复你的选择：
- **A）** 批准 **Rubric v6**，直接生成可交给代码智能体的 **Rubric v6 爬山提示词**（或由当前代理直接推进 Spin 20–23）。
- **B）** 先调整 Rubric v6 的检查项或权重（请告知具体修改意见）。
- **C）** 先将本次更新的中文报告与 Rubric v6 定义提交到 `main`（暂不晋升/不开始 Spin 20）。
