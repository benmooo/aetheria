//! Deterministic text shaping, kerning, BiDi run ordering, line wrapping, and RGBA8 glyph atlas.

use std::collections::{BTreeMap, VecDeque};

use aetheria_perception::{FONT_ADVANCE, FONT_HEIGHT, FONT_WIDTH, glyph_rows};
use serde::{Deserialize, Serialize};

/// Logical bitmap/fallback font face identifier.
#[derive(Copy, Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FontFaceId {
    Ascii5x7,
    LatinExt8x8,
    CjkWide12x12,
    TofuFallback,
}

/// Ordered fallback face list used to resolve a [`FontFaceId`] for each Unicode scalar.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct FontFallbackChain {
    pub faces: Vec<FontFaceId>,
}

impl Default for FontFallbackChain {
    fn default() -> Self {
        Self {
            faces: vec![
                FontFaceId::Ascii5x7,
                FontFaceId::LatinExt8x8,
                FontFaceId::CjkWide12x12,
                FontFaceId::TofuFallback,
            ],
        }
    }
}

impl FontFallbackChain {
    pub fn new(faces: Vec<FontFaceId>) -> Self {
        Self { faces }
    }

    pub const fn face_supports_char(face: FontFaceId, ch: char) -> bool {
        let cp = ch as u32;
        match face {
            FontFaceId::Ascii5x7 => matches!(cp, 0x20..=0x7E),
            FontFaceId::LatinExt8x8 => matches!(
                cp,
                0x00A0..=0x024F | 0x0370..=0x052F | 0x0590..=0x05FF | 0x0600..=0x06FF
                    | 0x0750..=0x077F | 0x2010..=0x205E | 0xFB50..=0xFDFF | 0xFE70..=0xFEFF
            ),
            FontFaceId::CjkWide12x12 => is_east_asian_wide(ch),
            FontFaceId::TofuFallback => true,
        }
    }

    pub fn resolve_face(&self, ch: char) -> FontFaceId {
        self.faces
            .iter()
            .copied()
            .find(|&f| Self::face_supports_char(f, ch))
            .unwrap_or(FontFaceId::TofuFallback)
    }
}

/// Resolved integer pixel metrics for a single shaped glyph.
#[derive(Copy, Clone, Debug, Eq, PartialEq, Hash, Serialize, Deserialize)]
pub struct GlyphMetrics {
    pub advance_px: u32,
    pub width_px: u32,
    pub height_px: u32,
    pub bearing_x: i32,
    pub bearing_y: i32,
    pub face: FontFaceId,
}

/// Cache key `(ch, face, font_size_px)` for [`GlyphAtlas`].
#[derive(Copy, Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize, Deserialize)]
pub struct GlyphCacheKey {
    pub ch: char,
    pub face: FontFaceId,
    pub font_size_px: u32,
}

/// Cached straight-alpha RGBA8 glyph bitmap and associated metrics.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct RasterizedGlyph {
    pub key: GlyphCacheKey,
    pub metrics: GlyphMetrics,
    pub width_px: u32,
    pub height_px: u32,
    pub rgba8: Vec<u8>,
}

#[derive(Clone, Debug)]
pub struct GlyphAtlas {
    cache: BTreeMap<GlyphCacheKey, RasterizedGlyph>,
    fifo: VecDeque<GlyphCacheKey>,
    max_entries: usize,
}

impl Default for GlyphAtlas {
    fn default() -> Self {
        Self::new()
    }
}

impl GlyphAtlas {
    pub fn new() -> Self {
        Self::with_capacity_limit(4096)
    }

    pub fn with_capacity_limit(max_entries: usize) -> Self {
        Self {
            cache: BTreeMap::new(),
            fifo: VecDeque::new(),
            max_entries: max_entries.max(1),
        }
    }

    pub fn len(&self) -> usize {
        self.cache.len()
    }

    pub fn is_empty(&self) -> bool {
        self.cache.is_empty()
    }

    pub fn clear(&mut self) {
        self.cache.clear();
        self.fifo.clear();
    }

