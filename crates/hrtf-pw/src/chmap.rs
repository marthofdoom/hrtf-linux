//! Negotiated channel layout -> hrtf-core layout (setup time, never on the RT thread).
//!
//! PipeWire gives a channel count and one position id per channel (`audio.position`).
//! hrtf-core's layouts are index based ([`hrtf_core::Layout`]); this module turns the
//! negotiated positions into a [`Plan`]: which core layout to run and which buffer
//! channel feeds each core channel. Mapping is by POSITION when the positions are known
//! (any order is accepted), by index when they are not (UNKNOWN/AUX: loud warning), and
//! anything that is not mono/stereo/5.1/7.1 becomes an explicit, loud stereo fold-down
//! (never silence, never a guess that is not reported).

use hrtf_core::Layout;

/// SPA channel position ids (`spa/param/audio/raw.h`; asserted against the bindings in
/// the node binary).
pub const UNKNOWN: u32 = 0;
pub const NA: u32 = 1;
pub const MONO: u32 = 2;
pub const FL: u32 = 3;
pub const FR: u32 = 4;
pub const FC: u32 = 5;
pub const LFE: u32 = 6;
pub const SL: u32 = 7;
pub const SR: u32 = 8;
pub const FLC: u32 = 9;
pub const FRC: u32 = 10;
pub const RC: u32 = 11;
pub const RL: u32 = 12;
pub const RR: u32 = 13;

/// Most channels a plan can take (hrtf-core MAX_CHANNELS).
pub const MAX_IN: usize = hrtf_core::render::MAX_CHANNELS;

pub fn pos_name(p: u32) -> &'static str {
    match p {
        UNKNOWN => "UNK",
        NA => "NA",
        MONO => "MONO",
        FL => "FL",
        FR => "FR",
        FC => "FC",
        LFE => "LFE",
        SL => "SL",
        SR => "SR",
        FLC => "FLC",
        FRC => "FRC",
        RC => "RC",
        RL => "RL",
        RR => "RR",
        _ => "OTHER",
    }
}

/// Positions the node advertises for a configured sink layout (PipeWire order).
pub fn positions_for(layout: Layout) -> &'static [u32] {
    match layout {
        Layout::Mono => &[MONO],
        Layout::Stereo => &[FL, FR],
        Layout::Surround51 => &[FL, FR, FC, LFE, RL, RR],
        Layout::Surround71 => &[FL, FR, FC, LFE, RL, RR, SL, SR],
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MapKind {
    /// Positions match the core layout in its own order.
    Exact,
    /// Positions match the core layout in another order (permuted by position).
    Reordered,
    /// Channel count fits a layout but positions are unknown/unexpected: index based.
    IndexBased,
    /// Not a supported layout: folded to stereo by position, rendered as stereo.
    FoldToStereo,
}

impl MapKind {
    pub fn name(&self) -> &'static str {
        match self {
            MapKind::Exact => "exact",
            MapKind::Reordered => "reordered",
            MapKind::IndexBased => "index-based",
            MapKind::FoldToStereo => "fold-to-stereo",
        }
    }
    /// Kinds that must be reported loudly.
    pub fn is_warning(&self) -> bool {
        matches!(self, MapKind::IndexBased | MapKind::FoldToStereo)
    }
}

/// How the negotiated buffer channels feed the core.
#[derive(Debug, Clone, PartialEq)]
pub struct Plan {
    /// Negotiated channel count (buffer planes).
    pub in_channels: usize,
    pub positions: Vec<u32>,
    pub layout: Layout,
    pub kind: MapKind,
    /// `src[k]` = buffer channel feeding core channel `k` (len = layout.channels()).
    /// Unused for `FoldToStereo`.
    pub src: [usize; MAX_IN],
    /// `FoldToStereo` only: per buffer channel (left, right) gain into the stereo feed.
    pub fold: Vec<[f32; 2]>,
    /// Bypass (dry) downmix: per CORE channel (left, right) gain (plain playback,
    /// `Layout::downmix`), the D-016 level reference. For `FoldToStereo` the dry signal
    /// is the folded stereo feed itself.
    pub dry: Vec<[f32; 2]>,
}

