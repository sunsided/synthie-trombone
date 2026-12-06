//! Read-only views of the tract state of [`Trombone`], for display.

use super::Trombone;
use crate::tract::{N, NOSE_LEN};

impl Trombone {
    /// Current oral tract diameters, glottis to lips.
    #[must_use]
    pub fn diameters(&self) -> &[f32; N] {
        &self.tract.diameter
    }

    /// Diameters the tract is moving towards.
    #[must_use]
    pub fn target_diameters(&self) -> &[f32; N] {
        &self.tract.target
    }

    /// Nasal tract diameters, velum to nostrils.
    #[must_use]
    pub fn nose_diameters(&self) -> &[f32; NOSE_LEN] {
        &self.tract.nose_diameter
    }

    /// Recent peak pressure per oral cell (slowly decaying), for display.
    #[must_use]
    pub fn amplitudes(&self) -> &[f32; N] {
        self.tract.amplitudes()
    }

    /// Recent peak pressure per nasal cell.
    #[must_use]
    pub fn nose_amplitudes(&self) -> &[f32; NOSE_LEN] {
        self.tract.nose_amplitudes()
    }
}
