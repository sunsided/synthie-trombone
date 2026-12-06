//! Methods that speak typed text and report the progress of the speaker.

use super::Engine;
use synthie_trombone::speech::Utterance;
use wasm_bindgen::prelude::*;

#[wasm_bindgen]
impl Engine {
    /// Speak `text` at `pitch` Hz; returns the number of segments.
    pub fn speak(&mut self, text: &str, pitch: f32) -> usize {
        let mut prosody = self.settings.prosody();
        prosody.pitch = pitch;
        let utterance = Utterance::from_text(text, &prosody);
        self.symbols = utterance
            .segments()
            .iter()
            .map(|s| s.phoneme.symbol())
            .collect();
        // The worklet has no other thread, so the old utterance is freed here.
        drop(self.performer.speak(utterance));

        self.symbols.len()
    }

    /// ARPAbet symbols of the last utterance, one per segment.
    #[must_use]
    pub fn symbols(&self) -> Vec<String> {
        self.symbols.iter().map(|s| (*s).to_string()).collect()
    }

    /// Index of the segment being spoken, or `-1`.
    #[wasm_bindgen(js_name = speakingIndex)]
    #[must_use]
    pub fn speaking_index(&self) -> i32 {
        // An utterance never has 2^31 segments, so the saturation never occurs.
        self.performer
            .speaker()
            .current()
            .map_or(-1, |(i, _)| i32::try_from(i).unwrap_or(i32::MAX))
    }

    /// Stop speaking and give the voice back to the instrument.
    #[wasm_bindgen(js_name = stopSpeaking)]
    pub fn stop_speaking(&mut self) {
        drop(self.performer.stop_speaking());
    }
}
