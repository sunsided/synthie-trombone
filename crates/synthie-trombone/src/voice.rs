//! [`Trombone`]: the complete voice — glottis, tract, noise and resampling —
//! behind a small, real-time safe API.
//!
//! The `impl Trombone` blocks live in submodules, one per concern:
//!
//! - [`pitch`]: voicing gate, pitch, glide and tract length.
//! - [`articulation`]: tongue, constrictions, velum and phonemes.
//! - [`inspection`]: read-only tract state for display.
//! - [`audio`]: sample generation and output gain.

mod articulation;
mod audio;
mod inspection;
mod pitch;

use crate::INTERNAL_RATE;
use crate::glottis::Glottis;
use crate::noise::{BandPass, Rng, Simplex};
use crate::tract::Tract;
use core::f32::consts::PI;

/// Internal samples per parameter block.
///
/// A `u16`, so that the conversion to `f32` is exact and lossless.
const BLOCK: u16 = 512;
/// Constriction slot used by [`Trombone::articulate`] for the main closure.
pub const SLOT_MAIN: usize = 0;
/// Constriction slot used by [`Trombone::articulate`] for lip rounding.
pub const SLOT_LIPS: usize = 1;

/// One Pink Trombone voice.
///
/// The model runs at a fixed [`INTERNAL_RATE`] (tract at twice that) and is
/// resampled to the output rate, so formants and timing do not depend on the
/// host sample rate. Parameters update every 512 internal samples and are
/// interpolated in between, independent of the host's buffer size.
///
/// No method allocates; [`process`](Self::process) is safe to call from an
/// audio callback.
#[derive(Clone, Debug)]
pub struct Trombone {
    /// Voice source: pitch, tenseness, voicing gate and glottal flow.
    glottis: Glottis,
    /// Oral and nasal waveguide. It runs two steps per internal sample.
    tract: Tract,
    /// Smooth noise for vibrato, wobble and jitter.
    simplex: Simplex,
    /// White noise source for aspiration and frication.
    rng: Rng,
    /// Band-pass filter that shapes white noise into frication noise.
    frication: BandPass,
    /// Position in the current parameter block, from 0 to `BLOCK - 1`.
    block_pos: u16,

    /// Output sample rate in Hz. Always positive and finite.
    sample_rate: f32,
    /// Model sample rate in Hz: [`INTERNAL_RATE`] divided by the tract length.
    internal_rate: f32,
    /// Tract length relative to the native tract, from 0.5 to 1.6.
    tract_length: f32,
    /// Internal samples per output sample: `internal_rate / sample_rate`.
    step: f64,
    /// Resampler position between `prev` and `cur`, in internal samples.
    ///
    /// A value of 1 or more makes [`process`](Self::process) compute new
    /// internal samples first.
    frac: f64,
    /// Previous internal sample, the left point of the interpolation.
    prev: f32,
    /// Current internal sample, the right point of the interpolation.
    cur: f32,

    /// Last input of the DC blocker.
    dc_x: f32,
    /// Last output of the DC blocker.
    dc_y: f32,
    /// Pole of the DC blocker. The cutoff is about 10 Hz.
    dc_r: f32,
    /// Output gain. Never negative.
    gain: f32,
}

impl Trombone {
    /// A voice for the given output sample rate with the default seed.
    ///
    /// # Panics
    ///
    /// Panics if `sample_rate` is not positive and finite.
    #[must_use]
    pub fn new(sample_rate: f32) -> Self {
        Self::with_seed(sample_rate, 0x5EED_7B0E)
    }

