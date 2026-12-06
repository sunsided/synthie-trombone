//! Tongue, constrictions, velum and phoneme targets of [`Trombone`].

use super::{SLOT_LIPS, SLOT_MAIN, Trombone};
use crate::phoneme::{Articulation, Phoneme};
use crate::tract::{Constriction, MOVEMENT_SPEED};

impl Trombone {
    /// Tongue body position (clamped to [`TONGUE_INDEX`](crate::TONGUE_INDEX))
    /// and height (clamped to [`TONGUE_DIAMETER`](crate::TONGUE_DIAMETER)).
    pub fn set_tongue(&mut self, index: f32, diameter: f32) {
        if index.is_finite() && diameter.is_finite() {
            self.tract.set_tongue(index, diameter);
        }
    }

    /// Tongue body `(index, diameter)`.
    #[must_use]
    pub fn tongue(&self) -> (f32, f32) {
        (self.tract.tongue_index, self.tract.tongue_diameter)
    }

    /// Place, move, or release (`None`) a constriction. Slots
    /// `0..MAX_CONSTRICTIONS`; out-of-range slots are ignored.
    pub fn set_constriction(&mut self, slot: usize, c: Option<Constriction>) {
        self.tract.set_constriction(slot, c);
    }

    /// The live constriction in `slot`.
    #[must_use]
    pub fn constriction(&self, slot: usize) -> Option<Constriction> {
        self.tract.constriction(slot)
    }

    /// Velum target, `0` (closed, oral) to `1` (open, nasal).
    pub fn set_velum(&mut self, openness: f32) {
        if openness.is_finite() {
            self.tract.set_velum(openness);
        }
    }

    /// Current velum openness, `0‥1`.
    #[must_use]
    pub fn velum(&self) -> f32 {
        self.tract.velum_openness()
    }

    /// Articulator speed multiplier (`1.0` is the original's).
    pub fn set_articulation_speed(&mut self, factor: f32) {
        if factor.is_finite() {
            self.tract.movement_speed = MOVEMENT_SPEED * factor.clamp(0.05, 20.0);
        }
    }

    /// Move to an articulation. Uses [`SLOT_MAIN`] and [`SLOT_LIPS`].
    ///
    /// This sets the tongue, the constrictions and the velum only. It
    /// ignores [`Articulation::voiced`] and [`Articulation::tenseness`], and
    /// it does not change the pitch. To use them, call
    /// [`set_voiced`](Self::set_voiced) and
    /// [`set_tenseness`](Self::set_tenseness). The speech player does this.
    /// Values that are not finite have no effect, as in the setters.
    pub fn articulate(&mut self, a: &Articulation) {
        if let Some((index, diameter)) = a.tongue {
            self.set_tongue(index, diameter);
        }

        self.set_constriction(SLOT_MAIN, a.constriction);
        self.set_constriction(SLOT_LIPS, a.lips);
        self.set_velum(a.velum);
    }

    /// Move to a phoneme's articulation (see [`articulate`](Self::articulate)).
    pub fn articulate_phoneme(&mut self, p: Phoneme) {
        self.articulate(&p.articulation());
    }
}
