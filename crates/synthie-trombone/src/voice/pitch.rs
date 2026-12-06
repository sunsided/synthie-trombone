//! Voicing gate, pitch, glide and other glottis settings of [`Trombone`].

use super::Trombone;
use crate::glottis::{DEFAULT_ATTACK, DEFAULT_RELEASE};
use crate::math::midi_to_hz;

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
