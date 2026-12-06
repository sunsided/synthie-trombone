//! Tract size of [`Trombone`]: overall length, larynx height and lip
//! protrusion, glided per block so that changes do not click.

use super::Trombone;
use crate::INTERNAL_RATE;
use crate::math::exp;
use crate::tract::Warp;

/// Time constant of the size glide in seconds. A change is 95 % done after
/// about three times this.
const GLIDE_TIME: f32 = 0.012;
/// Distance below which a glide snaps to its target, so that it ends.
const SNAP: f32 = 1e-4;

/// Overall size of the tract.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Shape {
    /// Tract length relative to the native tract, from 0.5 to 1.6.
    pub(super) length: f32,
    /// Larynx height, from -1 (raised) to 1 (lowered).
    pub(super) larynx: f32,
    /// Lip protrusion, from 0 (neutral) to 1 (protruded).
    pub(super) lips: f32,
}

impl Shape {
    /// The native tract: length 1, larynx and lips neutral.
    pub(super) const NATIVE: Self = Self {
        length: 1.0,
        larynx: 0.0,
        lips: 0.0,
    };

    /// Moves each value the fraction `k` (0..1) of the way to `target`.
    fn approach(self, target: Self, k: f32) -> Self {
        Self {
            length: step_towards(self.length, target.length, k),
            larynx: step_towards(self.larynx, target.larynx, k),
            lips: step_towards(self.lips, target.lips, k),
        }
    }

    /// The warp of the cells for this larynx and these lips.
    fn warp(self) -> Warp {
        Warp::new(self.larynx, self.lips)
    }
}

/// Moves `from` the fraction `k` of the way to `to`; snaps when close.
fn step_towards(from: f32, to: f32, k: f32) -> f32 {
    if (to - from).abs() < SNAP {
        to
    } else {
        from + (to - from) * k
    }
}

impl Trombone {
    /// Vocal tract length relative to the model's native tract (`1.0`,
    /// about 17 cm); `0.7` is a small speaker such as a child. Clamped to
    /// `0.5‥1.6`. Shorter tracts raise all formants. CPU cost scales with
    /// `1 / length`.
    ///
    /// The tract glides to the new length over about 35 ms, so the length
    /// can change while the voice sounds.
    pub fn set_tract_length(&mut self, length: f32) {
        if length.is_finite() {
            self.shape_target.length = length.clamp(0.5, 1.6);
        }
    }

    /// Vocal tract length (see [`set_tract_length`](Self::set_tract_length)).
    ///
    /// Returns the target; during a glide the tract is still on its way.
    #[must_use]
    pub fn tract_length(&self) -> f32 {
        self.shape_target.length
    }

    /// Larynx height: `-1` raised, `0` neutral (default), `1` lowered.
    /// Clamped to that range.
    ///
    /// Lowering the larynx makes the pharynx longer by up to about 1.2 cm
    /// (at tract length 1) and lowers the formants, most of all F1 and F2. It
    /// glides like [`set_tract_length`](Self::set_tract_length).
    pub fn set_larynx(&mut self, height: f32) {
        if height.is_finite() {
            self.shape_target.larynx = height.clamp(-1.0, 1.0);
        }
    }

    /// Larynx height (see [`set_larynx`](Self::set_larynx)).
    #[must_use]
    pub fn larynx(&self) -> f32 {
        self.shape_target.larynx
    }

    /// Lip protrusion: `0` neutral (default), `1` pushed forward by about
    /// 1 cm (at tract length 1). Clamped to that range.
    ///
    /// Protrusion makes the lip tube longer and lowers the formants, most of
    /// all F2 and F3 of rounded vowels. It glides like
    /// [`set_tract_length`](Self::set_tract_length).
    pub fn set_lips(&mut self, protrusion: f32) {
        if protrusion.is_finite() {
            self.shape_target.lips = protrusion.clamp(0.0, 1.0);
        }
    }

    /// Lip protrusion (see [`set_lips`](Self::set_lips)).
    #[must_use]
    pub fn lips(&self) -> f32 {
        self.shape_target.lips
    }

    /// Moves the tract size one block of `dt` seconds towards its target.
    pub(super) fn glide_shape(&mut self, dt: f32) {
        if self.shape == self.shape_target {
            return;
        }

        let k = 1.0 - exp(-dt / GLIDE_TIME);
        self.shape = self.shape.approach(self.shape_target, k);
        self.apply_shape();
    }

    /// Jumps to the target size at once.
    pub(super) fn snap_shape(&mut self) {
        if self.shape != self.shape_target {
            self.shape = self.shape_target;
            self.apply_shape();
        }
    }

    /// Sets the warp and every rate that depends on the current size.
    ///
    /// The filters keep their state, so the change does not click.
    fn apply_shape(&mut self) {
        let warp = self.shape.warp();
        self.tract.set_warp(warp);
        self.internal_rate = INTERNAL_RATE / (self.shape.length * warp.scale());
        self.step = f64::from(self.internal_rate) / f64::from(self.sample_rate);
        self.glottis.set_rate(self.internal_rate);
        self.tract.set_rate(self.internal_rate);
        self.frication.tune(1000.0, 0.5, self.internal_rate);
    }
}
