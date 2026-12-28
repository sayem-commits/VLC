//! Equalizer presets and band definitions.
//!
//! The equalizer model mirrors VLC's 10-band graphic equalizer with standard
//! center frequencies. Presets are pure data so they can be tested and
//! serialized without any backend.

/// A single equalizer band: a center frequency and a gain in decibels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EqualizerBand {
    pub frequency_hz: f32,
    pub gain_db: f32,
}

/// A named equalizer preset made up of 10 bands.
#[derive(Debug, Clone, PartialEq)]
pub struct EqualizerPreset {
    pub name: String,
    pub bands: Vec<EqualizerBand>,
}

/// The standard 10 center frequencies used by VLC's graphic equalizer (Hz).
pub const BAND_FREQUENCIES: [f32; 10] = [
    31.0, 62.0, 125.0, 250.0, 500.0, 1000.0, 2000.0, 4000.0, 8000.0, 16000.0,
];

impl EqualizerPreset {
    /// Build a preset from 10 gain values (dB), one per [`BAND_FREQUENCIES`]
    /// entry. Values outside `[-20.0, 20.0]` are clamped.
    pub fn from_gains(name: impl Into<String>, gains: [f32; 10]) -> Self {
        let bands = BAND_FREQUENCIES
            .iter()
            .zip(gains.iter())
            .map(|(f, g)| EqualizerBand {
                frequency_hz: *f,
                gain_db: g.clamp(-20.0, 20.0),
            })
            .collect();
        Self {
            name: name.into(),
            bands,
        }
    }

    /// A perfectly flat preset (all gains 0 dB).
    pub fn flat() -> Self {
        Self::from_gains("Flat", [0.0; 10])
    }

    /// The gain for a given band index, if present.
    pub fn gain_at(&self, index: usize) -> f32 {
        self.bands.get(index).map(|b| b.gain_db).unwrap_or(0.0)
    }

    /// All built-in presets, starting with `Flat`.
    pub fn all() -> Vec<EqualizerPreset> {
        vec![
            Self::flat(),
            Self::from_gains(
                "Rock",
                [-1.0, 2.0, 4.0, 5.0, 3.0, -1.0, -2.0, -2.0, 0.0, 1.0],
            ),
            Self::from_gains(
                "Pop",
                [-1.0, 1.0, 3.0, 4.0, 2.0, 0.0, -1.0, -1.0, 0.0, 1.0],
            ),
            Self::from_gains(
                "Jazz",
                [3.0, 2.0, 1.0, 2.0, -1.0, -1.0, 0.0, 1.0, 2.0, 3.0],
            ),
            Self::from_gains(
                "Classical",
                [4.0, 3.0, 2.0, 1.0, -1.0, -1.0, 0.0, 2.0, 3.0, 4.0],
            ),
            Self::from_gains(
                "Bass",
                [7.0, 6.0, 5.0, 3.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0],
            ),
            Self::from_gains(
                "Treble",
                [0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 3.0, 5.0, 6.0, 7.0],
            ),
            Self::from_gains(
                "Vocal",
                [-2.0, -1.0, 1.0, 3.0, 4.0, 4.0, 3.0, 1.0, 0.0, -1.0],
            ),
            Self::from_gains(
                "Electronic",
                [4.0, 3.0, 1.0, 0.0, -1.0, 1.0, 2.0, 3.0, 4.0, 5.0],
            ),
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flat_is_zero() {
        let flat = EqualizerPreset::flat();
        assert_eq!(flat.bands.len(), 10);
        for b in &flat.bands {
            assert_eq!(b.gain_db, 0.0);
        }
    }

    #[test]
    fn gains_are_clamped() {
        let p = EqualizerPreset::from_gains("Loud", [100.0; 10]);
        for b in &p.bands {
            assert_eq!(b.gain_db, 20.0);
        }
    }

    #[test]
    fn all_presets_have_ten_bands() {
        for p in EqualizerPreset::all() {
            assert_eq!(p.bands.len(), 10, "preset {} has wrong band count", p.name);
        }
    }
}
