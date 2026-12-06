//! WebAssembly engine for the synthie-trombone web app.
//!
//! One [`Engine`] lives in an AudioWorklet: a [`Trombone`] played like an
//! instrument, a [`Speaker`] for typed text, and synthie's reverb. The main
//! thread drives it with setters and reads the tract shape back through the
//! `fill_*` methods for drawing. MIDI controllers play it too: the page
//! forwards Web MIDI messages to [`Engine::midi`].

#![forbid(unsafe_code)]

mod drawing;
mod playing;
mod speech;
mod voice;

use synthie::audio::fx::Reverb;
use synthie_trombone::midi::MidiPlayer;
use synthie_trombone::speech::Speaker;
use synthie_trombone::{Preset, Trombone, VoiceSettings};
use wasm_bindgen::prelude::*;

/// Constriction slots the speaker leaves alone: one per touch.
const TOUCH_SLOTS: [usize; 2] = [2, 3];

/// The sound engine: one voice, speech, reverb.
#[wasm_bindgen]
pub struct Engine {
    /// The vocal tract and glottis that make every sound.
    voice: Trombone,
    /// Plays typed text on `voice`. It is idle when no text plays.
    speaker: Speaker,
    /// Turns raw MIDI controller messages into changes of `voice`.
    midi: MidiPlayer,
    /// Room reverb after the voice.
    reverb: Reverb,
    /// Wet part of the reverb output, from 0 (dry) to 1.
    reverb_mix: f32,
    /// Current voice settings. [`Engine::settings`] reports them to the page.
    settings: VoiceSettings,
    /// Instrument tenseness to restore after speaking.
    tenseness: f32,
    /// Instrument velum openness from 0 (oral) to 1 (nasal), restored after speaking.
    velum: f32,
    /// Slow pitch wobble on or off, restored after speaking.
    wobble: bool,
    /// Phonate continuously ("keep the voice on"); speech turns it off
    /// while it talks, so it is restored afterwards.
    drone: bool,
    /// `true` from [`Engine::speak`] until `render` sees the speaker stop.
    was_speaking: bool,
    /// ARPAbet symbols of the last utterance, one per segment.
    symbols: Vec<&'static str>,
    /// Durations of the last utterance's segments, in seconds.
    durations: Vec<f32>,
}

#[wasm_bindgen]
impl Engine {
    /// A silent engine at the given sample rate.
    #[wasm_bindgen(constructor)]
    #[must_use]
    pub fn new(sample_rate: f32) -> Engine {
        let settings = Preset::Deep.settings();
        let mut voice = Trombone::new(sample_rate);
        settings.apply(&mut voice);
        let mut reverb = Reverb::new();
        reverb.set_params(0.6, 0.45);
        Engine {
            voice,
            speaker: Speaker::new(),
            midi: MidiPlayer::new(),
            reverb,
            reverb_mix: 0.2,
            tenseness: settings.tenseness,
            settings,
            velum: 0.0,
            wobble: false,
            drone: false,
            was_speaking: false,
            symbols: Vec::new(),
            durations: Vec::new(),
        }
    }

    /// Fill `out` with mono samples.
    pub fn render(&mut self, out: &mut [f32]) {
        for s in out {
            let dry = self.speaker.process(&mut self.voice);
            if self.was_speaking && !self.speaker.is_speaking() {
                self.was_speaking = false;
                self.restore_instrument();
            }
            *s = (self.reverb.process(dry, self.reverb_mix) * 0.9).clamp(-1.0, 1.0);
        }
    }
}

impl Engine {
    /// Gives the voice back to the instrument after speech ends.
    ///
    /// Restores the voicing rates, glide, wobble, tenseness, velum and drone
    /// that the speaker changed. [`Engine::render`] calls it.
    fn restore_instrument(&mut self) {
        let v = &mut self.voice;
        v.reset_voicing_rates();
        v.set_articulation_speed(1.0);
        v.set_glide(0.1);
        v.set_wobble(self.wobble);
        v.set_tenseness(self.tenseness);
        v.set_velum(self.velum);
        v.set_always_voice(self.drone);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn speaks_and_returns_to_the_instrument() {
        let mut e = Engine::new(48_000.0);
        let n = e.speak("Hello there.", 110.0);
        assert!(n > 0 && e.symbols().len() == n);
        let mut buf = vec![0.0; 48_000 * 3];
        e.render(&mut buf);
        assert_eq!(e.speaking_index(), -1);
        assert!(buf.iter().any(|s| s.abs() > 0.01));
        assert!(buf.iter().all(|s| s.is_finite()));
    }

    #[test]
    fn drone_comes_back_after_speaking() {
        let mut e = Engine::new(48_000.0);
        e.set_drone(true);
        let mut buf = vec![0.0; 48_000];
        e.render(&mut buf);
        assert!(e.status()[0] > 0.9, "drone voices before speaking");
        e.speak("Hi.", 110.0);
        let mut long = vec![0.0; 48_000 * 2];
        e.render(&mut long);
        assert_eq!(e.speaking_index(), -1);
        e.render(&mut buf);
        assert!(
            e.status()[0] > 0.9,
            "drone voices again after speaking: {}",
            e.status()[0]
        );
    }

    #[test]
    fn presets_report_their_pitch() {
        let mut e = Engine::new(48_000.0);
        let deep = e.set_preset("deep").unwrap();
        let critter = e.set_preset("critter").unwrap();
        assert!(critter > deep + 18.0, "deep {deep}, critter {critter}");
        assert!(e.set_preset("nope").is_none());
    }
}
