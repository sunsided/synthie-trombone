//! Methods that speak typed text and report the progress of the speaker.

use super::Engine;
use synthie_trombone::speech::{Speaker, Utterance};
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
        self.durations = utterance.segments().iter().map(|s| s.duration).collect();
        Speaker::prepare(&mut self.voice);
        self.speaker.speak(utterance);
        self.was_speaking = true;
        self.symbols.len()
    }

    /// ARPAbet symbols of the last utterance, one per segment.
    #[must_use]
    pub fn symbols(&self) -> Vec<String> {
        self.symbols.iter().map(|s| (*s).to_string()).collect()
    }

    /// Segment durations of the last utterance, in seconds.
    #[must_use]
    pub fn durations(&self) -> Vec<f32> {
        self.durations.clone()
    }

    /// Index of the segment being spoken, or `-1`.
    #[wasm_bindgen(js_name = speakingIndex)]
    #[must_use]
    pub fn speaking_index(&self) -> i32 {
        // An utterance never has 2^31 segments, so the saturation never occurs.
        self.speaker
            .current()
            .map_or(-1, |(i, _)| i32::try_from(i).unwrap_or(i32::MAX))
    }

    /// Stop speaking.
    #[wasm_bindgen(js_name = stopSpeaking)]
    pub fn stop_speaking(&mut self) {
        if self.speaker.is_speaking() {
            self.speaker.stop(&mut self.voice);
        }
    }
}
