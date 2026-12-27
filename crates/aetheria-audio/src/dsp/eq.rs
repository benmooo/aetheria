//! Deterministic multi-band parametric equalizer using RBJ Audio EQ Cookbook biquads.
//!
//! Each band is compiled into a stereo Transposed Direct Form II biquad pair with
//! `libm`-backed trigonometry (`aetheria_math`) and canonicalized coefficients.
//! Bands are stored in a fixed-capacity `Vec` so processing allocates nothing.

use aetheria_math::{canonicalize_f32, cos_f32, powf_f32, sin_f32};
use core::f32::consts::PI;

use super::{flush_denormal, sanitize_sample_rate};

/// Maximum number of bands retained by a [`ParametricEq`].
pub const MAX_EQ_BANDS: usize = 8;
/// Inclusive lower frequency bound for an [`EqBand`] in Hz.
pub const MIN_EQ_FREQ_HZ: f32 = 20.0;
/// Inclusive upper frequency ceiling for an [`EqBand`] in Hz.
pub const MAX_EQ_FREQ_HZ: f32 = 20_000.0;
/// Inclusive lower gain bound for an [`EqBand`] in dB.
pub const MIN_EQ_GAIN_DB: f32 = -24.0;
/// Inclusive upper gain bound for an [`EqBand`] in dB.
pub const MAX_EQ_GAIN_DB: f32 = 24.0;
/// Inclusive lower quality-factor bound for an [`EqBand`].
pub const MIN_EQ_Q: f32 = 0.1;
/// Inclusive upper quality-factor bound for an [`EqBand`].
pub const MAX_EQ_Q: f32 = 18.0;

const DEFAULT_EQ_FREQ_HZ: f32 = 1_000.0;
const DEFAULT_EQ_Q: f32 = core::f32::consts::FRAC_1_SQRT_2;

/// Filter shape of one [`EqBand`].
#[derive(Copy, Clone, Debug, Default, Eq, PartialEq, Ord, PartialOrd, Hash)]
pub enum EqBandKind {
    /// Bell/peaking band centered at `freq_hz` with quality factor `q`.
    #[default]
    Peak,
    /// Low-shelf band with corner frequency `freq_hz`.
    LowShelf,
    /// High-shelf band with corner frequency `freq_hz`.
    HighShelf,
}

/// Descriptor for one parametric equalizer band.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct EqBand {
    /// Band filter shape.
    pub kind: EqBandKind,
    /// Center or corner frequency in Hz (`20.0..=min(20_000.0, 0.45 * sample_rate)`).
    pub freq_hz: f32,
    /// Linear gain in dB (`-24.0..=24.0`).
    pub gain_db: f32,
    /// Quality factor (`0.1..=18.0`); also sets shelf transition width.
    pub q: f32,
}

impl EqBand {
    /// Creates a peaking band.
    #[must_use]
    pub const fn peak(freq_hz: f32, gain_db: f32, q: f32) -> Self {
        Self {
            kind: EqBandKind::Peak,
            freq_hz,
            gain_db,
            q,
        }
    }

    /// Creates a low-shelf band with a default `Q` of `1/sqrt(2)`.
    #[must_use]
    pub const fn low_shelf(freq_hz: f32, gain_db: f32) -> Self {
        Self {
            kind: EqBandKind::LowShelf,
            freq_hz,
            gain_db,
            q: DEFAULT_EQ_Q,
        }
    }

    /// Creates a high-shelf band with a default `Q` of `1/sqrt(2)`.
    #[must_use]
    pub const fn high_shelf(freq_hz: f32, gain_db: f32) -> Self {
        Self {
            kind: EqBandKind::HighShelf,
            freq_hz,
            gain_db,
            q: DEFAULT_EQ_Q,
        }
    }

    /// Returns a finite, canonicalized copy clamped to the supported ranges.
    #[must_use]
    pub fn sanitized(self, sample_rate: f32) -> Self {
        let max_freq = (sample_rate * 0.45).clamp(MIN_EQ_FREQ_HZ, MAX_EQ_FREQ_HZ);
        let freq_hz = if self.freq_hz.is_finite() {
            canonicalize_f32(self.freq_hz.clamp(MIN_EQ_FREQ_HZ, max_freq))
        } else {
            canonicalize_f32(DEFAULT_EQ_FREQ_HZ.min(max_freq))
        };
        let gain_db = if self.gain_db.is_finite() {
            canonicalize_f32(self.gain_db.clamp(MIN_EQ_GAIN_DB, MAX_EQ_GAIN_DB))
        } else {
            0.0
        };
        let q = if self.q.is_finite() {
            canonicalize_f32(self.q.clamp(MIN_EQ_Q, MAX_EQ_Q))
        } else {
            canonicalize_f32(DEFAULT_EQ_Q)
        };
        Self {
            kind: self.kind,
            freq_hz,
            gain_db,
            q,
        }
    }
}