    pub fn get(&self, ch: char, face: FontFaceId, font_size_px: u32) -> Option<&RasterizedGlyph> {
        let key = GlyphCacheKey {
            ch,
            face,
            font_size_px,
        };
        self.cache.get(&key)
    }

    pub fn rasterize_or_get(
        &mut self,
        ch: char,
        face: FontFaceId,
        font_size_px: u32,
    ) -> &RasterizedGlyph {
        let key = GlyphCacheKey {
            ch,
            face,
            font_size_px,
        };
        if !self.cache.contains_key(&key) {
            if self.cache.len() >= self.max_entries
                && let Some(evict) = self.fifo.pop_front()
            {
                self.cache.remove(&evict);
            }
            self.fifo.push_back(key);
            self.cache.insert(key, rasterize_glyph(key));
        }
        self.cache.get(&key).expect("glyph inserted into atlas")
    }
}

/// Paragraph or run writing direction.
#[derive(Copy, Clone, Debug, Default, Eq, PartialEq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TextDirection {
    #[default]
    Ltr,
    Rtl,
}

/// A single positioned glyph within a [`ShapedLine`].
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct ShapedGlyph {
    pub ch: char,
    pub cluster: u32,
    pub x_px: i32,
    pub y_px: i32,
    pub metrics: GlyphMetrics,
}

/// A single visually ordered line of shaped glyphs.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct ShapedLine {
    pub glyphs: Vec<ShapedGlyph>,
    pub width_px: u32,
    pub height_px: u32,
}

/// Complete shaped multi-line text output from [`TextShaper`].
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct ShapedText {
    pub lines: Vec<ShapedLine>,
    pub width_px: u32,
    pub height_px: u32,
    pub direction: TextDirection,
}

/// Deterministic CPU text shaper with fallback faces, kerning, BiDi run ordering, and wrapping.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TextShaper {
    pub fallback_chain: FontFallbackChain,
    pub line_gap_px: u32,
}

impl Default for TextShaper {
    fn default() -> Self {
        Self {
            fallback_chain: FontFallbackChain::default(),
            line_gap_px: 2,
        }
    }
}

impl TextShaper {
    pub fn new(fallback_chain: FontFallbackChain) -> Self {
        Self {
            fallback_chain,
            line_gap_px: 2,
        }
    }

    pub fn with_line_gap(mut self, line_gap_px: u32) -> Self {
        self.line_gap_px = line_gap_px;
        self
    }

    pub fn detect_direction(text: &str) -> TextDirection {
        text.chars()
            .find_map(|ch| match classify_bidi(ch) {
                1 => Some(TextDirection::Rtl),
                0 => Some(TextDirection::Ltr),
                _ => None,
            })
            .unwrap_or(TextDirection::Ltr)
    }

    pub fn glyph_metrics(&self, ch: char, font_size_px: u32) -> GlyphMetrics {
        metrics_for_face(self.fallback_chain.resolve_face(ch), font_size_px)
    }

    /// Returns deterministic base-unit kerning adjustment (`<= 0`) for an adjacent pair.
    pub const fn kerning_base_px(left: char, right: char) -> i32 {
        match (left, right) {
            ('A', 'V' | 'W' | 'T' | 'Y')
            | ('F' | 'P', 'A')
            | ('L', 'T' | 'V' | 'W' | 'Y')
            | ('T', 'a' | 'e' | 'i' | 'o' | 'r' | 'u' | 'w' | 'y')
            | ('V' | 'W' | 'Y', 'A' | 'a' | 'e' | 'o') => -1,
            _ => 0,
        }
    }

    pub fn kerning_px(&self, left: char, right: char, font_size_px: u32) -> i32 {
        match Self::kerning_base_px(left, right) {
            0 => 0,
            b => -(scale_up((-b) as u32, font_size_px) as i32),
        }
    }

