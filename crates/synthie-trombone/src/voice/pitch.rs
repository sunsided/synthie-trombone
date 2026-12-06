//! Voicing gate, pitch, glide and other glottis settings of [`Trombone`].

use super::Trombone;
use crate::INTERNAL_RATE;
use crate::glottis::{DEFAULT_ATTACK, DEFAULT_RELEASE};
use crate::math::midi_to_hz;
use crate::noise::BandPass;

/// Slowest glide speed that [`Trombone::set_glide`] accepts.
///
/// At this speed, a pitch change of one octave takes about 7 seconds.
const MIN_GLIDE: f32 = 1e-3;

impl Trombone {
    /// Start phonating (the original's "touching the voicebox").
    pub fn note_on(&mut self) {
        self.glottis.voiced = true;
    }

    /// Stop phonating; the voice fades out.
    pub fn note_off(&mut self) {
        self.glottis.voiced = false;
    }

    /// Start phonating at a MIDI note.
    pub fn note_on_midi(&mut self, note: f32) {
        self.set_note(note);
        self.note_on();
    }

    /// Set the voicing gate directly.
    pub fn set_voiced(&mut self, voiced: bool) {
        self.glottis.voiced = voiced;
    }

    /// Whether the voicing gate is on.
    #[must_use]
    pub fn is_voiced(&self) -> bool {
        self.glottis.voiced
    }

    /// Phonate continuously, ignoring the gate, like the original web toy.
    pub fn set_always_voice(&mut self, on: bool) {
        self.glottis.always_voice = on;
    }

    /// Target pitch in Hz (clamped to 20‥2000).
    pub fn set_frequency(&mut self, hz: f32) {
        if hz.is_finite() {
            self.glottis.target_frequency = hz.clamp(20.0, 2000.0);
        }
    }

    /// Target pitch as a (fractional) MIDI note.
    pub fn set_note(&mut self, note: f32) {
        self.set_frequency(midi_to_hz(note));
    }

    /// Target pitch in Hz.
    #[must_use]
    pub fn target_frequency(&self) -> f32 {
        self.glottis.target_frequency
    }

    /// Current pitch in Hz, after glide, vibrato and jitter.
    #[must_use]
    pub fn frequency(&self) -> f32 {
        self.glottis.frequency()
    }

    /// Glottal tenseness, `0` (breathy whisper) to `1` (pressed).
    pub fn set_tenseness(&mut self, tenseness: f32) {
        if tenseness.is_finite() {
            self.glottis.target_tenseness = tenseness.clamp(0.0, 1.0);
        }
    }

    /// Glottal tenseness.
    #[must_use]
    pub fn tenseness(&self) -> f32 {
        self.glottis.target_tenseness
    }

    /// Vibrato depth (relative pitch, default `0.005`) and rate in Hz.
    pub fn set_vibrato(&mut self, amount: f32, hz: f32) {
        if amount.is_finite() && hz.is_finite() {
            self.glottis.vibrato_amount = amount.clamp(0.0, 0.5);
            self.glottis.vibrato_frequency = hz.clamp(0.0, 30.0);
        }
    }

    /// The original's large, slow pitch wobble.
    pub fn set_wobble(&mut self, on: bool) {
        self.glottis.wobble = on;
    }

    /// Glide speed: relative pitch change per 10.7 ms block (default `0.1`).
    /// Larger is faster; `f32::INFINITY` jumps.
    ///
    /// Values less than [`MIN_GLIDE`] become [`MIN_GLIDE`]. A speed of 0
    /// would freeze the pitch while the voice sounds. NaN has no effect.
    pub fn set_glide(&mut self, speed: f32) {
        if !speed.is_nan() {
            self.glottis.glide = speed.max(MIN_GLIDE);
        }
    }

    /// Voicing onset and offset rates, in intensity per second. Defaults are
    /// the original's slow, singing-like rates; speech wants about `30`.
    pub fn set_voicing_rates(&mut self, attack: f32, release: f32) {
        if attack.is_finite() && release.is_finite() {
            self.glottis.attack = attack.max(0.1);
            self.glottis.release = release.max(0.1);
        }
    }

    /// Restore the original's voicing rates.
    pub fn reset_voicing_rates(&mut self) {
        self.glottis.attack = DEFAULT_ATTACK;
        self.glottis.release = DEFAULT_RELEASE;
    }

    /// Vocal tract length relative to the model's native tract (`1.0`,
    /// about 17 cm); `0.7` is a small speaker such as a child. Clamped to
    /// `0.5‥1.6`. Shorter tracts raise all formants. CPU cost scales with
    /// `1 / length`.
    pub fn set_tract_length(&mut self, length: f32) {
        if !length.is_finite() {
            return;
        }
        let length = length.clamp(0.5, 1.6);
        if length.to_bits() == self.tract_length.to_bits() {
            return;
        }
        self.tract_length = length;
        self.internal_rate = INTERNAL_RATE / length;
        self.step = f64::from(self.internal_rate) / f64::from(self.sample_rate);
        self.glottis.set_rate(self.internal_rate);
        self.tract.set_rate(self.internal_rate);
        self.frication = BandPass::new(1000.0, 0.5, self.internal_rate);
    }

    /// Vocal tract length (see [`set_tract_length`](Self::set_tract_length)).
    #[must_use]
    pub fn tract_length(&self) -> f32 {
        self.tract_length
    }

    /// Small random pitch jitter, `1.0` natural (default), `0.0` perfectly
    /// steady (robotic).
    pub fn set_jitter(&mut self, amount: f32) {
        if amount.is_finite() {
            self.glottis.jitter = amount.clamp(0.0, 5.0);
        }
    }

    /// Glottal intensity, `0‥1` (rises while voiced, falls when not).
    #[must_use]
    pub fn intensity(&self) -> f32 {
        self.glottis.intensity
    }
}
