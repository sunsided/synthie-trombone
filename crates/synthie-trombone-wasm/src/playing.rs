//! Methods that play the voice like an instrument: notes, MIDI, touches and knobs.

use super::{Engine, TOUCH_SLOTS};
use synthie::midi::MidiMessage;
use synthie_trombone::Constriction;
use wasm_bindgen::prelude::*;

#[wasm_bindgen]
impl Engine {
    /// Start phonating at a (fractional) MIDI note.
    #[wasm_bindgen(js_name = noteOn)]
    pub fn note_on(&mut self, note: f32) {
        self.stop_speaking();
        self.voice.set_note(note);
        self.voice.note_on();
    }

    /// Play one raw message from a MIDI controller; messages the player
    /// has no use for are ignored. A key or pad interrupts speech.
    pub fn midi(&mut self, bytes: &[u8]) {
        let Some(message) = MidiMessage::parse(bytes) else {
            return;
        };
        // Releases too: a key or pad coming up reshapes or silences the voice,
        // which would fight the speaker for it.
        if matches!(
            message,
            MidiMessage::NoteOn { .. } | MidiMessage::NoteOff { .. }
        ) {
            self.stop_speaking();
        }
        self.midi.play(&mut self.voice, message);
    }

    /// Stop phonating.
    #[wasm_bindgen(js_name = noteOff)]
    pub fn note_off(&mut self) {
        self.voice.note_off();
    }

    /// Change pitch without retriggering.
    #[wasm_bindgen(js_name = setNote)]
    pub fn set_note(&mut self, note: f32) {
        self.voice.set_note(note);
    }

    /// Tongue body position and height.
    #[wasm_bindgen(js_name = setTongue)]
    pub fn set_tongue(&mut self, index: f32, diameter: f32) {
        self.voice.set_tongue(index, diameter);
    }

    /// Place or move a finger (`touch` 0 or 1) on the tract.
    #[wasm_bindgen(js_name = setTouch)]
    pub fn set_touch(&mut self, touch: usize, index: f32, diameter: f32) {
        if let Some(&slot) = TOUCH_SLOTS.get(touch) {
            self.voice
                .set_constriction(slot, Some(Constriction::new(index, diameter)));
        }
    }

    /// Lift a finger.
    #[wasm_bindgen(js_name = releaseTouch)]
    pub fn release_touch(&mut self, touch: usize) {
        if let Some(&slot) = TOUCH_SLOTS.get(touch) {
            self.voice.set_constriction(slot, None);
        }
    }

    /// Shape the tract for a vowel or consonant (ARPAbet symbol).
    pub fn articulate(&mut self, symbol: &str) -> bool {
        match synthie_trombone::Phoneme::from_symbol(symbol) {
            Some(p) => {
                self.voice.articulate_phoneme(p);
                self.voice.set_velum(self.velum.max(p.articulation().velum));
                true
            }
            None => false,
        }
    }

    /// Velum opening, `0` (oral) to `1` (nasal).
    #[wasm_bindgen(js_name = setVelum)]
    pub fn set_velum(&mut self, openness: f32) {
        self.velum = openness;
        self.voice.set_velum(openness);
    }

    /// Glottal tenseness.
    #[wasm_bindgen(js_name = setTenseness)]
    pub fn set_tenseness(&mut self, tenseness: f32) {
        self.tenseness = tenseness;
        self.settings.tenseness = tenseness;
        if !self.speaker.is_speaking() {
            self.voice.set_tenseness(tenseness);
        }
    }

    /// Vibrato depth.
    #[wasm_bindgen(js_name = setVibrato)]
    pub fn set_vibrato(&mut self, amount: f32) {
        self.settings.vibrato = amount;
        self.voice.set_vibrato(amount, self.settings.vibrato_rate);
    }

    /// The original's slow pitch wobble.
    #[wasm_bindgen(js_name = setWobble)]
    pub fn set_wobble(&mut self, on: bool) {
        self.wobble = on;
        self.voice.set_wobble(on);
    }

    /// Phonate continuously, like the original web toy.
    #[wasm_bindgen(js_name = setDrone)]
    pub fn set_drone(&mut self, on: bool) {
        self.drone = on;
        if !self.speaker.is_speaking() {
            self.voice.set_always_voice(on);
        }
    }

    /// Reverb amount, `0‥1`.
    #[wasm_bindgen(js_name = setReverb)]
    pub fn set_reverb(&mut self, mix: f32) {
        self.reverb_mix = mix.clamp(0.0, 1.0);
    }
}
