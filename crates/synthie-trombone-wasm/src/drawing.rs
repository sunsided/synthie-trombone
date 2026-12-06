//! Methods that copy the tract state out to the main thread for drawing.

use super::Engine;
use synthie_trombone::{BLADE_START, LIP_START, N, NOSE_LEN, NOSE_START, TIP_START, midi_to_hz};
use wasm_bindgen::prelude::*;

#[wasm_bindgen]
impl Engine {
    /// Copy the oral tract diameters into `out` (length [`Engine::cells`]).
    #[wasm_bindgen(js_name = fillDiameters)]
    pub fn fill_diameters(&self, out: &mut [f32]) {
        copy(self.voice.diameters(), out);
    }

    /// Copy the target diameters into `out`.
    #[wasm_bindgen(js_name = fillTargets)]
    pub fn fill_targets(&self, out: &mut [f32]) {
        copy(self.voice.target_diameters(), out);
    }

    /// Copy the recent pressure peaks per cell into `out`.
    #[wasm_bindgen(js_name = fillAmplitudes)]
    pub fn fill_amplitudes(&self, out: &mut [f32]) {
        copy(self.voice.amplitudes(), out);
    }

    /// Copy the nasal diameters into `out` (length [`Engine::nose_cells`]).
    #[wasm_bindgen(js_name = fillNose)]
    pub fn fill_nose(&self, out: &mut [f32]) {
        copy(self.voice.nose_diameters(), out);
    }

    /// Copy the nasal pressure peaks into `out`.
    #[wasm_bindgen(js_name = fillNoseAmplitudes)]
    pub fn fill_nose_amplitudes(&self, out: &mut [f32]) {
        copy(self.voice.nose_amplitudes(), out);
    }

    /// `[intensity, frequency, velum, tenseness, tongueIndex, tongueDiameter,
    /// tractLength]`.
    #[must_use]
    pub fn status(&self) -> Vec<f32> {
        let (ti, td) = self.voice.tongue();
        vec![
            self.voice.intensity(),
            self.voice.frequency(),
            self.voice.velum(),
            self.voice.tenseness(),
            ti,
            td,
            self.voice.tract_length(),
        ]
    }

    /// Oral tract cells.
    #[must_use]
    pub fn cells() -> usize {
        N
    }

    /// Nasal tract cells.
    #[wasm_bindgen(js_name = noseCells)]
    #[must_use]
    pub fn nose_cells() -> usize {
        NOSE_LEN
    }

    /// `[noseStart, bladeStart, tipStart, lipStart]` cell indices.
    #[must_use]
    pub fn landmarks() -> Vec<usize> {
        vec![NOSE_START, BLADE_START, TIP_START, LIP_START]
    }

    /// Hz for a (fractional) MIDI note.
    #[wasm_bindgen(js_name = midiToHz)]
    #[must_use]
    pub fn midi_to_hz(note: f32) -> f32 {
        midi_to_hz(note)
    }
}

/// Copies the start of `src` into `out`.
///
/// The shorter of the two slices sets the length. The rest of `out` does not change.
fn copy(src: &[f32], out: &mut [f32]) {
    let n = src.len().min(out.len());
    out[..n].copy_from_slice(&src[..n]);
}
