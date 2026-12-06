//! [`Warp`]: maps the native 44-cell tract onto the waveguide cells when the
//! larynx moves or the lips protrude.
//!
//! Articulation (tongue, constrictions, phoneme tables) always uses native
//! cell positions. Lowering the larynx makes the pharynx longer, protruding
//! the lips makes the lip tube longer. The waveguide keeps its [`N`] cells,
//! so the warp spreads the longer tract over them, and the voice slows the
//! tract rate by [`Warp::scale`] so that each cell covers more length.
//!
//! ```mermaid
//! flowchart LR
//!     A[native position] -->|"stretch pharynx and lips"| B[physical position]
//!     B -->|"· N / total length"| C[waveguide cell]
//! ```

use super::{BLADE_START, LIP_START, N};

/// Extra pharynx length at full larynx lowering, in native cells.
///
/// A native cell is about 0.39 cm (17 cm over 44 cells), so this is about
/// 1.2 cm at tract length 1.
const LARYNX_CELLS: f32 = 3.0;
/// Extra lip tube length at full protrusion, in native cells: about 1 cm at
/// tract length 1.
const LIPS_CELLS: f32 = 2.5;
/// Native length of the pharynx, glottis to the tongue blade, in cells.
#[expect(
    clippy::cast_precision_loss,
    reason = "BLADE_START = 10 is exact in f32"
)]
const PHARYNX: f32 = BLADE_START as f32;
/// Native position where the lip tube starts, in cells.
#[expect(clippy::cast_precision_loss, reason = "LIP_START = 39 is exact in f32")]
const LIP: f32 = LIP_START as f32;
/// Native length of the whole tract, in cells.
#[expect(clippy::cast_precision_loss, reason = "N = 44 is exact in f32")]
const LENGTH: f32 = N as f32;
/// Native length of the lip tube, in cells.
const LIP_TUBE: f32 = LENGTH - LIP;

/// Larynx height and lip protrusion, and the cell mapping they give.
///
/// The neutral warp (both 0) is the identity, bit for bit.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Warp {
    /// Larynx height, from -1 (raised) to 1 (lowered).
    larynx: f32,
    /// Lip protrusion, from 0 (neutral) to 1 (fully protruded).
    lips: f32,
}

impl Warp {
    /// A warp for `larynx` in `-1..=1` and `lips` in `0..=1`.
    ///
    /// The caller clamps; finite values outside the ranges still give a
    /// monotonic mapping as long as each stretched segment stays longer
    /// than zero.
    pub(crate) const fn new(larynx: f32, lips: f32) -> Self {
        Self { larynx, lips }
    }

    /// `true` when the warp is the identity.
    pub(crate) fn is_neutral(self) -> bool {
        self.larynx == 0.0 && self.lips == 0.0
    }

    /// Extra pharynx length in native cells. Negative when the larynx rises.
    fn extra_pharynx(self) -> f32 {
        self.larynx * LARYNX_CELLS
    }

    /// Extra lip tube length in native cells.
    fn extra_lips(self) -> f32 {
        self.lips * LIPS_CELLS
    }

    /// Physical tract length in native cells.
    fn length(self) -> f32 {
        LENGTH + self.extra_pharynx() + self.extra_lips()
    }

    /// Physical tract length relative to the native tract. The voice divides
    /// the tract rate by this factor.
    pub(crate) fn scale(self) -> f32 {
        self.length() / LENGTH
    }

    /// Waveguide cell position of the native position `x`.
    pub(crate) fn to_cell(self, x: f32) -> f32 {
        if self.is_neutral() {
            return x;
        }

        let pharynx = PHARYNX + self.extra_pharynx();
        let physical = if x < PHARYNX {
            x * pharynx / PHARYNX
        } else if x < LIP {
            x + self.extra_pharynx()
        } else {
            LIP + self.extra_pharynx() + (x - LIP) * (LIP_TUBE + self.extra_lips()) / LIP_TUBE
        };

        physical * LENGTH / self.length()
    }

    /// Native position of the waveguide cell position `c`: the inverse of
    /// [`Warp::to_cell`].
    pub(crate) fn to_native(self, c: f32) -> f32 {
        if self.is_neutral() {
            return c;
        }

        let physical = c * self.length() / LENGTH;
        let pharynx = PHARYNX + self.extra_pharynx();
        let lip = LIP + self.extra_pharynx();
        if physical < pharynx {
            physical * PHARYNX / pharynx
        } else if physical < lip {
            physical - self.extra_pharynx()
        } else {
            LIP + (physical - lip) * LIP_TUBE / (LIP_TUBE + self.extra_lips())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Warps at the corners and the middle of the control ranges.
    const WARPS: [Warp; 5] = [
        Warp::new(-1.0, 0.0),
        Warp::new(1.0, 0.0),
        Warp::new(0.0, 1.0),
        Warp::new(1.0, 1.0),
        Warp::new(-0.5, 0.3),
    ];

    #[test]
    fn neutral_is_the_identity() {
        let w = Warp::default();
        for k in 0..=440u16 {
            let x = f32::from(k) / 10.0;
            assert_eq!(w.to_cell(x).to_bits(), x.to_bits());
            assert_eq!(w.to_native(x).to_bits(), x.to_bits());
        }
        assert_eq!(w.scale(), 1.0);
    }

    #[test]
    fn endpoints_stay_and_mapping_is_monotonic() {
        for w in WARPS {
            assert!(w.to_cell(0.0).abs() < 1e-5, "{w:?}");
            assert!((w.to_cell(LENGTH) - LENGTH).abs() < 1e-4, "{w:?}");
            let mut last = -1.0;
            for k in 0..=440u16 {
                let c = w.to_cell(f32::from(k) / 10.0);
                assert!(c > last, "{w:?} at {k}");
                last = c;
            }
        }
    }

    #[test]
    fn to_native_inverts_to_cell() {
        for w in WARPS {
            for k in 0..=440u16 {
                let x = f32::from(k) / 10.0;
                assert!((w.to_native(w.to_cell(x)) - x).abs() < 1e-4, "{w:?} at {x}");
            }
        }
    }

    #[test]
    fn lowering_the_larynx_lengthens_the_tract() {
        assert!(Warp::new(1.0, 0.0).scale() > 1.0);
        assert!(Warp::new(-1.0, 0.0).scale() < 1.0);
        assert!(Warp::new(0.0, 1.0).scale() > 1.0);
        // The pharynx takes more cells, so the velum moves towards the lips.
        assert!(Warp::new(1.0, 0.0).to_cell(17.0) > 17.0);
    }
}
