//! WebAssembly engine for the synthie-trombone web app.
//!
//! One [`Engine`] lives in an AudioWorklet. It wraps a [`Performer`]: a
//! [`Trombone`] played like an instrument, a speaker for typed text, and
//! synthie's reverb. The main thread drives it with setters and reads the
//! tract shape back through the `fill_*` methods for drawing. MIDI
//! controllers play it too: the page forwards Web MIDI messages to
//! [`Engine::midi`].
//!
//! The performer returns old utterances so that a caller can free them off
//! the audio thread. The worklet has no other thread, so the engine drops
//! them where they come back. This occurs at most once for each spoken line.

#![forbid(unsafe_code)]

mod drawing;
mod playing;
mod speech;
mod voice;

use synthie_trombone::performer::Performer;
use synthie_trombone::{Preset, Trombone, VoiceSettings};
use wasm_bindgen::prelude::*;

/// Constriction slots the speaker leaves alone: one per touch.
const TOUCH_SLOTS: [usize; 2] = [2, 3];

/// The sound engine: one voice, speech, reverb.
#[wasm_bindgen]
pub struct Engine {
    /// The voice with speech, MIDI and reverb.
    performer: Performer,
    /// Current voice settings. [`Engine::settings`] reports them to the page.
    settings: VoiceSettings,
    /// ARPAbet symbols of the last utterance, one per segment.
    symbols: Vec<&'static str>,
}

#[wasm_bindgen]
impl Engine {
    /// A silent engine at the given sample rate.
    #[wasm_bindgen(constructor)]
    #[must_use]
    pub fn new(sample_rate: f32) -> Engine {
        let settings = Preset::Deep.settings();
        let mut performer = Performer::new(Trombone::new(sample_rate));
        performer.set_voice(&settings);
        performer.set_room(0.6, 0.45);
        performer.set_reverb(0.2);

        Engine {
            performer,
            settings,
            symbols: Vec::new(),
        }
    }

    /// Fill `out` with mono samples.
    pub fn render(&mut self, out: &mut [f32]) {
        self.performer.render(out);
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
