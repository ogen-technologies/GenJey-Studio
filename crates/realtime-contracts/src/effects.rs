//! Prepared effect parameters. Units are Hz, milliseconds and linear ratios.
use serde::{Deserialize, Serialize};

pub const MAX_TRACK_EFFECTS: usize = 4;
pub const MAX_EFFECT_MEMORY_BYTES: usize = 64 * 1024 * 1024;

/// Maximum extra render time, including a bass extension and serial returns.
pub const MAX_RELEASE_SECONDS: u32 = 60;

/// Reverb 2 stores physical time separately from the geometry of the room.
/// Bass and treble controls shape the decay inside the feedback loop.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReverbSettings {
    pub decay_s: f32,
    pub room_size: f32,
    pub predelay_ms: f32,
    pub diffusion: f32,
    pub damping: f32,
    pub width: f32,
    pub low_cut_hz: f32,
    pub high_cut_hz: f32,
    pub bass_ratio: f32,
    pub crossover_hz: f32,
    pub mod_depth: f32,
    pub mod_rate_hz: f32,
    pub early: f32,
    pub late: f32,
    pub mix: f32,
}

impl Default for ReverbSettings {
    fn default() -> Self {
        Self {
            decay_s: 4.0,
            room_size: 0.72,
            predelay_ms: 24.0,
            diffusion: 0.86,
            damping: 0.3,
            width: 1.0,
            low_cut_hz: 90.0,
            high_cut_hz: 16_000.0,
            bass_ratio: 1.0,
            crossover_hz: 300.0,
            mod_depth: 0.15,
            mod_rate_hz: 0.35,
            early: 0.35,
            late: 1.0,
            mix: 0.36,
        }
    }
}

