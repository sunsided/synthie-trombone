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
        self.performer.set_voice(&self.settings);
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
        self.performer.voice_mut().set_tract_length(length);
    }

    /// Speaking rate.
    #[wasm_bindgen(js_name = setRate)]
    pub fn set_rate(&mut self, rate: f32) {
        self.settings.rate = rate;
    }
}