impl Plan {
    pub fn describe(&self) -> String {
        let names: Vec<&str> = self.positions.iter().map(|&p| pos_name(p)).collect();
        format!(
            "{} ch [{}] -> core {} ({})",
            self.in_channels,
            names.join(" "),
            self.layout.name(),
            self.kind.name()
        )
    }
}

fn identity() -> [usize; MAX_IN] {
    let mut s = [0usize; MAX_IN];
    for (i, v) in s.iter_mut().enumerate() {
        *v = i;
    }
    s
}

fn dry_for(layout: Layout) -> Vec<[f32; 2]> {
    layout
        .downmix()
        .iter()
        .map(|c| [c[0] as f32, c[1] as f32])
        .collect()
}

/// Wanted positions per core-layout index; each slot lists the accepted aliases.
fn wanted(layout: Layout) -> &'static [&'static [u32]] {
    match layout {
        Layout::Mono => &[&[MONO, FC]],
        Layout::Stereo => &[&[FL], &[FR]],
        // 5.1 surrounds: RL/RR (PipeWire, Wine SPEAKER_5POINT1) or SL/SR (_SURROUND).
        Layout::Surround51 => &[&[FL], &[FR], &[FC], &[LFE], &[RL, SL], &[RR, SR]],
        Layout::Surround71 => &[&[FL], &[FR], &[FC], &[LFE], &[RL], &[RR], &[SL], &[SR]],
    }
}

fn layout_for_count(n: usize) -> Option<Layout> {
    match n {
        1 => Some(Layout::Mono),
        2 => Some(Layout::Stereo),
        6 => Some(Layout::Surround51),
        8 => Some(Layout::Surround71),
        _ => None,
    }
}

/// Try to match `pos` to `layout` by position. Returns the source map and whether it
/// is the identity.
fn match_positions(layout: Layout, pos: &[u32]) -> Option<([usize; MAX_IN], bool)> {
    let w = wanted(layout);
    if w.len() != pos.len() {
        return None;
    }
    let mut src = [0usize; MAX_IN];
    let mut used = [false; MAX_IN];
    for (k, aliases) in w.iter().enumerate() {
        let i = pos
            .iter()
            .enumerate()
            .position(|(i, p)| !used[i] && aliases.contains(p))?;
        used[i] = true;
        src[k] = i;
    }
    let ident = (0..w.len()).all(|k| src[k] == k);
    Some((src, ident))
}

/// Stereo fold gains of one position: left/right/centre-like at unity/-3 dB, LFE dropped
/// (as in the plain-playback reference), unknown channels at -3 dB to both (loud anyway).
fn fold_gain(p: u32) -> [f32; 2] {
    const H: f32 = std::f32::consts::FRAC_1_SQRT_2;
    match p {
        FL | FLC => [1.0, 0.0],
        FR | FRC => [0.0, 1.0],
        SL | RL => [H, 0.0],
        SR | RR => [0.0, H],
        FC | MONO | RC => [H, H],
        LFE | NA => [0.0, 0.0],
        _ => [H, H],
    }
}