/// Numbered slots stay stable across a drag, deletion or a frequency crossing.
/// The first slot retains the EqGainDb lane of a historical one-band insert.
pub const EQ_BANDS: usize = 7;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[repr(u8)]
pub enum EqShape {
    Bell,
    LowShelf,
    HighShelf,
    HighPass,
    LowPass,
    Notch,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EqBand {
    pub shape: EqShape,
    pub frequency_hz: f32,
    pub gain_db: f32,
    pub q: f32,
    pub enabled: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", deny_unknown_fields)]
pub enum EffectProgram {
    LowPass {
        cutoff_hz: f32,
    },
    Drive {
        amount: f32,
        mix: f32,
    },
    Delay {
        time_ms: f32,
        feedback: f32,
        mix: f32,
    },
    /// Legacy one-band peaking EQ, retained for sample-identical playback.
    ParametricEq {
        frequency_hz: f32,
        q: f32,
        gain_db: f32,
    },
    /// One stereo insert. Empty and bypassed slots are distinct.
    MultiEq {
        bands: [Option<EqBand>; EQ_BANDS],
    },
    /// Linked stereo peak detector, hard knee, explicit gain and lookahead.
    Compressor {
        threshold_db: f32,
        ratio: f32,
        attack_ms: f32,
        release_ms: f32,
        makeup_db: f32,
        lookahead_ms: f32,
        mix: f32,
    },
    /// Original bounded stereo Schroeder network, no freeze or infinite tail.
    Reverb {
        room_size: f32,
        damping: f32,
        mix: f32,
    },
    Reverb2(ReverbSettings),
    Chorus {
        rate_hz: f32,
        depth: f32,
        width: f32,
        mix: f32,
    },
    Phaser {
        rate_hz: f32,
        depth: f32,
        feedback: f32,
        mix: f32,
    },
    PingPong {
        time_ms: f32,
        feedback: f32,
        damping: f32,
        spread: f32,
        mix: f32,
    },
    Space {
        room_size: f32,
        damping: f32,
        predelay_ms: f32,
        width: f32,
        low_cut_hz: f32,
        mix: f32,
    },
}
impl EffectProgram {
    /// Schema 12 readers do not know these processors.
    pub const fn requires_schema_13(&self) -> bool {
        matches!(
            self,
            Self::Chorus { .. } | Self::Phaser { .. } | Self::PingPong { .. } | Self::Space { .. }
        )
    }

    /// Control-thread admission; never called from a DSP sample loop.
    pub fn validate(self) -> Result<(), &'static str> {
        let unit = |x: f32| x.is_finite() && (0.0..=1.0).contains(&x);
        let range = |x: f32, low: f32, high: f32| x.is_finite() && (low..=high).contains(&x);
        let valid = match self {
            Self::MultiEq { bands } => bands.iter().flatten().all(|b| {
                range(b.frequency_hz, 20., 20_000.)
                    && range(b.q, 0.1, 18.)
                    && range(b.gain_db, -24., 24.)
            }),
            Self::Reverb2(p) => {
                range(p.decay_s, 0.2, 20.0)
                    && unit(p.room_size)
                    && range(p.predelay_ms, 0.0, 500.0)
                    && unit(p.diffusion)
                    && unit(p.damping)
                    && unit(p.width)
                    && range(p.low_cut_hz, 20.0, 1500.0)
                    && range(p.high_cut_hz, 1500.0, 20_000.0)
                    && range(p.bass_ratio, 0.25, 2.0)
                    && range(p.crossover_hz, 50.0, 1000.0)
                    && unit(p.mod_depth)
                    && range(p.mod_rate_hz, 0.05, 4.0)
                    && range(p.early, 0.0, 2.0)
                    && range(p.late, 0.0, 2.0)
                    && unit(p.mix)
            }
            Self::Chorus {
                rate_hz,
                depth,
                width,
                mix,
            } => range(rate_hz, 0.05, 8.0) && unit(depth) && unit(width) && unit(mix),
            Self::Phaser {
                rate_hz,
                depth,
                feedback,
                mix,
            } => {
                range(rate_hz, 0.05, 8.0)
                    && unit(depth)
                    && range(feedback, -0.85, 0.85)
                    && unit(mix)
            }
            Self::PingPong {
                time_ms,
                feedback,
                damping,
                spread,
                mix,
            } => {
                range(time_ms, 1.0, 1000.0)
                    && range(feedback, 0.0, 0.85)
                    && unit(damping)
                    && unit(spread)
                    && unit(mix)
            }
            Self::Space {
                room_size,
                damping,
                predelay_ms,
                width,
                low_cut_hz,
                mix,
            } => {
                unit(room_size)
                    && unit(damping)
                    && range(predelay_ms, 0.0, 200.0)
                    && unit(width)
                    && range(low_cut_hz, 20.0, 1500.0)
                    && unit(mix)
            }
            Self::LowPass { cutoff_hz } => {
                cutoff_hz.is_finite() && (20.0..=20_000.0).contains(&cutoff_hz)
            }
            Self::Drive { amount, mix } => {
                amount.is_finite() && (1.0..=16.0).contains(&amount) && unit(mix)
            }
            Self::Delay {
                time_ms,
                feedback,
                mix,
            } => {
                time_ms.is_finite()
                    && (1.0..=1_000.0).contains(&time_ms)
                    && feedback.is_finite()
                    && (0.0..=0.75).contains(&feedback)
                    && unit(mix)
            }
            Self::ParametricEq {
                frequency_hz,
                q,
                gain_db,
            } => {
                range(frequency_hz, 20.0, 20_000.0)
                    && range(q, 0.1, 18.0)
                    && range(gain_db, -24.0, 24.0)
            }
            Self::Compressor {
                threshold_db,
                ratio,
                attack_ms,
                release_ms,
                makeup_db,
                lookahead_ms,
                mix,
            } => {
                range(threshold_db, -60.0, 0.0)
                    && range(ratio, 1.0, 20.0)
                    && range(attack_ms, 0.1, 100.0)
                    && range(release_ms, 10.0, 2_000.0)
                    && range(makeup_db, 0.0, 24.0)
                    && range(lookahead_ms, 0.0, 20.0)
                    && unit(mix)
            }
            Self::Reverb {
                room_size,
                damping,
                mix,
            } => unit(room_size) && unit(damping) && unit(mix),
        };
        if valid {
            Ok(())
        } else {
            Err("Paramètres d'effet non finis ou hors limites")
        }
    }
    /// Exact parameter identity for control-prepared state compatibility.
    pub fn key_words(self) -> [u32; 1 + 4 * EQ_BANDS] {
        let mut words = [0; 1 + 4 * EQ_BANDS];
        let classic = match self {
            Self::MultiEq { bands } => {
                words[0] = 11;
                for (band, slot) in bands.into_iter().zip(words[1..].as_chunks_mut::<4>().0) {
                    if let Some(b) = band {
                        slot.copy_from_slice(&[
                            1 + b.shape as u32 + (u32::from(b.enabled) << 8),
                            b.frequency_hz.to_bits(),
                            b.q.to_bits(),
                            b.gain_db.to_bits(),
                        ]);
                    }
                }
                return words;
            }
            Self::Reverb2(p) => {
                words[0] = 10;
                words[1..16].copy_from_slice(
                    &[
                        p.decay_s,
                        p.room_size,
                        p.predelay_ms,
                        p.diffusion,
                        p.damping,
                        p.width,
                        p.low_cut_hz,
                        p.high_cut_hz,
                        p.bass_ratio,
                        p.crossover_hz,
                        p.mod_depth,
                        p.mod_rate_hz,
                        p.early,
                        p.late,
                        p.mix,
                    ]
                    .map(f32::to_bits),
                );
                return words;
            }
            Self::Chorus {
                rate_hz,
                depth,
                width,
                mix,
            } => [
                6,
                rate_hz.to_bits(),
                depth.to_bits(),
                width.to_bits(),
                mix.to_bits(),
                0,
                0,
                0,
            ],
            Self::Phaser {
                rate_hz,
                depth,
                feedback,
                mix,
            } => [
                7,
                rate_hz.to_bits(),
                depth.to_bits(),
                feedback.to_bits(),
                mix.to_bits(),
                0,
                0,
                0,
            ],
            Self::PingPong {
                time_ms,
                feedback,
                damping,
                spread,
                mix,
            } => [
                8,
                time_ms.to_bits(),
                feedback.to_bits(),
                damping.to_bits(),
                spread.to_bits(),
                mix.to_bits(),
                0,
                0,
            ],
            Self::Space {
                room_size,
                damping,
                predelay_ms,
                width,
                low_cut_hz,
                mix,
            } => [
                9,
                room_size.to_bits(),
                damping.to_bits(),
                predelay_ms.to_bits(),
                width.to_bits(),
                low_cut_hz.to_bits(),
                mix.to_bits(),
                0,
            ],
            Self::LowPass { cutoff_hz } => [0, cutoff_hz.to_bits(), 0, 0, 0, 0, 0, 0],
            Self::Drive { amount, mix } => [1, amount.to_bits(), mix.to_bits(), 0, 0, 0, 0, 0],
            Self::Delay {
                time_ms,
                feedback,
                mix,
            } => [
                2,
                time_ms.to_bits(),
                feedback.to_bits(),
                mix.to_bits(),
                0,
                0,
                0,
                0,
            ],
            Self::ParametricEq {
                frequency_hz,
                q,
                gain_db,
            } => [
                3,
                frequency_hz.to_bits(),
                q.to_bits(),
                gain_db.to_bits(),
                0,
                0,
                0,
                0,
            ],
            Self::Compressor {
                threshold_db,
                ratio,
                attack_ms,
                release_ms,
                makeup_db,
                lookahead_ms,
                mix,
            } => [
                4,
                threshold_db.to_bits(),
                ratio.to_bits(),
                attack_ms.to_bits(),
                release_ms.to_bits(),
                makeup_db.to_bits(),
                lookahead_ms.to_bits(),
                mix.to_bits(),
            ],
            Self::Reverb {
                room_size,
                damping,
                mix,
            } => [
                5,
                room_size.to_bits(),
                damping.to_bits(),
                mix.to_bits(),
                0,
                0,
                0,
                0,
            ],
        };
        words[..8].copy_from_slice(&classic);
        words
    }
    /// Algorithmic delay, not tail duration or hardware latency. Control only.
    pub fn latency_frames(self, rate: u32) -> u32 {
        match self {
            Self::Compressor { lookahead_ms, .. } => {
                (f64::from(lookahead_ms) * f64::from(rate) / 1_000.0).round() as u32
            }
            _ => 0,
        }
    }
}
