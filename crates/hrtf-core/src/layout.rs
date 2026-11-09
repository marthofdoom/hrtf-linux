//! Channel layouts and their fixed virtual-speaker directions.
//!
//! Azimuths use the SOFA convention: degrees counter-clockwise from front, +90 = left.
//! All speakers are at elevation 0. Channel order is the WAVE_FORMAT_EXTENSIBLE /
//! PipeWire order for each layout:
//!
//! | layout | order | angles |
//! |---|---|---|
//! | mono   | FC                         | 0 |
//! | stereo | FL FR                      | +30 -30 |
//! | 5.1    | FL FR FC LFE SL SR (= RL RR) | +30 -30 0 - +110 -110 |
//! | 7.1    | FL FR FC LFE BL BR SL SR   | +30 -30 0 - +150 -150 +90 -90 |
//!
//! 5.1 surrounds are placed at ±110° (ITU-R BS.775 surround position that 5.1 game
//! panners target); 7.1 side at ±90°, back at ±150° (brief / DESIGN). LFE has no
//! direction: it is low-passed and mixed equally into both ears (D-003).
//!
//! Mapping is INDEX-based: channel names are labels only. A 5.1 stream whose channels 4/5
//! are called RL/RR (PipeWire, Wine/Proton `SPEAKER_5POINT1` = BL BR) or SL/SR
//! (`SPEAKER_5POINT1_SURROUND`) is rendered identically at ±110° (see
//! `config/surround-device-51.conf`).

use crate::sofa::HrirSet;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Layout {
    Mono,
    Stereo,
    Surround51,
    Surround71,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Speaker {
    /// A directional virtual speaker.
    At {
        name: &'static str,
        azimuth_deg: f64,
    },
    /// Low-frequency effects: no HRIR (low-pass to both ears).
    Lfe,
}

impl Layout {
    pub fn parse(s: &str) -> Option<Layout> {
        match s {
            "mono" | "1.0" => Some(Layout::Mono),
            "stereo" | "2.0" => Some(Layout::Stereo),
            "5.1" => Some(Layout::Surround51),
            "7.1" => Some(Layout::Surround71),
            _ => None,
        }
    }

    pub fn name(&self) -> &'static str {
        match self {
            Layout::Mono => "mono",
            Layout::Stereo => "stereo",
            Layout::Surround51 => "5.1",
            Layout::Surround71 => "7.1",
        }
    }

    pub fn speakers(&self) -> &'static [Speaker] {
        use Speaker::*;
        const MONO: [Speaker; 1] = [At {
            name: "FC",
            azimuth_deg: 0.0,
        }];
        const STEREO: [Speaker; 2] = [
            At {
                name: "FL",
                azimuth_deg: 30.0,
            },
            At {
                name: "FR",
                azimuth_deg: -30.0,
            },
        ];
        const S51: [Speaker; 6] = [
            At {
                name: "FL",
                azimuth_deg: 30.0,
            },
            At {
                name: "FR",
                azimuth_deg: -30.0,
            },
            At {
                name: "FC",
                azimuth_deg: 0.0,
            },
            Lfe,
            At {
                name: "SL",
                azimuth_deg: 110.0,
            },
            At {
                name: "SR",
                azimuth_deg: -110.0,
            },
        ];
        const S71: [Speaker; 8] = [
            At {
                name: "FL",
                azimuth_deg: 30.0,
            },
            At {
                name: "FR",
                azimuth_deg: -30.0,
            },
            At {
                name: "FC",
                azimuth_deg: 0.0,
            },
            Lfe,
            At {
                name: "BL",
                azimuth_deg: 150.0,
            },
            At {
                name: "BR",
                azimuth_deg: -150.0,
            },
            At {
                name: "SL",
                azimuth_deg: 90.0,
            },
            At {
                name: "SR",
                azimuth_deg: -90.0,
            },
        ];
        match self {
            Layout::Mono => &MONO,
            Layout::Stereo => &STEREO,
            Layout::Surround51 => &S51,
            Layout::Surround71 => &S71,
        }
    }

    pub fn channels(&self) -> usize {
        self.speakers().len()
    }

    /// Plain-playback (headphone downmix) coefficient of every channel to the
    /// (left, right) ear: the level reference of D-016. Mono: m to both ears; stereo:
    /// L -> left, R -> right; 5.1/7.1: ITU-R BS.775 style, FC and surrounds/backs at
    /// -3 dB (1/sqrt 2) to their side(s). LFE is (0, 0) here: it takes the same
    /// low-passed path in the renderer and in the reference (D-003/D-011).
    pub fn downmix(&self) -> &'static [[f64; 2]] {
        const H: f64 = std::f64::consts::FRAC_1_SQRT_2;
        const MONO: [[f64; 2]; 1] = [[1.0, 1.0]];
        const STEREO: [[f64; 2]; 2] = [[1.0, 0.0], [0.0, 1.0]];
        const S51: [[f64; 2]; 6] = [
            [1.0, 0.0],
            [0.0, 1.0],
            [H, H],
            [0.0, 0.0],
            [H, 0.0],
            [0.0, H],
        ];
        const S71: [[f64; 2]; 8] = [
            [1.0, 0.0],
            [0.0, 1.0],
            [H, H],
            [0.0, 0.0],
            [H, 0.0],
            [0.0, H],
            [H, 0.0],
            [0.0, H],
        ];
        match self {
            Layout::Mono => &MONO,
            Layout::Stereo => &STEREO,
            Layout::Surround51 => &S51,
            Layout::Surround71 => &S71,
        }
    }

    /// Calibration target of every channel (D-033, supersedes the per-channel downmix
    /// target of D-018 for 5.1/7.1): ear amplitudes `(d_L, d_R)` of a unit-power feed
    /// whose rendered total two-ear pink power the channel's HRIR pair is calibrated to.
    /// Every DIRECTIONAL speaker gets the same total `T/N` (`T` = sum of the downmix
    /// totals `d_L² + d_R²` over the `N` directional channels), so a hard-panned source
    /// is equally loud from every speaker, and decorrelated equal-power input over all
    /// directional channels still has the downmix's total power (D-016). The vector keeps
    /// the downmix direction (only used by the stereo LF split, where nothing changes:
    /// stereo and mono already have equal targets). LFE: (0, 0), not calibrated (D-003/D-011).
    /// 5.1: `T/N = 4/5` (fronts/centre -0.97 dB, surrounds +2.04 dB vs their downmix
    /// level); 7.1: `5/7` (-1.46 / +1.55 dB).
    pub fn calibration_targets(&self) -> Vec<[f64; 2]> {
        let dm = self.downmix();
        let dir = |i: usize| matches!(self.speakers()[i], Speaker::At { .. });
        let tot = |d: &[f64; 2]| d[0] * d[0] + d[1] * d[1];
        let n = (0..dm.len()).filter(|&i| dir(i)).count().max(1);
        let t = (0..dm.len())
            .filter(|&i| dir(i))
            .map(|i| tot(&dm[i]))
            .sum::<f64>()
            / n as f64;
        dm.iter()
            .enumerate()
            .map(|(i, d)| {
                let p = tot(d);
                if dir(i) && p > 0.0 {
                    let s = (t / p).sqrt();
                    [d[0] * s, d[1] * s]
                } else {
                    [0.0, 0.0]
                }
            })
            .collect()
    }

    /// Index of the LFE channel, if any.
    pub fn lfe_index(&self) -> Option<usize> {
        self.speakers()
            .iter()
            .position(|s| matches!(s, Speaker::Lfe))
    }
}

