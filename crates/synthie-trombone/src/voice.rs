//! [`Trombone`]: the complete voice — glottis, tract, noise and resampling —
//! behind a small, real-time safe API.
//!
//! The `impl Trombone` blocks live in submodules, one per concern:
//!
//! - [`pitch`]: voicing gate, pitch and glide.
//! - [`shape`]: tract length, larynx height and lip protrusion.
//! - [`articulation`]: tongue, constrictions, velum and phonemes.
//! - [`inspection`]: read-only tract state for display.
//! - [`audio`]: sample generation and output gain.

mod articulation;
mod audio;
mod inspection;
mod pitch;
mod shape;

use crate::glottis::Glottis;
use crate::math::exp;
use crate::noise::{BandPass, Rng, Simplex};
use crate::tract::Tract;
use crate::{INTERNAL_RATE, MIN_SAMPLE_RATE};
use core::f32::consts::PI;
use shape::Shape;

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
    /// State of [`Self::rng`] when the voice was made.
    ///
    /// [`Trombone::reset`] starts the noise again from this state.
    rng_start: Rng,
    /// Band-pass filter that shapes white noise into frication noise.
    frication: BandPass,
    /// Position in the current parameter block, from 0 to `BLOCK - 1`.
    block_pos: u16,

    /// Output sample rate in Hz. Finite and at least [`MIN_SAMPLE_RATE`].
    sample_rate: f32,
    /// Model sample rate in Hz: [`INTERNAL_RATE`] divided by the physical
    /// tract length (length times the larynx and lip stretch).
    internal_rate: f32,
    /// Current tract size. It glides to [`Self::shape_target`] per block.
    shape: Shape,
    /// Tract size the setters asked for.
    shape_target: Shape,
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
    /// Pole of the DC blocker, from 0 to 1. The cutoff is about 10 Hz.
    dc_r: f32,
    /// Output gain. Never negative.
    gain: f32,
}

impl Trombone {
    /// A voice for the given output sample rate with the default seed.
    ///
    /// # Panics
    ///
    /// Panics if `sample_rate` is not finite or is less than
    /// [`MIN_SAMPLE_RATE`].
    #[must_use]
    pub fn new(sample_rate: f32) -> Self {
        Self::with_seed(sample_rate, 0x5EED_7B0E)
    }

    /// A voice with an explicit noise seed. Equal seeds render equal audio.
    ///
    /// # Panics
    ///
    /// Panics if `sample_rate` is not finite or is less than
    /// [`MIN_SAMPLE_RATE`].
    #[must_use]
    pub fn with_seed(sample_rate: f32, seed: u32) -> Self {
        assert!(
            sample_rate.is_finite() && sample_rate >= MIN_SAMPLE_RATE,
            "sample_rate must be finite and at least MIN_SAMPLE_RATE"
        );
        let mut rng = Rng::new(seed);
        let simplex = Simplex::new(&mut rng);
        Self {
            glottis: Glottis::new(),
            tract: Tract::new(),
            simplex,
            rng_start: rng.clone(),
            rng,
            frication: BandPass::new(1000.0, 0.5, INTERNAL_RATE),
            block_pos: 0,
            sample_rate,
            internal_rate: INTERNAL_RATE,
            shape: Shape::NATIVE,
            shape_target: Shape::NATIVE,
            step: f64::from(INTERNAL_RATE) / f64::from(sample_rate),
            frac: 1.0,
            prev: 0.0,
            cur: 0.0,
            dc_x: 0.0,
            dc_y: 0.0,
            // exp() keeps the pole in 0..1 at every rate. 1 - x is unstable below 31.4 Hz.
            dc_r: exp(-2.0 * PI * 10.0 / sample_rate),
            gain: 1.0,
        }
    }

    /// Output sample rate.
    #[must_use]
    pub fn sample_rate(&self) -> f32 {
        self.sample_rate
    }

    /// Silence all sound now and restart the noise from the seed.
    ///
    /// Articulation and settings stay; a gliding tract size jumps to its
    /// target. A held note or fricative thus starts
    /// again from silence, and equal input after a reset gives equal audio.
    pub fn reset(&mut self) {
        self.snap_shape();
        self.glottis.reset();
        self.tract.reset_waves();
        self.tract.silence_turbulence();
        self.rng = self.rng_start.clone();
        self.frication.reset();
        self.block_pos = 0;
        self.frac = 1.0;
        self.prev = 0.0;
        self.cur = 0.0;
        self.dc_x = 0.0;
        self.dc_y = 0.0;
    }

