//! Methods that play the voice like an instrument: notes, MIDI, touches and knobs.

use super::{Engine, TOUCH_SLOTS};
use synthie::midi::MidiMessage;
use synthie_trombone::{Constriction, Phoneme};
use wasm_bindgen::prelude::*;

#[wasm_bindgen]
impl Engine {
    /// Start phonating at a (fractional) MIDI note. This stops speech.
    #[wasm_bindgen(js_name = noteOn)]
    pub fn note_on(&mut self, note: f32) {
        drop(self.performer.note_on(note));
    }

    /// Play one raw message from a MIDI controller; messages the player
    /// has no use for are ignored. A key or pad interrupts speech.
    pub fn midi(&mut self, bytes: &[u8]) {
        if let Some(message) = MidiMessage::parse(bytes) {
            drop(self.performer.midi(message));
        }
    }

    /// Stop phonating.
    #[wasm_bindgen(js_name = noteOff)]
    pub fn note_off(&mut self) {
        self.performer.voice_mut().note_off();
    }

    /// Change pitch without retriggering.
    #[wasm_bindgen(js_name = setNote)]
    pub fn set_note(&mut self, note: f32) {
        self.performer.voice_mut().set_note(note);
    }

    /// Tongue body position and height.
    #[wasm_bindgen(js_name = setTongue)]
    pub fn set_tongue(&mut self, index: f32, diameter: f32) {
        self.performer.voice_mut().set_tongue(index, diameter);
    }

    /// Place or move a finger (`touch` 0 or 1) on the tract.
    #[wasm_bindgen(js_name = setTouch)]
    pub fn set_touch(&mut self, touch: usize, index: f32, diameter: f32) {
        if let Some(&slot) = TOUCH_SLOTS.get(touch) {
            self.performer
                .voice_mut()
                .set_constriction(slot, Some(Constriction::new(index, diameter)));
        }
    }

    /// Lift a finger.
    #[wasm_bindgen(js_name = releaseTouch)]
    pub fn release_touch(&mut self, touch: usize) {
        if let Some(&slot) = TOUCH_SLOTS.get(touch) {
            self.performer.voice_mut().set_constriction(slot, None);
        }
    }

    /// Shape the tract for a vowel or consonant (ARPAbet symbol).
    ///
    /// Returns `false` for an unknown symbol.
    pub fn articulate(&mut self, symbol: &str) -> bool {
        let Some(phoneme) = Phoneme::from_symbol(symbol) else {
            return false;
        };

        self.performer.articulate(phoneme);

        true
    }

    /// Velum opening, `0` (oral) to `1` (nasal).
    #[wasm_bindgen(js_name = setVelum)]
    pub fn set_velum(&mut self, openness: f32) {
        self.performer.set_velum(openness);
    }

    /// Glottal tenseness. Speech holds it until it ends.
    #[wasm_bindgen(js_name = setTenseness)]
    pub fn set_tenseness(&mut self, tenseness: f32) {
        self.settings.tenseness = tenseness;
        self.performer.set_tenseness(tenseness);
    }

    /// Vibrato depth, at the rate of the voice, or 5.5 Hz for a voice without vibrato.
    #[wasm_bindgen(js_name = setVibrato)]
    pub fn set_vibrato(&mut self, amount: f32) {
        self.settings.vibrato = amount;
        self.performer.set_vibrato(amount);
    }

    /// The original's slow pitch wobble.
    #[wasm_bindgen(js_name = setWobble)]
    pub fn set_wobble(&mut self, on: bool) {
        self.performer.set_wobble(on);
    }

    /// Phonate continuously, like the original web toy.
    #[wasm_bindgen(js_name = setDrone)]
    pub fn set_drone(&mut self, on: bool) {
        self.performer.set_drone(on);
    }

    /// Reverb amount, `0‥1`.
    #[wasm_bindgen(js_name = setReverb)]
    pub fn set_reverb(&mut self, mix: f32) {
        self.performer.set_reverb(mix);
    }
}