    /// A voice with an explicit noise seed. Equal seeds render equal audio.
    ///
    /// # Panics
    ///
    /// Panics if `sample_rate` is not positive and finite.
    #[must_use]
    pub fn with_seed(sample_rate: f32, seed: u32) -> Self {
        assert!(
            sample_rate.is_finite() && sample_rate > 0.0,
            "sample_rate must be positive"
        );
        let mut rng = Rng::new(seed);
        let simplex = Simplex::new(&mut rng);
        Self {
            glottis: Glottis::new(),
            tract: Tract::new(),
            simplex,
            rng,
            frication: BandPass::new(1000.0, 0.5, INTERNAL_RATE),
            block_pos: 0,
            sample_rate,
            internal_rate: INTERNAL_RATE,
            tract_length: 1.0,
            step: f64::from(INTERNAL_RATE) / f64::from(sample_rate),
            frac: 1.0,
            prev: 0.0,
            cur: 0.0,
            dc_x: 0.0,
            dc_y: 0.0,
            dc_r: 1.0 - 2.0 * PI * 10.0 / sample_rate,
            gain: 1.0,
        }
    }

    /// Output sample rate.
    #[must_use]
    pub fn sample_rate(&self) -> f32 {
        self.sample_rate
    }

    /// Silence all sound immediately; articulation and settings are kept.
    pub fn reset(&mut self) {
        self.glottis.reset();
        self.tract.reset_waves();
        self.frication.reset();
        self.block_pos = 0;
        self.frac = 1.0;
        self.prev = 0.0;
        self.cur = 0.0;
        self.dc_x = 0.0;
        self.dc_y = 0.0;
    }
}

#[cfg(test)]
mod tests {
    extern crate std;
    use crate::lpc;

    use super::*;
    use crate::phoneme::Phoneme;
    use crate::tract::Constriction;
    use std::vec;
    use std::vec::Vec;