    /// Shapes `text` at `font_size_px` with optional greedy wrapping at `max_width_px` and BiDi ordering.
    pub fn shape(
        &self,
        text: &str,
        font_size_px: u32,
        max_width_px: Option<u32>,
        base_dir: TextDirection,
    ) -> ShapedText {
        if text.is_empty() || font_size_px == 0 {
            return ShapedText {
                lines: Vec::new(),
                width_px: 0,
                height_px: 0,
                direction: base_dir,
            };
        }
        let max_w = max_width_px.map(|w| w.max(1));
        let mut logical_lines: Vec<Vec<(u32, char)>> = Vec::new();
        let mut byte_offset = 0usize;
        for hard in text.split('\n') {
            self.break_hard_line(hard, byte_offset, font_size_px, max_w, &mut logical_lines);
            byte_offset = byte_offset.saturating_add(hard.len()).saturating_add(1);
        }

        let mut lines = Vec::with_capacity(logical_lines.len());
        let mut max_line_w = 0u32;
        for (idx, logical) in logical_lines.into_iter().enumerate() {
            let visual = reorder_bidi_line(&logical, base_dir);
            let y =
                (idx as u32).saturating_mul(font_size_px.saturating_add(self.line_gap_px)) as i32;
            let shaped = self.layout_chars(visual.into_iter(), font_size_px, y, true);
            max_line_w = max_line_w.max(shaped.width_px);
            lines.push(shaped);
        }
        let n = lines.len() as u32;
        let height_px = n
            .saturating_mul(font_size_px)
            .saturating_add(n.saturating_sub(1).saturating_mul(self.line_gap_px));
        ShapedText {
            lines,
            width_px: max_line_w,
            height_px,
            direction: base_dir,
        }
    }

    fn break_hard_line(
        &self,
        hard: &str,
        base_offset: usize,
        sz: u32,
        max_w: Option<u32>,
        out: &mut Vec<Vec<(u32, char)>>,
    ) {
        let items: Vec<(u32, char)> = hard
            .char_indices()
            .map(|(i, ch)| (base_offset.saturating_add(i) as u32, ch))
            .collect();
        let Some(limit) = max_w.filter(|_| !items.is_empty()) else {
            out.push(items);
            return;
        };
        let (mut cur, mut i, mut wrapped) = (Vec::new(), 0usize, false);
        while i < items.len() {
            let start = i;
            let sp = matches!(items[i].1, ' ' | '\t');
            i += 1;
            if sp {
                while i < items.len() && matches!(items[i].1, ' ' | '\t') {
                    i += 1;
                }
                if !(cur.is_empty() && wrapped) {
                    if cur.is_empty() || self.fits(&cur, &items[start..i], sz, limit) {
                        cur.extend_from_slice(&items[start..i]);
                    } else {
                        out.push(std::mem::take(&mut cur));
                        wrapped = true;
                    }
                }
                continue;
            }
            if !is_east_asian_wide(items[start].1) {
                while i < items.len()
                    && !matches!(items[i].1, ' ' | '\t')
                    && !is_east_asian_wide(items[i].1)
                {
                    i += 1;
                }
            }
            if !cur.is_empty() && !self.fits(&cur, &items[start..i], sz, limit) {
                while cur.last().is_some_and(|&(_, c)| matches!(c, ' ' | '\t')) {
                    cur.pop();
                }
                if !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                }
            }
            for &it in &items[start..i] {
                if !cur.is_empty() && !self.fits(&cur, &[it], sz, limit) {
                    out.push(std::mem::take(&mut cur));
                }
                cur.push(it);
            }
            wrapped = false;
        }
        if !cur.is_empty() || !wrapped {
            out.push(cur);
        }
    }

    fn fits(&self, a: &[(u32, char)], b: &[(u32, char)], sz: u32, max_w: u32) -> bool {
        self.layout_chars(a.iter().chain(b).copied(), sz, 0, false)
            .width_px
            <= max_w
    }

    fn layout_chars(
        &self,
        chars: impl Iterator<Item = (u32, char)>,
        font_size_px: u32,
        y_px: i32,
        emit_glyphs: bool,
    ) -> ShapedLine {
        let mut glyphs = Vec::new();
        let (mut bx, mut max_r, mut prev) = (0i32, 0i32, None);
        for (cluster, ch) in chars {
            let face = self.fallback_chain.resolve_face(ch);
            if let Some(p) = prev {
                bx = bx.saturating_add(Self::kerning_base_px(p, ch));
            }
            let (bw, ba) = base_dims_for_face(face);
            if emit_glyphs {
                glyphs.push(ShapedGlyph {
                    ch,
                    cluster,
                    x_px: scale_up(bx.max(0) as u32, font_size_px) as i32,
                    y_px,
                    metrics: metrics_for_face(face, font_size_px),
                });
            }
            max_r = max_r.max(bx.saturating_add(bw as i32));
            bx = bx.saturating_add(ba as i32);
            prev = Some(ch);
        }
        ShapedLine {
            glyphs,
            width_px: scale_up(max_r.max(0) as u32, font_size_px),
            height_px: font_size_px,
        }
    }
}

