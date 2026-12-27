//! Live bus-graph and master effect-chain controls for [`SoftwareMixerBackend`].

use crate::bus_graph::{AudioBusGraph, AudioBusGraphError};
use crate::bus_graph_mix::{LiveBusGraph, MixScratch};
use crate::dsp::AudioEffectChain;

use super::mixer_impl::SoftwareMixerBackend;

impl SoftwareMixerBackend {
    /// Installs (`Some`) or clears (`None`) a live [`AudioBusGraph`] for `render_frames`.
    ///
    /// The graph is validated and precompiled once here; invalid graphs (parent cycles,
    /// invalid gains/names, or no unambiguous master bus) return an error and leave any
    /// previously installed graph and scalar mixer configuration untouched. Per-frame
    /// rendering reuses the precompiled plan and preallocated scratch buffers with zero
    /// heap allocation.
    ///
    /// Live graph routing semantics:
    /// - Raw voice sums for [`crate::AudioBus::Bgm`], [`crate::AudioBus::Sfx`],
    ///   [`crate::AudioBus::Ui`], and [`crate::AudioBus::Master`] feed graph buses named
    ///   `bgm`, `sfx`, `ui`, and the graph's master bus (preferring a bus literally named
    ///   `master`). Missing `bgm`/`sfx`/`ui` buses omit that input; the master bus is
    ///   required.
    /// - Graph node gains, mute/solo flags, parent routing, and auxiliary sends supersede
    ///   the scalar `bus_gain` values for those four buses. The graph's master output is
    ///   the dry output (the scalar master gain is not applied a second time).
    /// - BGM sidechain ducking is applied to the raw BGM input before the graph, keyed by
    ///   the raw SFX sum. Per-bus reverb sends use the graph's post-routing `bgm`/`sfx`/`ui`
    ///   frames, and the reverb wet return is routed through the graph's master bus input
    ///   so master gain/mute/solo semantics apply consistently.
    /// - Master filter, master effect chain, and `soft_limit` still run after the graph in
    ///   the usual order.
    ///
    /// With `None` (the default), the original scalar mixing path is used bit-for-bit.
    ///
    /// # Errors
    /// Returns [`AudioBusGraphError`] when the graph fails validation or has no unique
    /// master bus.
    pub fn set_bus_graph(
        &mut self,
        graph: Option<AudioBusGraph>,
    ) -> Result<(), AudioBusGraphError> {
        match graph {
            Some(graph) => {
                let live = LiveBusGraph::compile(&graph)?;
                let scratch = MixScratch::new(live.bus_count());
                self.live_graph = Some(live);
                self.live_graph_scratch = scratch;
                Ok(())
            }
            None => {
                self.clear_bus_graph();
                Ok(())
            }
        }
    }

    /// Clears any live bus graph, restoring the default scalar mixing path.
    pub fn clear_bus_graph(&mut self) {
        self.live_graph = None;
        self.live_graph_scratch = MixScratch::new(0);
    }

    /// Returns the currently installed live bus graph, if any.
    #[must_use]
    pub fn bus_graph(&self) -> Option<&AudioBusGraph> {
        self.live_graph.as_ref().map(LiveBusGraph::graph)
    }

    /// Returns `true` when a live bus graph is installed.
    #[must_use]
    pub const fn has_bus_graph(&self) -> bool {
        self.live_graph.is_some()
    }

    /// Returns the number of buses in the live graph (`0` when none is installed).
    #[must_use]
    pub fn live_bus_count(&self) -> usize {
        self.live_graph.as_ref().map_or(0, LiveBusGraph::bus_count)
    }

    /// Installs (`Some`) or clears (`None`) the master insert [`AudioEffectChain`].
    ///
    /// The chain runs on the stereo master signal after the master biquad filter and
    /// before `soft_limit`. Stages own their own sample-rate calibration; with `None`
    /// the mixer output is unchanged bit-for-bit.
    pub fn set_master_effect_chain(&mut self, chain: Option<AudioEffectChain>) {
        self.master_effect_chain = chain;
    }

    /// Returns the installed master effect chain, if any.
    #[must_use]
    pub fn master_effect_chain(&self) -> Option<&AudioEffectChain> {
        self.master_effect_chain.as_ref()
    }

    /// Returns a mutable reference to the installed master effect chain, if any.
    pub fn master_effect_chain_mut(&mut self) -> Option<&mut AudioEffectChain> {
        self.master_effect_chain.as_mut()
    }
}
