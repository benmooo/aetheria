//! Declarative Render Graph DAG with Kahn topological sort, cycle detection,
//! dead-pass culling, and transient texture lifetime aliasing.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::postfx::PostFxConfig;
use crate::types::RenderError;

/// Opaque handle identifying a logical render-graph texture resource.
#[derive(
    Copy, Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize, Deserialize, JsonSchema,
)]
pub struct ResourceId(pub u32);

/// Pixel format hint for transient and output textures.
#[derive(
    Copy, Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize, Deserialize, JsonSchema,
)]
pub enum TextureFormatHint {
    /// Linear HDR 16-bit floating-point RGBA target (`Rgba16Float`).
    Rgba16Float,
    /// Display/output 8-bit unsigned normalized RGBA target (`Rgba8Unorm`).
    Rgba8Unorm,
}

/// Logical texture resource descriptor inside [`RenderGraphBuilder`].
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct TextureDesc {
    /// Human-readable debug name.
    pub name: String,
    /// Texture width in pixels.
    pub width: u32,
    /// Texture height in pixels.
    pub height: u32,
    /// Pixel format hint.
    pub format: TextureFormatHint,
}

/// Single node in the declarative render graph DAG.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct PassNode {
    /// Stable pass identifier (e.g., `"scene_hdr_pass"`).
    pub name: String,
    /// Input resources read by this pass.
    pub reads: Vec<ResourceId>,
    /// Output resources written by this pass.
    pub writes: Vec<ResourceId>,
    /// If `true`, prevents dead-pass culling even when outputs aren't referenced downstream.
    pub side_effect: bool,
}

/// Physical transient texture slot allocated via lifetime aliasing.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct TransientTextureSpec {
    /// Pool slot index (shared across non-overlapping compatible lifetimes).
    pub slot_index: usize,
    /// Texture width in pixels.
    pub width: u32,
    /// Texture height in pixels.
    pub height: u32,
    /// Pixel format hint.
    pub format: TextureFormatHint,
    /// First execution step reading/writing this slot.
    pub first_pass: usize,
    /// Last execution step reading/writing this slot.
    pub last_pass: usize,
}

/// Compiled, topologically sorted, dead-pass-culled render graph.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct CompiledGraph {
    /// Executed passes in topological order.
    pub passes: Vec<PassNode>,
    /// Pass names removed by dead-pass culling.
    pub culled_passes: Vec<String>,
    /// Logical resource -> physical transient pool slot mapping.
    pub resource_slots: BTreeMap<ResourceId, usize>,
    /// Physical transient pool slots needed to execute all passes.
    pub transient_pool: Vec<TransientTextureSpec>,
}

impl CompiledGraph {
    /// Returns the ordered list of active pass names.
    #[must_use]
    pub fn pass_names(&self) -> Vec<&str> {
        self.passes.iter().map(|p| p.name.as_str()).collect()
    }

    /// Number of physical transient textures allocated after lifetime aliasing.
    #[must_use]
    pub fn physical_texture_count(&self) -> usize {
        self.transient_pool.len()
    }
}

/// Builder for constructing and compiling a declarative render graph DAG.
#[derive(Clone, Debug, Default)]
pub struct RenderGraphBuilder {
    next_id: u32,
    resources: BTreeMap<ResourceId, TextureDesc>,
    passes: Vec<PassNode>,
    output_resource: Option<ResourceId>,
}

impl RenderGraphBuilder {
    /// Creates an empty render graph builder.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Declares a new logical texture resource and returns its [`ResourceId`].
    pub fn create_texture(
        &mut self,
        name: impl Into<String>,
        width: u32,
        height: u32,
        format: TextureFormatHint,
    ) -> ResourceId {
        let id = ResourceId(self.next_id);
        self.next_id += 1;
        self.resources.insert(
            id,
            TextureDesc {
                name: name.into(),
                width: width.max(1),
                height: height.max(1),
                format,
            },
        );
        id
    }

    /// Registers a pass node reading `reads` and writing `writes`.
    pub fn add_pass(
        &mut self,
        name: impl Into<String>,
        reads: Vec<ResourceId>,
        writes: Vec<ResourceId>,
        side_effect: bool,
    ) -> &mut Self {
        self.passes.push(PassNode {
            name: name.into(),
            reads,
            writes,
            side_effect,
        });
        self
    }