fn classify_bidi(ch: char) -> u8 {
    match ch as u32 {
        0x0030..=0x0039 | 0x0660..=0x0669 | 0x06F0..=0x06F9 => 2,
        0x200F
        | 0x0590..=0x05FF
        | 0x0600..=0x06FF
        | 0x0750..=0x077F
        | 0xFB50..=0xFDFF
        | 0xFE70..=0xFEFF => 1,
        0x200E | 0x0041..=0x005A | 0x0061..=0x007A | 0x00C0..=0x024F | 0x0370..=0x052F => 0,
        _ if is_east_asian_wide(ch) => 0,
        _ => 3,
    }
}

fn reorder_bidi_line(logical: &[(u32, char)], base_dir: TextDirection) -> Vec<(u32, char)> {
    let n = logical.len();
    if n <= 1 {
        return logical.to_vec();
    }
    let base = u8::from(base_dir == TextDirection::Rtl);
    let ltr = if base == 0 { 0 } else { 2 };
    let mut lvls: Vec<Option<u8>> = (0..n)
        .map(|i| match classify_bidi(logical[i].1) {
            1 => Some(1),
            0 | 2 => Some(ltr),
            _ if i > 0
                && i + 1 < n
                && matches!(logical[i].1, '.' | ',' | '/' | ':' | '-' | '+')
                && classify_bidi(logical[i - 1].1) == 2
                && classify_bidi(logical[i + 1].1) == 2 =>
            {
                Some(ltr)
            }
            _ => None,
        })
        .collect();
    let mut i = 0;
    while i < n {
        if lvls[i].is_some() {
            i += 1;
            continue;
        }
        let s = i;
        while i < n && lvls[i].is_none() {
            i += 1;
        }
        let l = s.checked_sub(1).and_then(|j| lvls[j]);
        let r = (i < n).then(|| lvls[i]).flatten();
        lvls[s..i].fill(Some(l.filter(|&a| Some(a) == r).unwrap_or(base)));
    }
    let res: Vec<u8> = lvls.into_iter().map(|x| x.unwrap_or(base)).collect();
    let mut out = logical.to_vec();
    for lvl in (1..=res.iter().copied().max().unwrap_or(0)).rev() {
        let mut idx = 0;
        while idx < n {
            while idx < n && res[idx] < lvl {
                idx += 1;
            }
            let start = idx;
            while idx < n && res[idx] >= lvl {
                idx += 1;
            }
            out[start..idx].reverse();
        }
    }
    out
}

/// Returns `true` for East Asian Wide / Fullwidth Unicode scalars (CJK, Kana, Hangul, Fullwidth).
pub const fn is_east_asian_wide(ch: char) -> bool {
    matches!(
        ch as u32,
        0x1100..=0x115F | 0x2329..=0x232A | 0x2E80..=0x33FF | 0x3400..=0x4DBF | 0x4E00..=0x9FFF
            | 0xA000..=0xA4CF | 0xAC00..=0xD7A3 | 0xF900..=0xFAFF | 0xFE10..=0xFE6F
            | 0xFF00..=0xFF60 | 0xFFE0..=0xFFE6 | 0x20000..=0x2FFFD | 0x30000..=0x3FFFD
    )
}

const fn base_dims_for_face(face: FontFaceId) -> (u32, u32) {
    match face {
        FontFaceId::Ascii5x7 => (FONT_WIDTH, FONT_ADVANCE),
        FontFaceId::LatinExt8x8 | FontFaceId::TofuFallback => (6, 7),
        FontFaceId::CjkWide12x12 => (FONT_ADVANCE * 2 - 1, FONT_ADVANCE * 2),
    }
}