#[derive(Copy, Clone, Debug, PartialEq)]
struct EqFilter {
    b0: f32,
    b1: f32,
    b2: f32,
    a1: f32,
    a2: f32,
    z1_l: f32,
    z2_l: f32,
    z1_r: f32,
    z2_r: f32,
    identity: bool,
}

impl EqFilter {
    const fn identity() -> Self {
        Self {
            b0: 1.0,
            b1: 0.0,
            b2: 0.0,
            a1: 0.0,
            a2: 0.0,
            z1_l: 0.0,
            z2_l: 0.0,
            z1_r: 0.0,
            z2_r: 0.0,
            identity: true,
        }
    }

    fn design(band: &EqBand, sample_rate: f32) -> Self {
        if band.gain_db == 0.0 {
            return Self::identity();
        }
        let omega = 2.0 * PI * band.freq_hz / sample_rate;
        let sin_w = sin_f32(omega);
        let cos_w = cos_f32(omega);
        let alpha = sin_w / (2.0 * band.q);
        let a = powf_f32(10.0, band.gain_db / 40.0);
        let sqrt_a = powf_f32(10.0, band.gain_db / 80.0);
        let (b0, b1, b2, a0, a1, a2) = match band.kind {
            EqBandKind::Peak => {
                let two_cos = 2.0 * cos_w;
                (
                    1.0 + alpha * a,
                    -two_cos,
                    1.0 - alpha * a,
                    1.0 + alpha / a,
                    -two_cos,
                    1.0 - alpha / a,
                )
            }
            EqBandKind::LowShelf => {
                let ap1 = a + 1.0;
                let am1 = a - 1.0;
                let corner = 2.0 * sqrt_a * alpha;
                (
                    a * (ap1 - am1 * cos_w + corner),
                    2.0 * a * (am1 - ap1 * cos_w),
                    a * (ap1 - am1 * cos_w - corner),
                    ap1 + am1 * cos_w + corner,
                    -2.0 * (am1 + ap1 * cos_w),
                    ap1 + am1 * cos_w - corner,
                )
            }
            EqBandKind::HighShelf => {
                let ap1 = a + 1.0;
                let am1 = a - 1.0;
                let corner = 2.0 * sqrt_a * alpha;
                (
                    a * (ap1 + am1 * cos_w + corner),
                    -2.0 * a * (am1 + ap1 * cos_w),
                    a * (ap1 + am1 * cos_w - corner),
                    ap1 - am1 * cos_w + corner,
                    2.0 * (am1 - ap1 * cos_w),
                    ap1 - am1 * cos_w - corner,
                )
            }
        };
        let inv_a0 = 1.0 / a0;
        Self {
            b0: canonicalize_f32(b0 * inv_a0),
            b1: canonicalize_f32(b1 * inv_a0),
            b2: canonicalize_f32(b2 * inv_a0),
            a1: canonicalize_f32(a1 * inv_a0),
            a2: canonicalize_f32(a2 * inv_a0),
            z1_l: 0.0,
            z2_l: 0.0,
            z1_r: 0.0,
            z2_r: 0.0,
            identity: false,
        }
    }

    fn reset(&mut self) {
        self.z1_l = 0.0;
        self.z2_l = 0.0;
        self.z1_r = 0.0;
        self.z2_r = 0.0;
    }

    #[inline]
    fn process_stereo(&mut self, left: f32, right: f32) -> (f32, f32) {
        if self.identity {
            return (
                canonicalize_f32(clean_sample(left)),
                canonicalize_f32(clean_sample(right)),
            );
        }
        let x_l = clean_sample(left);
        let x_r = clean_sample(right);
        let y_l = self.b0 * x_l + self.z1_l;
        let z1_l = self.b1 * x_l - self.a1 * y_l + self.z2_l;
        let z2_l = self.b2 * x_l - self.a2 * y_l;
        self.z1_l = flush_denormal(z1_l);
        self.z2_l = flush_denormal(z2_l);
        let y_r = self.b0 * x_r + self.z1_r;
        let z1_r = self.b1 * x_r - self.a1 * y_r + self.z2_r;
        let z2_r = self.b2 * x_r - self.a2 * y_r;
        self.z1_r = flush_denormal(z1_r);
        self.z2_r = flush_denormal(z2_r);
        (flush_denormal(y_l), flush_denormal(y_r))
    }
}