    /// Marks the final output resource that anchors dead-pass culling.
    pub fn set_output(&mut self, resource: ResourceId) -> &mut Self {
        self.output_resource = Some(resource);
        self
    }

    /// Compiles the DAG: Kahn topological sort -> cycle check -> dead-pass cull -> lifetime alias.
    pub fn compile(self) -> Result<CompiledGraph, RenderError> {
        let n = self.passes.len();

        // Map each written resource to its producer pass index.
        let mut producers: BTreeMap<ResourceId, usize> = BTreeMap::new();
        for (idx, pass) in self.passes.iter().enumerate() {
            for &res in &pass.writes {
                producers.insert(res, idx);
            }
        }

        // Build adjacency list & in-degree counts (producer -> consumer).
        let mut adj: Vec<BTreeSet<usize>> = vec![BTreeSet::new(); n];
        let mut indegree: Vec<usize> = vec![0; n];
        for (consumer, pass) in self.passes.iter().enumerate() {
            for &res in &pass.reads {
                if let Some(&producer) = producers.get(&res)
                    && producer != consumer
                    && adj[producer].insert(consumer)
                {
                    indegree[consumer] += 1;
                }
            }
        }

        // Kahn's topological sort using deterministic min-index queue.
        let mut queue: VecDeque<usize> = VecDeque::new();
        for (idx, &deg) in indegree.iter().enumerate() {
            if deg == 0 {
                queue.push_back(idx);
            }
        }
        let mut topo: Vec<usize> = Vec::with_capacity(n);
        while let Some(u) = queue.pop_front() {
            topo.push(u);
            for &v in &adj[u] {
                indegree[v] -= 1;
                if indegree[v] == 0 {
                    queue.push_back(v);
                }
            }
        }
        if topo.len() != n {
            return Err(RenderError::GraphCycle(
                "render graph contains a cyclic resource dependency".to_string(),
            ));
        }

        // Backward reachability for dead-pass culling.
        let mut live: Vec<bool> = vec![false; n];
        let mut work: Vec<usize> = Vec::new();
        if let Some(out_res) = self.output_resource
            && let Some(&p) = producers.get(&out_res)
        {
            live[p] = true;
            work.push(p);
        }
        for (idx, pass) in self.passes.iter().enumerate() {
            if pass.side_effect && !live[idx] {
                live[idx] = true;
                work.push(idx);
            }
        }
        while let Some(idx) = work.pop() {
            for &res in &self.passes[idx].reads {
                if let Some(&prod) = producers.get(&res)
                    && !live[prod]
                {
                    live[prod] = true;
                    work.push(prod);
                }
            }
        }

        let mut passes = Vec::new();
        let mut culled_passes = Vec::new();
        for idx in topo {
            if live[idx] || self.output_resource.is_none() {
                passes.push(self.passes[idx].clone());
            } else {
                culled_passes.push(self.passes[idx].name.clone());
            }
        }

        // Compute lifetimes `[first_pass, last_pass]` for each live resource.
        let mut lifetimes: BTreeMap<ResourceId, (usize, usize)> = BTreeMap::new();
        for (step, pass) in passes.iter().enumerate() {
            for &res in pass.writes.iter().chain(pass.reads.iter()) {
                lifetimes
                    .entry(res)
                    .and_modify(|(first, last)| {
                        *first = (*first).min(step);
                        *last = (*last).max(step);
                    })
                    .or_insert((step, step));
            }
        }

        // Greedy interval aliasing into compatible physical pool slots.
        let mut sorted_res: Vec<(ResourceId, (usize, usize))> = lifetimes.into_iter().collect();
        sorted_res.sort_by_key(|&(id, (first, _))| (first, id));

        let mut pool: Vec<TransientTextureSpec> = Vec::new();
        let mut resource_slots: BTreeMap<ResourceId, usize> = BTreeMap::new();

        for (res_id, (first, last)) in sorted_res {
            let Some(desc) = self.resources.get(&res_id) else {
                continue;
            };
            let reusable = pool.iter_mut().find(|slot| {
                slot.width == desc.width
                    && slot.height == desc.height
                    && slot.format == desc.format
                    && slot.last_pass < first
            });
            if let Some(slot) = reusable {
                slot.last_pass = last;
                resource_slots.insert(res_id, slot.slot_index);
            } else {
                let slot_index = pool.len();
                pool.push(TransientTextureSpec {
                    slot_index,
                    width: desc.width,
                    height: desc.height,
                    format: desc.format,
                    first_pass: first,
                    last_pass: last,
                });
                resource_slots.insert(res_id, slot_index);
            }
        }

        Ok(CompiledGraph {
            passes,
            culled_passes,
            resource_slots,
            transient_pool: pool,
        })
    }
}