const fn scale_up(base: u32, font_size_px: u32) -> u32 {
    if font_size_px == 0 {
        0
    } else {
        base.saturating_mul(font_size_px).div_ceil(FONT_HEIGHT)
    }
}

fn metrics_for_face(face: FontFaceId, font_size_px: u32) -> GlyphMetrics {
    let (bw, ba) = base_dims_for_face(face);
    let min_dim = u32::from(font_size_px > 0);
    GlyphMetrics {
        advance_px: scale_up(ba, font_size_px).max(min_dim),
        width_px: scale_up(bw, font_size_px).max(min_dim),
        height_px: font_size_px,
        bearing_x: 0,
        bearing_y: font_size_px as i32,
        face,
    }
}

fn rasterize_glyph(key: GlyphCacheKey) -> RasterizedGlyph {
    let metrics = metrics_for_face(key.face, key.font_size_px);
    let (w, h) = (metrics.width_px.max(1), metrics.height_px.max(1));
    let mut rgba8 = vec![0u8; (w as usize).saturating_mul(h as usize).saturating_mul(4)];
    match key.face {
        FontFaceId::Ascii5x7 => blit_scaled_grid(
            &glyph_rows(key.ch).map(u16::from),
            FONT_WIDTH,
            FONT_HEIGHT,
            w,
            h,
            &mut rgba8,
        ),
        FontFaceId::LatinExt8x8 => blit_scaled_grid(&latin_ext_8x8(key.ch), 8, 8, w, h, &mut rgba8),
        FontFaceId::CjkWide12x12 => blit_scaled_grid(&cjk_12x12(key.ch), 12, 12, w, h, &mut rgba8),
        FontFaceId::TofuFallback => {
            for py in 0..h {
                for px in 0..w {
                    if px == 0 || py == 0 || px + 1 == w || py + 1 == h {
                        let i = ((py * w + px) * 4) as usize;
                        rgba8[i..i + 4].copy_from_slice(&[255, 255, 255, 255]);
                    }
                }
            }
        }
    }
    RasterizedGlyph {
        key,
        metrics,
        width_px: w,
        height_px: h,
        rgba8,
    }
}

fn blit_scaled_grid(src: &[u16], sw: u32, sh: u32, dw: u32, dh: u32, dst: &mut [u8]) {
    for py in 0..dh {
        let row = src[((py * sh) / dh).min(sh - 1) as usize];
        for px in 0..dw {
            if ((row >> (sw - 1 - ((px * sw) / dw).min(sw - 1))) & 1) != 0 {
                let idx = ((py * dw + px) * 4) as usize;
                dst[idx..idx + 4].copy_from_slice(&[255, 255, 255, 255]);
            }
        }
    }
}

fn latin_ext_8x8(ch: char) -> [u16; 8] {
    let (cp, mut rows) = (ch as u32, [0, 0, 0x3C, 0, 0, 0, 0x3C, 0u16]);
    let seed = cp.wrapping_mul(0x9E37_79B1) ^ (cp >> 3);
    if matches!(cp, 0x00C0..=0x024F) {
        rows[0] = [0x18, 0x24, 0x3C][(cp % 3) as usize];
    }
    for (r, slot) in rows.iter_mut().enumerate().skip(2).take(5) {
        *slot |= (((seed >> ((r as u32) * 3)) & 0x3C) as u16) | 0x42;
    }
    rows
}

fn cjk_12x12(ch: char) -> [u16; 12] {
    let cp = ch as u32;
    let (h1, h2) = (cp.wrapping_mul(0x9E37_79B1), cp.wrapping_mul(0x85EB_CA6B));
    let mut rows = [0u16; 12];
    rows[1] = 0x07FE;
    rows[10] = 0x0402;
    for (r, slot) in rows.iter_mut().enumerate().skip(2).take(8) {
        *slot = 0x0402
            | (((h1.rotate_left(r as u32) ^ h2) & 0x03FC) as u16)
            | (u16::from(((h1 >> r) & 1) != 0) * 0x03FC)
            | (u16::from(((h2 >> r) & 1) != 0) * 0x0060);
    }
    rows
}