    /// Like [`reset`](Self::reset), and also move the tract to its rest
    /// shape at once: default tongue, no constrictions, velum closed.
    ///
    /// After this call, the voice sounds like a new voice with the same
    /// settings. Baked sentences use it, so that equal text gives equal audio.
    #[cfg(feature = "alloc")]
    pub(crate) fn reset_to_rest(&mut self) {
        self.reset();
        self.tract.reset_to_rest();
    }
}

#[cfg(test)]
mod tests {
    extern crate std;

    use super::*;
    use crate::phoneme::{Articulation, Phoneme};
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
    fn neutral_larynx_and_lips_are_the_default() {
        let mut a = Trombone::with_seed(44_100.0, 3);
        let mut b = Trombone::with_seed(44_100.0, 3);
        b.set_larynx(0.7);
        b.set_lips(0.4);
        b.set_larynx(0.0);
        b.set_lips(0.0);
        a.note_on();
        b.note_on();
        assert_eq!(render(&mut a, 0.2), render(&mut b, 0.2));
    }

    #[test]
    fn reset_lands_on_the_target_size() {
        let mut a = Trombone::with_seed(44_100.0, 3);
        a.set_tract_length(0.7);
        a.set_larynx(-0.5);
        a.reset();
        let mut b = a.clone();
        b.reset();
        assert_eq!(render(&mut a, 0.2), render(&mut b, 0.2));
    }

    /// Largest step between two neighbouring samples of `x`.
    fn max_step(x: &[f32]) -> f32 {
        x.windows(2).fold(0.0, |m, w| m.max((w[1] - w[0]).abs()))
    }

    /// A singing voice past its onset, and the largest sample step of a
    /// steady note, as the click reference.
    fn singing() -> (Trombone, f32) {
        let mut t = Trombone::new(48_000.0);
        t.set_vibrato(0.0, 0.0);
        t.articulate_phoneme(Phoneme::Aa);
        t.note_on();
        render(&mut t, 0.5);
        let steady = max_step(&render(&mut t, 0.5));
        (t, steady)
    }

    #[test]
    fn sweeping_the_size_does_not_click() {
        let (mut t, steady) = singing();
        let mut worst = 0.0f32;
        for k in 0..=100u8 {
            let x = f32::from(k) / 100.0;
            t.set_tract_length(0.5 + 1.1 * x);
            t.set_larynx(2.0 * x - 1.0);
            t.set_lips(1.0 - x);
            worst = worst.max(max_step(&render(&mut t, 0.01)));
        }
        assert!(worst < 2.0 * steady, "steady {steady}, sweep {worst}");
    }

    #[test]
    fn jumping_the_size_does_not_click() {
        let (mut t, steady) = singing();
        let mut worst = 0.0f32;
        for (length, larynx, lips) in [(1.6, 1.0, 1.0), (0.5, -1.0, 0.0), (1.0, 0.0, 0.5)] {
            t.set_tract_length(length);
            t.set_larynx(larynx);
            t.set_lips(lips);
            worst = worst.max(max_step(&render(&mut t, 0.2)));
        }
        assert!(worst < 2.0 * steady, "steady {steady}, jumps {worst}");
    }

    /// Tract sizes for the timing tests: `(length, larynx, lips)`. The
    /// shortest and the longest tract, with the native one as reference.
    const SIZES: [(f32, f32, f32); 4] = [
        (1.0, 0.0, 0.0),
        (0.5, -1.0, 0.0),
        (1.6, 0.0, 0.0),
        (1.6, 1.0, 1.0),
    ];

    /// A voice with the tract size `(length, larynx, lips)` that sings the
    /// schwa at 110 Hz, with vibrato and jitter off.
    fn sized_voice((length, larynx, lips): (f32, f32, f32)) -> Trombone {
        let mut t = Trombone::new(48_000.0);
        t.set_tract_length(length);
        t.set_larynx(larynx);
        t.set_lips(lips);
        t.set_frequency(110.0);
        t.set_vibrato(0.0, 0.0);
        t.set_jitter(0.0);
        t.articulate_phoneme(Phoneme::Ax);
        t.reset();
        t
    }