/// Builds and compiles the canonical Tier-2 render graph for `postfx` (ADR-0008 / ADR-0009).
///
/// - Full pipeline (`enable_lighting + bloom + enable_particles`): **7 passes** with optional
///   `Normal2D` (`Rgba8Unorm`) MRT G-buffer attachment on `scene_hdr_pass` when `enable_normal_maps`.
/// - `PostFxConfig::crisp_debug()` culls lighting, bloom, normal maps, and particles down to
///   **3 passes**: `scene_hdr_pass` -> `post_tonemap_pass` -> `overlay_debug_pass`.
pub fn build_canonical_render_graph(
    width: u32,
    height: u32,
    postfx: &PostFxConfig,
) -> Result<CompiledGraph, RenderError> {
    let mut g = RenderGraphBuilder::new();
    let w = width.max(1);
    let h = height.max(1);

    let hdr_scene = g.create_texture("HdrScene", w, h, TextureFormatHint::Rgba16Float);
    let emissive = g.create_texture("EmissiveMask", w, h, TextureFormatHint::Rgba16Float);
    let mut scene_writes = vec![hdr_scene, emissive];
    let normal_2d = if postfx.enable_normal_maps {
        let n = g.create_texture("Normal2D", w, h, TextureFormatHint::Rgba8Unorm);
        scene_writes.push(n);
        Some(n)
    } else {
        None
    };
    g.add_pass("scene_hdr_pass", vec![], scene_writes, false);

    let lit_input = if postfx.enable_lighting {
        let hdr_lit = g.create_texture("HdrLit", w, h, TextureFormatHint::Rgba16Float);
        let mut light_reads = vec![hdr_scene, emissive];
        if let Some(n) = normal_2d {
            light_reads.push(n);
        }
        g.add_pass("lighting_2d_pass", light_reads, vec![hdr_lit], false);
        hdr_lit
    } else {
        hdr_scene
    };

    let mut tonemap_reads = vec![lit_input];
    if postfx.bloom.enabled {
        let b_half = g.create_texture(
            "BloomHalf",
            (w / 2).max(1),
            (h / 2).max(1),
            TextureFormatHint::Rgba16Float,
        );
        let b_quarter = g.create_texture(
            "BloomQuarter",
            (w / 4).max(1),
            (h / 4).max(1),
            TextureFormatHint::Rgba16Float,
        );
        let b_eighth = g.create_texture(
            "BloomEighth",
            (w / 8).max(1),
            (h / 8).max(1),
            TextureFormatHint::Rgba16Float,
        );
        let b_out = g.create_texture(
            "BloomOut",
            (w / 2).max(1),
            (h / 2).max(1),
            TextureFormatHint::Rgba16Float,
        );
        g.add_pass(
            "bloom_downsample_pass",
            vec![lit_input, emissive],
            vec![b_half, b_quarter, b_eighth],
            false,
        );
        g.add_pass(
            "bloom_upsample_pass",
            vec![b_half, b_quarter, b_eighth],
            vec![b_out],
            false,
        );
        tonemap_reads.push(b_out);
    }

    let ldr = g.create_texture("LdrDisplay", w, h, TextureFormatHint::Rgba8Unorm);
    g.add_pass("post_tonemap_pass", tonemap_reads, vec![ldr], false);

    let overlay_input = if postfx.enable_particles {
        let ldr_particles = g.create_texture("LdrParticles", w, h, TextureFormatHint::Rgba8Unorm);
        g.add_pass("particle_pass", vec![ldr], vec![ldr_particles], false);
        ldr_particles
    } else {
        ldr
    };

    let final_out = g.create_texture("FinalOverlay", w, h, TextureFormatHint::Rgba8Unorm);
    g.add_pass(
        "overlay_debug_pass",
        vec![overlay_input],
        vec![final_out],
        true,
    );
    g.set_output(final_out);
    g.compile()
}
