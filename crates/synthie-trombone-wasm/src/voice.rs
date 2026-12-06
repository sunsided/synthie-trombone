//! Methods that pick a built-in voice or change single voice settings.

use super::Engine;
use synthie_trombone::Preset;
use wasm_bindgen::prelude::*;

#[wasm_bindgen]
impl Engine {
    /// Names of the built-in voices.
    #[wasm_bindgen(js_name = presetNames)]
    #[must_use]
    pub fn preset_names() -> Vec<String> {
        Preset::ALL.iter().map(|p| p.name().to_string()).collect()
    }

    /// Switch to a built-in voice; returns its speaking pitch as a MIDI note.
    #[wasm_bindgen(js_name = setPreset)]
    pub fn set_preset(&mut self, name: &str) -> Option<f32> {
        let preset = Preset::from_name(name)?;
        self.settings = preset.settings();
        self.tenseness = self.settings.tenseness;
        self.settings.apply(&mut self.voice);
        Some(69.0 + 12.0 * (self.settings.pitch / 440.0).log2())
    }

    /// Current voice settings as `[pitch, tractLength, tenseness,
    /// expressiveness, rate, vibrato, jitter, nasality]`.
    #[must_use]
    pub fn settings(&self) -> Vec<f32> {
        let s = &self.settings;
        vec![
            s.pitch,
            s.tract_length,
            s.tenseness,
            s.expressiveness,
            s.rate,
            s.vibrato,
            s.jitter,
            s.nasality,
        ]
    }

    /// Vocal tract length relative to the native tract.
    #[wasm_bindgen(js_name = setTractLength)]
    pub fn set_tract_length(&mut self, length: f32) {
        self.settings.tract_length = length;
        self.voice.set_tract_length(length);
    }

    /// Random pitch jitter.
    #[wasm_bindgen(js_name = setJitter)]
    pub fn set_jitter(&mut self, amount: f32) {
        self.settings.jitter = amount;
        self.voice.set_jitter(amount);
    }

    /// Nasality while speaking.
    #[wasm_bindgen(js_name = setNasality)]
    pub fn set_nasality(&mut self, amount: f32) {
        self.settings.nasality = amount;
    }

    /// Speaking rate.
    #[wasm_bindgen(js_name = setRate)]
    pub fn set_rate(&mut self, rate: f32) {
        self.settings.rate = rate;
    }

    /// Intonation range.
    #[wasm_bindgen(js_name = setExpressiveness)]
    pub fn set_expressiveness(&mut self, amount: f32) {
        self.settings.expressiveness = amount;
    }
}