    /// Fundamental frequency of `signal` in Hz, by autocorrelation between
    /// 60 and 200 Hz, refined with a parabola through the peak.
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        clippy::cast_precision_loss,
        reason = "lags and lengths are small positive counts, exact in f32"
    )]
    fn f0(signal: &[f32], sr: f32) -> f32 {
        let corr = |lag: usize| {
            let len = signal.len() - lag;
            let sum: f32 = signal[..len]
                .iter()
                .zip(&signal[lag..])
                .map(|(p, q)| p * q)
                .sum();
            sum / len as f32
        };
        let (shortest, longest) = ((sr / 200.0) as usize, (sr / 60.0) as usize);
        let best = (shortest..=longest)
            .max_by(|&p, &q| corr(p).total_cmp(&corr(q)))
            .expect("non-empty lag range");

        let (before, peak, after) = (corr(best - 1), corr(best), corr(best + 1));
        // At a strict maximum the curvature is negative. A flat or
        // non-finite peak gives no refinement.
        let curvature = before - 2.0 * peak + after;
        let shift = if curvature < 0.0 {
            0.5 * (before - after) / curvature
        } else {
            0.0
        };
        sr / (best as f32 + shift)
    }

    /// Samples `f` of a 48 kHz voice once per millisecond, `ms` times.
    fn track(t: &mut Trombone, ms: usize, f: impl Fn(&Trombone) -> f32) -> Vec<f32> {
        let mut buf = vec![0.0; 48];
        (0..ms)
            .map(|_| {
                t.render(&mut buf);
                f(t)
            })
            .collect()
    }

    #[test]
    fn f0_does_not_depend_on_tract_size() {
        let measure = |size| {
            let mut t = sized_voice(size);
            t.note_on();
            render(&mut t, 0.5);
            f0(&render(&mut t, 0.5), 48_000.0)
        };
        let native = measure(SIZES[0]);
        for size in SIZES {
            let f = measure(size);
            std::println!("{size:?}: F0 {f:.3} Hz, native {native:.3} Hz");
            // The estimator's own bias is about 0.1 Hz; the tract must not add to it.
            assert!((f - 110.0).abs() < 0.5, "{size:?}: F0 {f}");
            assert!(
                (f - native).abs() < 0.05,
                "{size:?}: F0 {f}, native {native}"
            );
        }
    }

    #[test]
    fn vibrato_and_jitter_do_not_depend_on_tract_size() {
        let reference = |size| {
            let mut t = sized_voice(size);
            t.set_vibrato(0.02, 5.0);
            // The natural amount (the default); 0 is steady, 2 and more shaky.
            t.set_jitter(1.0);
            t.note_on();
            render(&mut t, 0.5);
            track(&mut t, 2000, Trombone::frequency)
        };
        let native = reference(SIZES[0]);
        for size in &SIZES[1..] {
            let other = reference(*size);
            // Block boundaries differ with the tract rate (10.7 to 19 ms),
            // so the pitch tracks agree to the step of one block.
            let worst = native
                .iter()
                .zip(&other)
                .fold(0.0f32, |m, (a, b)| m.max((a - b).abs()));
            std::println!("{size:?}: pitch track differs by up to {worst:.3} Hz");
            assert!(worst < 2.0, "{size:?}: pitch differs by up to {worst} Hz");
        }
    }

    #[test]
    fn voicing_onset_does_not_depend_on_tract_size() {
        let onset = |size| {
            let mut t = sized_voice(size);
            t.note_on();
            let intensity = track(&mut t, 1000, Trombone::intensity);
            intensity
                .iter()
                .position(|&i| i >= 0.99)
                .expect("voice reaches full intensity")
        };
        let native = onset(SIZES[0]);
        for size in &SIZES[1..] {
            let ms = onset(*size);
            std::println!("{size:?}: onset {ms} ms, native {native} ms");
            // One block of the slowest tract is about 19 ms.
            assert!(
                native.abs_diff(ms) <= 20,
                "{size:?}: onset {ms} ms, native {native} ms"
            );
        }
    }

    #[test]
    #[should_panic(expected = "MIN_SAMPLE_RATE")]
    fn rejects_a_sample_rate_below_the_minimum() {
        let _ = Trombone::new(20.0);
    }

    #[test]
    fn lowest_sample_rate_is_stable() {
        let mut t = Trombone::new(MIN_SAMPLE_RATE);
        t.note_on();
        let out = render(&mut t, 3.0);
        assert!(out.iter().all(|s| s.is_finite() && s.abs() < 1.5));
    }

    #[test]
    fn articulate_ignores_a_nan_velum() {
        let mut t = Trombone::new(48_000.0);
        t.articulate(&Articulation {
            velum: f32::NAN,
            ..Phoneme::Aa.articulation()
        });
        t.note_on();
        assert!(render(&mut t, 2.0).iter().all(|s| s.is_finite()));
        assert!(
            t.nose_diameters().iter().all(|d| *d >= 0.0),
            "{:?}",
            t.nose_diameters()
        );
    }

    #[test]
    fn reset_silences_a_held_fricative() {
        let mut t = Trombone::new(48_000.0);
        t.articulate_phoneme(Phoneme::S);
        let before = rms(&render(&mut t, 0.5)[12_000..]);
        t.reset();
        let after = rms(&render(&mut t, 0.005));
        assert!(after < 0.2 * before, "before {before}, after {after}");
    }

    #[test]
    fn reset_repeats_the_noise() {
        let mut t = Trombone::new(48_000.0);
        t.articulate_phoneme(Phoneme::S);
        t.note_on();
        render(&mut t, 0.3);
        t.reset();
        let a = render(&mut t, 0.2);
        t.reset();
        let b = render(&mut t, 0.2);
        assert_eq!(a, b);
    }

    #[test]
    fn zero_glide_still_moves_the_pitch() {
        let mut t = Trombone::new(48_000.0);
        t.set_vibrato(0.0, 0.0);
        t.set_jitter(0.0);
        t.set_frequency(100.0);
        t.note_on();
        render(&mut t, 0.3);
        t.set_glide(0.0);
        t.set_frequency(200.0);
        render(&mut t, 0.5);
        assert!(t.frequency() > 101.0, "{}", t.frequency());
    }

    /// Formant tests. The LPC helper needs `std`.
    #[cfg(feature = "std")]
    mod formant_layout {
        use super::*;
        use crate::lpc;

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

        /// F1 and F2 of a sustained phoneme with larynx height and lip
        /// protrusion at the native tract length.
        fn warped(p: Phoneme, larynx: f32, lips: f32) -> (f32, f32) {
            let sr = 16_000.0;
            let mut t = Trombone::new(sr);
            t.set_larynx(larynx);
            t.set_lips(lips);
            t.set_frequency(100.0);
            t.set_vibrato(0.0, 0.0);
            t.articulate_phoneme(p);
            t.note_on();
            render(&mut t, 0.6);
            let f = lpc::formants(&render(&mut t, 0.4), sr, 5000.0);
            (f[0], f[1])
        }

        #[test]
        fn lower_larynx_lowers_f1_and_f2() {
            let (n1, n2) = warped(Phoneme::Ax, 0.0, 0.0);
            let (l1, l2) = warped(Phoneme::Ax, 1.0, 0.0);
            let (r1, r2) = warped(Phoneme::Ax, -1.0, 0.0);
            std::println!("raised {r1}/{r2}  neutral {n1}/{n2}  lowered {l1}/{l2}");
            assert!(l1 < n1 && l2 < n2, "neutral {n1}/{n2}, lowered {l1}/{l2}");
            assert!(r1 > n1 && r2 > n2, "neutral {n1}/{n2}, raised {r1}/{r2}");
        }

        #[test]
        fn protruded_lips_lower_f2_of_oo() {
            let (_, n2) = warped(Phoneme::Uw, 0.0, 0.0);
            let (_, p2) = warped(Phoneme::Uw, 0.0, 1.0);
            std::println!("UW F2 neutral {n2}, protruded {p2}");
            assert!(p2 < n2, "neutral {n2}, protruded {p2}");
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
}