    /// Renders `seconds` of audio from `t` into a new buffer.
    fn render(t: &mut Trombone, seconds: f32) -> Vec<f32> {
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "The tests use short, positive durations. The sample count fits in usize."
        )]
        let mut buf = vec![0.0; (seconds * t.sample_rate()) as usize];
        t.render(&mut buf);
        buf
    }

    /// Returns the root mean square of `x`.
    fn rms(x: &[f32]) -> f32 {
        #[expect(
            clippy::cast_precision_loss,
            reason = "Test buffers have fewer than 2^24 samples. The length is exact in f32."
        )]
        let n = x.len() as f32;
        (x.iter().map(|v| v * v).sum::<f32>() / n).sqrt()
    }

    #[test]
    fn silent_until_voiced() {
        let mut t = Trombone::new(48_000.0);
        assert!(render(&mut t, 0.5).iter().all(|s| s.abs() < 1e-3));
    }

    #[test]
    fn voiced_output_is_audible_and_bounded() {
        for sr in [8_000.0, 22_050.0, 44_100.0, 48_000.0, 96_000.0, 192_000.0] {
            let mut t = Trombone::new(sr);
            t.note_on();
            let out = render(&mut t, 1.0);
            assert!(out.iter().all(|s| s.is_finite() && s.abs() < 1.5), "{sr}");
            assert!(rms(&out[out.len() / 2..]) > 0.02, "{sr}: too quiet");
        }
    }

    #[test]
    fn fades_out_after_note_off() {
        let mut t = Trombone::new(48_000.0);
        t.note_on();
        render(&mut t, 0.5);
        t.note_off();
        render(&mut t, 0.5);
        assert!(rms(&render(&mut t, 0.1)) < 1e-3);
    }

    #[test]
    fn same_seed_same_audio() {
        let mut a = Trombone::with_seed(44_100.0, 42);
        let mut b = Trombone::with_seed(44_100.0, 42);
        a.note_on();
        b.note_on();
        assert_eq!(render(&mut a, 0.3), render(&mut b, 0.3));
    }

    #[test]
    fn unvoiced_fricative_hisses() {
        let mut t = Trombone::new(48_000.0);
        t.articulate_phoneme(Phoneme::S);
        let out = render(&mut t, 0.5);
        assert!(rms(&out[out.len() / 2..]) > 0.003, "{}", rms(&out));
    }

    #[test]
    fn releasing_a_closure_makes_a_burst() {
        let mut t = Trombone::new(48_000.0);
        t.set_constriction(SLOT_MAIN, Some(Constriction::new(41.0, 0.0)));
        render(&mut t, 0.5);
        let before = rms(&render(&mut t, 0.05));
        t.set_constriction(SLOT_MAIN, None);
        let after = render(&mut t, 0.2);
        let peak = after.iter().fold(0.0f32, |m, s| m.max(s.abs()));
        assert!(
            peak > 10.0 * before.max(1e-4),
            "peak {peak}, before {before}"
        );
    }

    #[test]
    fn velum_opens_and_closes() {
        let mut t = Trombone::new(48_000.0);
        t.set_velum(1.0);
        render(&mut t, 0.5);
        assert!(t.velum() > 0.95);
        t.set_velum(0.0);
        render(&mut t, 0.5);
        assert!(t.velum() < 0.05);
    }

    #[test]
    fn rejects_garbage_parameters() {
        let mut t = Trombone::new(48_000.0);
        t.set_frequency(f32::NAN);
        t.set_tongue(f32::INFINITY, 2.0);
        t.set_constriction(0, Some(Constriction::new(f32::NAN, f32::NAN)));
        t.set_constriction(99, Some(Constriction::new(20.0, 0.0)));
        t.set_tenseness(f32::NAN);
        t.note_on();
        assert!(render(&mut t, 0.3).iter().all(|s| s.is_finite()));
    }

    /// F1 and F2 of a sustained phoneme, by LPC.
    fn formants(p: Phoneme, tract_length: f32) -> (f32, f32) {
        let sr = 16_000.0;
        let mut t = Trombone::new(sr);
        t.set_tract_length(tract_length);
        t.set_frequency(100.0);
        t.set_vibrato(0.0, 0.0);
        t.articulate_phoneme(p);
        t.note_on();
        render(&mut t, 0.6);
        let f = lpc::formants(&render(&mut t, 0.4), sr, 5000.0);
        (f[0], f[1])
    }

    /// F1 and F2 of a sustained vowel with the native tract length.
    fn vowel(p: Phoneme) -> (f32, f32) {
        formants(p, 1.0)
    }

    #[test]
    fn oh_is_a_proper_o() {
        // Hillenbrand et al. (1995), men: /o/ at 497/910 Hz.
        let (f1, f2) = formants(Phoneme::Ow, 1.0);
        assert!((440.0..560.0).contains(&f1), "F1 {f1}");
        assert!((820.0..1000.0).contains(&f2), "F2 {f2}");
        // Closer and more rounded than "aw".
        let (a1, _) = formants(Phoneme::Ao, 1.0);
        assert!(f1 < a1 - 40.0, "oh {f1} vs aw {a1}");
    }

    #[test]
    fn shorter_tract_raises_formants() {
        let (m1, m2) = formants(Phoneme::Aa, 1.0);
        let (c1, c2) = formants(Phoneme::Aa, 0.7);
        // Formants scale with 1 / length: about +43 % for 0.7.
        assert!(
            c1 > m1 * 1.3 && c2 > m2 * 1.3,
            "native {m1}/{m2}, short {c1}/{c2}"
        );
    }

    #[test]
    fn tract_length_one_is_the_default() {
        let mut a = Trombone::with_seed(44_100.0, 3);
        let mut b = Trombone::with_seed(44_100.0, 3);
        b.set_tract_length(0.8);
        b.set_tract_length(1.0);
        a.note_on();
        b.note_on();
        assert_eq!(render(&mut a, 0.2), render(&mut b, 0.2));
    }

    #[test]
    fn vowels_have_the_right_formant_layout() {
        let (i1, i2) = vowel(Phoneme::Iy);
        let (a1, a2) = vowel(Phoneme::Aa);
        let (u1, u2) = vowel(Phoneme::Uw);
        std::println!("IY {i1}/{i2}  AA {a1}/{a2}  UW {u1}/{u2}");
        // The vowel triangle: /a/ is open (high F1), /i/ front (high F2),
        // /u/ close and back (low F1, low F2).
        assert!(a1 > i1 && a1 > u1, "F1: AA {a1} IY {i1} UW {u1}");
        assert!(i2 > a2 && i2 > u2, "F2: IY {i2} AA {a2} UW {u2}");
    }
}