/// Build the plan for a negotiated format. `positions` may be shorter than `channels`
/// (missing = UNKNOWN). Never fails: unsupported input folds to stereo.
pub fn plan(channels: usize, positions: &[u32]) -> Plan {
    let mut pos: Vec<u32> = (0..channels)
        .map(|i| positions.get(i).copied().unwrap_or(UNKNOWN))
        .collect();
    if channels == 0 {
        pos.clear();
    }
    if let Some(layout) = layout_for_count(channels) {
        if let Some((src, ident)) = match_positions(layout, &pos) {
            return Plan {
                in_channels: channels,
                positions: pos,
                layout,
                kind: if ident {
                    MapKind::Exact
                } else {
                    MapKind::Reordered
                },
                src,
                fold: Vec::new(),
                dry: dry_for(layout),
            };
        }
        // Right count, unexpected positions: if none of them is a known speaker
        // (UNKNOWN / AUX), index based is the only sensible reading; if they are known
        // speakers that simply do not form this layout (e.g. 6 ch FL FR SL SR TFL TFR),
        // fold by position instead of mislabelling them.
        let all_unlabelled = pos.iter().all(|&p| p == UNKNOWN || p > RR);
        if all_unlabelled {
            return Plan {
                in_channels: channels,
                positions: pos,
                layout,
                kind: MapKind::IndexBased,
                src: identity(),
                fold: Vec::new(),
                dry: dry_for(layout),
            };
        }
    }
    // Fold to stereo (also channel counts 0, 3, 4, 5, 7, > 8).
    let fold: Vec<[f32; 2]> = pos.iter().map(|&p| fold_gain(p)).collect();
    Plan {
        in_channels: channels,
        positions: pos,
        layout: Layout::Stereo,
        kind: MapKind::FoldToStereo,
        src: identity(),
        fold,
        dry: dry_for(Layout::Stereo),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_layouts() {
        for l in [
            Layout::Mono,
            Layout::Stereo,
            Layout::Surround51,
            Layout::Surround71,
        ] {
            let p = plan(l.channels(), positions_for(l));
            assert_eq!(p.layout, l);
            assert_eq!(p.kind, MapKind::Exact, "{l:?}");
            assert_eq!(p.dry.len(), l.channels());
        }
    }

    #[test]
    fn reordered_51_side_and_71() {
        // 5.1 "side" variant in an odd order.
        let p = plan(6, &[FL, FR, SL, SR, FC, LFE]);
        assert_eq!(p.layout, Layout::Surround51);
        assert_eq!(p.kind, MapKind::Reordered);
        assert_eq!(&p.src[..6], &[0, 1, 4, 5, 2, 3]);
        // 5.1 SL/SR in canonical slots is still exact (aliases).
        let p = plan(6, &[FL, FR, FC, LFE, SL, SR]);
        assert_eq!(p.kind, MapKind::Exact);
        // 7.1 ALSA order FL FR RL RR FC LFE SL SR.
        let p = plan(8, &[FL, FR, RL, RR, FC, LFE, SL, SR]);
        assert_eq!(p.layout, Layout::Surround71);
        assert_eq!(&p.src[..8], &[0, 1, 4, 5, 2, 3, 6, 7]);
        // Swapped stereo.
        let p = plan(2, &[FR, FL]);
        assert_eq!(p.kind, MapKind::Reordered);
        assert_eq!(&p.src[..2], &[1, 0]);
    }

    #[test]
    fn mono_alias_and_unknown() {
        assert_eq!(plan(1, &[FC]).kind, MapKind::Exact);
        let p = plan(2, &[]);
        assert_eq!(p.kind, MapKind::IndexBased);
        assert!(p.kind.is_warning());
        let p = plan(8, &[UNKNOWN; 8]);
        assert_eq!(
            (p.layout, p.kind),
            (Layout::Surround71, MapKind::IndexBased)
        );
    }

    #[test]
    fn unsupported_folds_loudly() {
        // Quad.
        let p = plan(4, &[FL, FR, RL, RR]);
        assert_eq!((p.layout, p.kind), (Layout::Stereo, MapKind::FoldToStereo));
        assert!(p.kind.is_warning());
        assert_eq!(p.fold.len(), 4);
        assert_eq!(p.fold[0], [1.0, 0.0]);
        assert_eq!(p.fold[3][0], 0.0);
        // 6 channels that are not 5.1: fold, not mislabel.
        let p = plan(6, &[FL, FR, SL, SR, RL, RR]);
        assert_eq!(p.kind, MapKind::FoldToStereo);
        // 0 and > 8 channels.
        assert_eq!(plan(0, &[]).kind, MapKind::FoldToStereo);
        assert_eq!(plan(10, &[FL; 10]).kind, MapKind::FoldToStereo);
        assert!(plan(4, &[FL, FR, RL, RR])
            .describe()
            .contains("fold-to-stereo"));
    }
}