/// Deterministic multi-band stereo parametric equalizer.
///
/// Bands process in insertion order using direct-form II transposed biquads with
/// independent left/right state. Processing never allocates and rejects up to
/// [`MAX_EQ_BANDS`] bands (additional calls to [`Self::add_band`] are ignored).
#[derive(Clone, Debug, PartialEq)]
pub struct ParametricEq {
    sample_rate: f32,
    bands: Vec<EqBand>,
    filters: Vec<EqFilter>,
}

impl ParametricEq {
    /// Creates an empty (pass-through) equalizer calibrated for `sample_rate` Hz.
    #[must_use]
    pub fn new(sample_rate: f32) -> Self {
        let sr = sanitize_sample_rate(sample_rate);
        Self {
            sample_rate: sr,
            bands: Vec::with_capacity(MAX_EQ_BANDS),
            filters: Vec::with_capacity(MAX_EQ_BANDS),
        }
    }

    /// Creates an equalizer containing a single `band`.
    #[must_use]
    pub fn with_band(sample_rate: f32, band: EqBand) -> Self {
        let mut eq = Self::new(sample_rate);
        eq.add_band(band);
        eq
    }

    /// Returns the sanitized calibration sample rate in Hz.
    #[must_use]
    pub const fn sample_rate(&self) -> f32 {
        self.sample_rate
    }

    /// Returns the active sanitized bands in processing order.
    #[must_use]
    pub fn bands(&self) -> &[EqBand] {
        &self.bands
    }

    /// Returns the number of active bands.
    #[must_use]
    pub fn len(&self) -> usize {
        self.bands.len()
    }

    /// Returns `true` when no bands are configured.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.bands.is_empty()
    }

    /// Removes all bands while retaining allocated buffers.
    pub fn clear(&mut self) {
        self.bands.clear();
        self.filters.clear();
    }

    /// Appends a sanitized band if fewer than [`MAX_EQ_BANDS`] are configured.
    pub fn add_band(&mut self, band: EqBand) -> &mut Self {
        if self.bands.len() >= MAX_EQ_BANDS {
            return self;
        }
        let clean = band.sanitized(self.sample_rate);
        self.bands.push(clean);
        self.filters
            .push(EqFilter::design(&clean, self.sample_rate));
        self
    }

    /// Replaces all bands with the sanitized bands from `bands`, truncating to
    /// [`MAX_EQ_BANDS`].
    pub fn set_bands<I>(&mut self, bands: I) -> &mut Self
    where
        I: IntoIterator<Item = EqBand>,
    {
        self.clear();
        for band in bands {
            self.add_band(band);
        }
        self
    }

    /// Clears biquad delay state while preserving band configuration.
    pub fn reset(&mut self) {
        for filter in &mut self.filters {
            filter.reset();
        }
    }

    /// Processes one stereo frame through all bands in insertion order.
    pub fn process_stereo(&mut self, left: f32, right: f32) -> (f32, f32) {
        let mut l = canonicalize_f32(clean_sample(left));
        let mut r = canonicalize_f32(clean_sample(right));
        for filter in &mut self.filters {
            let (nl, nr) = filter.process_stereo(l, r);
            l = nl;
            r = nr;
        }
        (l, r)
    }

    /// Alias for [`Self::process_stereo`].
    pub fn process_frame(&mut self, left: f32, right: f32) -> (f32, f32) {
        self.process_stereo(left, right)
    }

    /// Processes a mono sample through the left channel and returns the left output.
    pub fn process_mono(&mut self, sample: f32) -> f32 {
        self.process_stereo(sample, sample).0
    }

    /// Processes interleaved stereo samples in place; an odd trailing sample is processed mono.
    pub fn process_interleaved(&mut self, samples: &mut [f32]) {
        let mut idx = 0;
        while idx + 1 < samples.len() {
            let (l, r) = self.process_stereo(samples[idx], samples[idx + 1]);
            samples[idx] = l;
            samples[idx + 1] = r;
            idx += 2;
        }
        if idx < samples.len() {
            samples[idx] = self.process_mono(samples[idx]);
        }
    }
}

#[inline]
fn clean_sample(value: f32) -> f32 {
    if value.is_finite() {
        canonicalize_f32(value)
    } else {
        0.0
    }
}