/// Wrap any azimuth to (-180, 180].
pub fn wrap_deg(a: f64) -> f64 {
    let mut x = a % 360.0;
    if x <= -180.0 {
        x += 360.0;
    } else if x > 180.0 {
        x -= 360.0;
    }
    x
}

/// Resolved speaker: channel index, measurement index in the HRIR set, the azimuth
/// actually used (grid azimuth, wrapped to (-180, 180]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Resolved {
    pub channel: usize,
    pub measurement: usize,
    pub wanted_deg: f64,
    pub used_az_deg: f64,
    pub used_el_deg: f64,
}

/// Nearest-neighbour HRIR for every directional speaker of `layout` (LFE skipped).
pub fn resolve(layout: Layout, set: &HrirSet) -> Vec<Resolved> {
    layout
        .speakers()
        .iter()
        .enumerate()
        .filter_map(|(ch, s)| match *s {
            Speaker::At { azimuth_deg, .. } => {
                let m = set.nearest(azimuth_deg, 0.0);
                let p = set.positions()[m];
                Some(Resolved {
                    channel: ch,
                    measurement: m,
                    wanted_deg: azimuth_deg,
                    used_az_deg: wrap_deg(p.azimuth_deg),
                    used_el_deg: p.elevation_deg,
                })
            }
            Speaker::Lfe => None,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn calibration_targets_equal_and_total_preserving() {
        for l in [
            Layout::Mono,
            Layout::Stereo,
            Layout::Surround51,
            Layout::Surround71,
        ] {
            let t = l.calibration_targets();
            let dm = l.downmix();
            let tot = |d: &[f64; 2]| d[0] * d[0] + d[1] * d[1];
            let sum_t: f64 = t.iter().map(tot).sum();
            let sum_d: f64 = dm.iter().map(tot).sum();
            assert!((sum_t - sum_d).abs() < 1e-12, "{}", l.name());
            let dirs: Vec<f64> = t.iter().map(tot).filter(|p| *p > 0.0).collect();
            assert!(
                dirs.iter().all(|p| (p - dirs[0]).abs() < 1e-12),
                "{}",
                l.name()
            );
            if let Some(i) = l.lfe_index() {
                assert_eq!(t[i], [0.0, 0.0]);
            }
            // Same direction as the downmix vector.
            for (a, d) in t.iter().zip(dm) {
                assert!((a[0] * d[1] - a[1] * d[0]).abs() < 1e-12);
            }
        }
        let t51 = Layout::Surround51.calibration_targets();
        assert!((t51[0][0].powi(2) - 0.8).abs() < 1e-12);
        let t71 = Layout::Surround71.calibration_targets();
        assert!((t71[4][0].powi(2) - 5.0 / 7.0).abs() < 1e-12);
    }
}
