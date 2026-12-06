//! Vocal tract: a 44-cell Kelly–Lochbaum waveguide with a 28-cell nasal
//! branch, plus the articulation model that shapes it (tongue, constrictions,
//! velum).
//!
//! The waveguide runs at twice [`INTERNAL_RATE`].
//! Everything here is fixed-size: no allocation, ever.

mod warp;

use crate::INTERNAL_RATE;
use crate::math::{cos, lerp, move_towards, powf};
use core::f32::consts::PI;
pub(crate) use warp::Warp;

/// Cells in the oral tract, glottis (0) to lips (`N - 1`).
pub const N: usize = 44;
/// Cells in the nasal tract.
pub const NOSE_LEN: usize = 28;
/// Cell where the nasal tract branches off (the velum).
pub const NOSE_START: usize = N - NOSE_LEN + 1;
/// First cell of the tongue blade.
pub const BLADE_START: usize = 10;
/// First cell of the tongue tip.
pub const TIP_START: usize = 32;
/// First cell of the lips.
pub const LIP_START: usize = 39;
/// Number of simultaneous constrictions.
pub const MAX_CONSTRICTIONS: usize = 4;

/// Valid tongue body positions (cell index, back to front).
pub const TONGUE_INDEX: core::ops::RangeInclusive<f32> = 12.0..=29.0;
/// Valid tongue body heights (diameter under the tongue; small is high).
pub const TONGUE_DIAMETER: core::ops::RangeInclusive<f32> = 2.05..=3.5;

/// Reflection coefficient at the glottis end of the oral tract.
const GLOTTAL_REFLECTION: f32 = 0.75;
/// Reflection coefficient at the lips and at the nostrils.
///
/// The value is negative, because an open end inverts the wave.
const LIP_REFLECTION: f32 = -0.85;
/// Amplitude factor per waveguide step at [`TRACT_RATE`]. It models the wall loss.
const DAMPING: f32 = 0.999;
/// The original's articulator speed, diameter units per second.
pub(crate) const MOVEMENT_SPEED: f32 = 15.0;
/// Offset of the tongue curve in diameter units, from the tract diagram of the original.
const GRID_OFFSET: f32 = 1.7;
/// Diameter of the first nasal cell when the velum is closed.
const VELUM_CLOSED: f32 = 0.01;
/// Diameter of the first nasal cell when the velum is fully open.
const VELUM_OPEN: f32 = 0.4;
/// Time in seconds for the turbulence envelope to go from 0 to 1, and back.
const FRICATIVE_ATTACK: f32 = 0.1;
/// Number of plosive bursts that can sound at the same time.
const MAX_TRANSIENTS: usize = 8;
/// Default waveguide rate in Hz: twice [`INTERNAL_RATE`].
const TRACT_RATE: f32 = 2.0 * INTERNAL_RATE;

/// A narrowing of the tract made by the tongue tip, the lips, or the back of
/// the tongue, as a finger on the original's tract diagram.
///
/// `diameter` uses the original's touch scale: `≤ 0.3` closes the tract
/// (stops, nasals), about `0.35..0.7` is narrow enough for turbulence
/// (fricatives), larger values only shade the shape (approximants, lip
/// rounding).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Constriction {
    /// Cell index, `2.0..44.0`.
    pub index: f32,
    /// Opening at the constriction.
    pub diameter: f32,
}

impl Constriction {
    /// Construct a constriction.
    #[must_use]
    pub const fn new(index: f32, diameter: f32) -> Self {
        Self { index, diameter }
    }
}

/// A constriction slot: one constriction plus its turbulence state.
#[derive(Clone, Copy, Debug)]
struct Slot {
    /// The constriction. [`sanitize`] has clamped it.
    c: Constriction,
    /// `true` while the constriction shapes the tract.
    ///
    /// After a release it is `false`, and the turbulence fades out.
    alive: bool,
    /// Turbulence envelope, `0..1`, ramps on and off over 100 ms.
    fricative: f32,
}

/// A plosive burst that decays at one cell.
#[derive(Clone, Copy, Debug, Default)]
struct Transient {
    /// Cell where the burst enters the waveguide. The value is less than [`N`].
    position: usize,
    /// Current amplitude. Each step multiplies it by [`Tract::transient_decay`].
    amplitude: f32,
    /// Waveguide steps until the burst stops. A burst at 0 is silent.
    steps_left: u32,
}

/// Oral and nasal waveguides plus their articulation state.
#[derive(Clone, Debug)]
pub(crate) struct Tract {
    /// Wave part that travels to the lips, per oral cell.
    right: [f32; N],
    /// Wave part that travels to the glottis, per oral cell.
    left: [f32; N],
    /// Right-going wave out of junction `i`, between cells `i - 1` and `i`.
    ///
    /// Index 0 is the glottis end.
    junction_right: [f32; N],
    /// Left-going wave out of junction `i`, between cells `i - 1` and `i`.
    ///
    /// Index [`N`] is the lip end.
    junction_left: [f32; N + 1],
    /// Reflection coefficient of junction `i` at the start of the block. Index 0 is not used.
    reflection: [f32; N],
    /// Reflection coefficient of junction `i` at the end of the block.
    ///
    /// [`Tract::step`] interpolates from [`Tract::reflection`] to this value.
    new_reflection: [f32; N],
    /// Peak amplitude per oral cell. The peak decays by the factor 0.9999 per step.
    max_amplitude: [f32; N],
    /// Current diameter per oral cell. It moves to [`Tract::target`].
    pub(crate) diameter: [f32; N],
    /// Target diameter per oral cell: the tongue rest shape plus the constrictions.
    pub(crate) target: [f32; N],

    /// Wave part that travels to the nostrils, per nasal cell.
    nose_right: [f32; NOSE_LEN],
    /// Wave part that travels to the velum, per nasal cell.
    nose_left: [f32; NOSE_LEN],
    /// Right-going wave out of nasal junction `i`. Index 0 is the velum junction.
    nose_junction_right: [f32; NOSE_LEN],
    /// Left-going wave out of nasal junction `i`. Index [`NOSE_LEN`] is the nostril end.
    nose_junction_left: [f32; NOSE_LEN + 1],
    /// Reflection coefficient of nasal junction `i`. Index 0 is not used.
    ///
    /// [`Tract::new`] computes it once, with the velum open.
    nose_reflection: [f32; NOSE_LEN],
    /// Diameter per nasal cell. Index 0 is the velum opening.
    pub(crate) nose_diameter: [f32; NOSE_LEN],
    /// Peak amplitude per nasal cell. The peak decays by the factor 0.9999 per step.
    nose_max_amplitude: [f32; NOSE_LEN],

    /// Velum junction: reflection coefficient of the oral side at the start of the block.
    reflection_left: f32,
    /// Velum junction: reflection coefficient of the lip side at the start of the block.
    reflection_right: f32,
    /// Velum junction: reflection coefficient of the nasal side at the start of the block.
    reflection_nose: f32,
    /// Velum junction: reflection coefficient of the oral side at the end of the block.
    new_reflection_left: f32,
    /// Velum junction: reflection coefficient of the lip side at the end of the block.
    new_reflection_right: f32,
    /// Velum junction: reflection coefficient of the nasal side at the end of the block.
    new_reflection_nose: f32,

    /// Tongue body position as a cell index, in [`TONGUE_INDEX`].
    pub(crate) tongue_index: f32,
    /// Tongue body height as a diameter, in [`TONGUE_DIAMETER`]. Small is high.
    pub(crate) tongue_diameter: f32,
    /// Target velum diameter, from [`VELUM_CLOSED`] to [`VELUM_OPEN`].
    pub(crate) velum_target: f32,
    /// Articulator speed in diameter units per second. The default is [`MOVEMENT_SPEED`].
    pub(crate) movement_speed: f32,
    /// Constriction slots. `None` is a free slot.
    slots: [Option<Slot>; MAX_CONSTRICTIONS],
    /// Plosive bursts. A new burst replaces the one with the fewest steps left.
    transients: [Transient; MAX_TRANSIENTS],
    /// Amplitude factor per waveguide step for a burst.
    transient_decay: f32,
    /// Burst length in waveguide steps: 0.2 s at the current rate.
    transient_life: u32,
    /// Amplitude factor per waveguide step at the current rate.
    ///
    /// [`Tract::set_rate`] keeps the loss per second constant.
    damping: f32,
    /// Last closed cell (diameter 0 or less) at the previous block. `None` if the tract was open.
    last_obstruction: Option<usize>,
    /// Larynx height and lip protrusion: maps native positions to cells.
    warp: Warp,
    /// Cell where the nasal tract branches off: [`NOSE_START`] after the warp.
    ///
    /// From 1 to `N - 2`, so that both neighbours exist.
    velum_cell: usize,
}

impl Tract {
    /// Makes a tract with the default tongue, a closed velum and silent waveguides.
    pub(crate) fn new() -> Self {
        let mut t = Self {
            right: [0.0; N],
            left: [0.0; N],
            junction_right: [0.0; N],
            junction_left: [0.0; N + 1],
            reflection: [0.0; N],
            new_reflection: [0.0; N],
            max_amplitude: [0.0; N],
            diameter: [0.0; N],
            target: [0.0; N],
            nose_right: [0.0; NOSE_LEN],
            nose_left: [0.0; NOSE_LEN],
            nose_junction_right: [0.0; NOSE_LEN],
            nose_junction_left: [0.0; NOSE_LEN + 1],
            nose_reflection: [0.0; NOSE_LEN],
            nose_diameter: [0.0; NOSE_LEN],
            nose_max_amplitude: [0.0; NOSE_LEN],
            reflection_left: 0.0,
            reflection_right: 0.0,
            reflection_nose: 0.0,
            new_reflection_left: 0.0,
            new_reflection_right: 0.0,
            new_reflection_nose: 0.0,
            tongue_index: 12.9,
            tongue_diameter: 2.43,
            velum_target: VELUM_CLOSED,
            movement_speed: MOVEMENT_SPEED,
            slots: [None; MAX_CONSTRICTIONS],
            transients: [Transient::default(); MAX_TRANSIENTS],
            // Original: strength · 2^(−200·t) over 0.2 s.
            transient_decay: powf(2.0, -200.0 / TRACT_RATE),
            #[expect(
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                reason = "0.2 s at the tract rate is a small positive count, far below u32::MAX"
            )]
            transient_life: (0.2 * TRACT_RATE) as u32,
            damping: DAMPING,
            last_obstruction: None,
            warp: Warp::default(),
            velum_cell: NOSE_START,
        };

        t.init_nose();

        t.compute_targets();
        t.diameter = t.target;
        t.calculate_reflections();
        t.calculate_reflections();
        t
    }

    /// Sets the nasal cavity shape and its reflection coefficients.
    ///
    /// The reflections are computed once, with the velum open, as in the
    /// original. Then the velum closes.
    fn init_nose(&mut self) {
        #[expect(
            clippy::cast_precision_loss,
            reason = "i is less than NOSE_LEN = 28, so both values are exact in f32"
        )]
        for (i, nose) in self.nose_diameter.iter_mut().enumerate() {
            let d = 2.0 * i as f32 / NOSE_LEN as f32;
            let dia = if i == 0 {
                VELUM_OPEN
            } else if d < 1.0 {
                0.4 + 1.6 * d
            } else {
                0.5 + 1.5 * (2.0 - d)
            };
            *nose = dia.min(1.9);
        }

        self.calculate_nose_reflections();
        self.nose_diameter[0] = VELUM_CLOSED;
    }

    /// Change the glottal rate the waveguide runs at (twice this). A higher
    /// rate makes sound cross the 44 cells faster: a shorter tract. Loss and
    /// burst timing are kept constant in seconds.
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "the cast saturates; a valid audio rate gives a small positive count"
    )]
    pub(crate) fn set_rate(&mut self, internal_rate: f32) {
        let tract_rate = 2.0 * internal_rate;
        self.transient_decay = powf(2.0, -200.0 / tract_rate);
        self.transient_life = (0.2 * tract_rate) as u32;
        self.damping = powf(DAMPING, TRACT_RATE / tract_rate);
    }

    /// Sets larynx height and lip protrusion.
    ///
    /// The shape follows at the next block. The caller also scales the rate
    /// by [`Warp::scale`].
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        clippy::cast_precision_loss,
        reason = "the velum cell is a small positive position, clamped to the tract"
    )]
    pub(crate) fn set_warp(&mut self, warp: Warp) {
        self.warp = warp;
        let cell = (warp.to_cell(NOSE_START as f32) + 0.5) as usize;
        self.velum_cell = cell.clamp(1, N - 2);
    }

    /// Silence the waveguides without touching the articulation.
    pub(crate) fn reset_waves(&mut self) {
        self.right = [0.0; N];
        self.left = [0.0; N];
        self.junction_right = [0.0; N];
        self.junction_left = [0.0; N + 1];
        self.nose_right = [0.0; NOSE_LEN];
        self.nose_left = [0.0; NOSE_LEN];
        self.nose_junction_right = [0.0; NOSE_LEN];
        self.nose_junction_left = [0.0; NOSE_LEN + 1];
        self.max_amplitude = [0.0; N];
        self.nose_max_amplitude = [0.0; NOSE_LEN];
        self.transients = [Transient::default(); MAX_TRANSIENTS];
    }

    /// Returns the tract to the state of [`Tract::new`].
    ///
    /// The tract keeps its rate and its articulator speed. All other state,
    /// the shape included, goes back to the start values.
    #[cfg(feature = "alloc")]
    pub(crate) fn reset_to_rest(&mut self) {
        let fresh = Self {
            transient_decay: self.transient_decay,
            transient_life: self.transient_life,
            damping: self.damping,
            movement_speed: self.movement_speed,
            warp: self.warp,
            velum_cell: self.velum_cell,
            ..Self::new()
        };
        *self = fresh;
    }

    /// Stops all turbulence noise now.
    ///
    /// The function frees released slots and sets the fricative envelope of
    /// live slots to 0. Live constrictions stay, so their noise ramps up
    /// again over 100 ms.
    pub(crate) fn silence_turbulence(&mut self) {
        for slot in &mut self.slots {
            match slot {
                Some(s) if s.alive => s.fricative = 0.0,
                _ => *slot = None,
            }
        }
    }

    /// Sets the tongue body position and height.
    ///
    /// The function clamps `index` to [`TONGUE_INDEX`] and `diameter` to [`TONGUE_DIAMETER`].
    pub(crate) fn set_tongue(&mut self, index: f32, diameter: f32) {
        self.tongue_index = index.clamp(*TONGUE_INDEX.start(), *TONGUE_INDEX.end());
        self.tongue_diameter = diameter.clamp(*TONGUE_DIAMETER.start(), *TONGUE_DIAMETER.end());
    }

    /// Sets the velum target. `openness` is from 0 (closed) to 1 (open).
    ///
    /// The function clamps values outside that range.
    pub(crate) fn set_velum(&mut self, openness: f32) {
        self.velum_target = lerp(VELUM_CLOSED, VELUM_OPEN, openness.clamp(0.0, 1.0));
    }

    /// Returns the current velum opening, from 0 (closed) to 1 (open).
    pub(crate) fn velum_openness(&self) -> f32 {
        ((self.nose_diameter[0] - VELUM_CLOSED) / (VELUM_OPEN - VELUM_CLOSED)).clamp(0.0, 1.0)
    }

    /// Place, move or release (`None`) the constriction in `slot`. A released
    /// constriction stops shaping the tract at once but its turbulence fades
    /// out over 100 ms.
    pub(crate) fn set_constriction(&mut self, slot: usize, c: Option<Constriction>) {
        let Some(s) = self.slots.get_mut(slot) else {
            return;
        };
        match (c, s.as_mut()) {
            (Some(c), Some(s)) => {
                s.c = sanitize(c);
                s.alive = true;
            }
            (Some(c), None) => {
                *s = Some(Slot {
                    c: sanitize(c),
                    alive: true,
                    fricative: 0.0,
                });
            }
            (None, Some(s)) => s.alive = false,
            (None, None) => {}
        }
    }

    /// Returns the live constriction in `slot`.
    ///
    /// If the slot is free, released or out of range, returns `None`.
    pub(crate) fn constriction(&self, slot: usize) -> Option<Constriction> {
        self.slots
            .get(slot)
            .copied()
            .flatten()
            .filter(|s| s.alive)
            .map(|s| s.c)
    }

    /// Returns the peak amplitude per oral cell, for display.
    pub(crate) fn amplitudes(&self) -> &[f32; N] {
        &self.max_amplitude
    }

    /// Returns the peak amplitude per nasal cell, for display.
    pub(crate) fn nose_amplitudes(&self) -> &[f32; NOSE_LEN] {
        &self.nose_max_amplitude
    }

    /// Rest shape of cell `i` for the current tongue (after the original's
    /// `TractUI.setRestDiameter`).
    #[expect(
        clippy::cast_precision_loss,
        reason = "i and the cell constants are less than N = 44, so they are exact in f32"
    )]
    fn rest_diameter(&self, i: usize) -> f32 {
        if i < 7 {
            return 0.6;
        }
        if i < BLADE_START {
            return 1.1;
        }
        if i >= LIP_START {
            return 1.5;
        }
        let t = 1.1 * PI * (self.tongue_index - i as f32) / (TIP_START - BLADE_START) as f32;
        let fixed = 2.0 + (self.tongue_diameter - 2.0) / 1.5;
        let mut curve = (1.5 - fixed + GRID_OFFSET) * cos(t);
        if i == BLADE_START - 2 || i == LIP_START - 1 {
            curve *= 0.8;
        }
        if i == BLADE_START || i == LIP_START - 2 {
            curve *= 0.94;
        }
        1.5 - curve
    }

    /// Target shape: tongue rest shape, then every live constriction carved
    /// in with a raised-cosine shoulder.
    fn compute_targets(&mut self) {
        self.shape_rest();
        let slots = self.slots;
        for s in slots.iter().flatten().filter(|s| s.alive) {
            self.carve(s.c);
        }
    }

    /// Sets the target to the rest shape, warped onto the cells.
    ///
    /// The rest shape is smooth, so linear interpolation between native
    /// cells is enough.
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        clippy::cast_precision_loss,
        reason = "i is less than N = 44 and x is clamped to 0..N - 1, so all casts are exact"
    )]
    fn shape_rest(&mut self) {
        let native: [f32; N] = core::array::from_fn(|i| self.rest_diameter(i));
        if self.warp.is_neutral() {
            self.target = native;
            return;
        }

        for (i, target) in self.target.iter_mut().enumerate() {
            let x = self.warp.to_native(i as f32).clamp(0.0, (N - 1) as f32);
            let k = x as usize;
            let next = native[(k + 1).min(N - 1)];
            *target = lerp(native[k], next, x - k as f32);
        }
    }

    /// Carves constriction `c` into the target.
    ///
    /// The shoulder width comes from the native position. The centre is the
    /// warped cell position, so closures stay closed under any warp.
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_possible_wrap,
        clippy::cast_precision_loss,
        clippy::cast_sign_loss,
        reason = "index is in 2..44 and j is in 0..44 (both checked before use), so all casts are exact"
    )]
    fn carve(&mut self, c: Constriction) {
        let d = (c.diameter - 0.3).max(0.0);
        if !(2.0..N as f32).contains(&c.index) || d >= 3.0 {
            return;
        }

        let width = if c.index < 25.0 {
            10.0
        } else if c.index >= TIP_START as f32 {
            5.0
        } else {
            10.0 - 5.0 * (c.index - 25.0) / (TIP_START as f32 - 25.0)
        };
        let index = self.warp.to_cell(c.index);
        let centre = (index + 0.5) as i32;
        let reach = width as i32 + 2;
        for k in -reach..=reach {
            let j = centre + k;
            if !(0..N as i32).contains(&j) {
                continue;
            }

            let j = j as usize;
            let rel = (j as f32 - index).abs() - 0.5;
            let shrink = if rel <= 0.0 {
                0.0
            } else if rel > width {
                1.0
            } else {
                0.5 * (1.0 - cos(PI * rel / width))
            };
            if d < self.target[j] {
                self.target[j] = d + (self.target[j] - d) * shrink;
            }
        }
    }

    /// Per-block articulation update: move the tract towards its target,
    /// fire release bursts, update reflection coefficients.
    #[expect(
        clippy::cast_precision_loss,
        reason = "cell offsets are less than N = 44, so they are exact in f32"
    )]
    pub(crate) fn update_block(&mut self, dt: f32) {
        // Fricative envelopes; free slots whose noise has faded out.
        let ramp = dt / FRICATIVE_ATTACK;
        for slot in &mut self.slots {
            if let Some(s) = slot {
                if s.alive {
                    s.fricative = (s.fricative + ramp).min(1.0);
                } else {
                    s.fricative -= ramp;
                    if s.fricative <= 0.0 {
                        *slot = None;
                    }
                }
            }
        }

        self.compute_targets();

        let amount = dt * self.movement_speed;
        let mut obstruction = None;
        for i in 0..N {
            if self.diameter[i] <= 0.0 {
                obstruction = Some(i);
            }
            // The back of the tract moves slower than the tip and lips.
            let slow_return = if i < NOSE_START {
                0.6
            } else if i >= TIP_START {
                1.0
            } else {
                0.6 + 0.4 * (i - NOSE_START) as f32 / (TIP_START - NOSE_START) as f32
            };
            self.diameter[i] = move_towards(
                self.diameter[i],
                self.target[i],
                slow_return * amount,
                2.0 * amount,
            );
        }
        // Releasing a closure with the velum shut makes a plosive burst.
        if let (Some(pos), None) = (self.last_obstruction, obstruction)
            && self.nose_diameter[0] < 0.223
        {
            self.add_transient(pos);
        }
        self.last_obstruction = obstruction;

        self.nose_diameter[0] = move_towards(
            self.nose_diameter[0],
            self.velum_target,
            amount * 0.25,
            amount * 0.1,
        );

        self.calculate_reflections();
    }

    /// Starts a plosive burst at cell `position`.
    ///
    /// The burst replaces the one with the fewest steps left.
    fn add_transient(&mut self, position: usize) {
        let life = self.transient_life;
        let slot = self
            .transients
            .iter_mut()
            .min_by_key(|t| t.steps_left)
            .expect("MAX_TRANSIENTS > 0");
        *slot = Transient {
            position,
            amplitude: 0.3,
            steps_left: life,
        };
    }

    /// Computes the nasal reflection coefficients from the nasal diameters.
    ///
    /// Each cell area has a floor of `1e-6`, so no division by zero occurs.
    fn calculate_nose_reflections(&mut self) {
        let mut a = [0.0; NOSE_LEN];
        for (a, d) in a.iter_mut().zip(&self.nose_diameter) {
            *a = (d * d).max(1e-6);
        }
        for i in 1..NOSE_LEN {
            self.nose_reflection[i] = (a[i - 1] - a[i]) / (a[i - 1] + a[i]);
        }
    }

    /// Moves the end-of-block reflection coefficients to the start of the block.
    ///
    /// Then the function computes new coefficients from the oral diameters and
    /// the velum. If the area sum is near zero, the coefficient is 1.
    fn calculate_reflections(&mut self) {
        let mut a = [0.0; N];
        for (a, d) in a.iter_mut().zip(&self.diameter) {
            *a = d * d;
        }
        for i in 1..N {
            self.reflection[i] = self.new_reflection[i];
            let sum = a[i - 1] + a[i];
            self.new_reflection[i] = if sum.abs() > 1e-6 {
                (a[i - 1] - a[i]) / sum
            } else {
                1.0
            };
        }

        self.reflection_left = self.new_reflection_left;
        self.reflection_right = self.new_reflection_right;
        self.reflection_nose = self.new_reflection_nose;
        let velum = self.nose_diameter[0] * self.nose_diameter[0];
        let a0 = a[self.velum_cell];
        let a1 = a[self.velum_cell + 1];
        let sum = a0 + a1 + velum;
        if sum.abs() > 1e-6 {
            self.new_reflection_left = (2.0 * a0 - sum) / sum;
            self.new_reflection_right = (2.0 * a1 - sum) / sum;
            self.new_reflection_nose = (2.0 * velum - sum) / sum;
        } else {
            self.new_reflection_left = 1.0;
            self.new_reflection_right = 1.0;
            self.new_reflection_nose = 1.0;
        }
    }

    /// One waveguide step. `frication` is band-passed noise already scaled by
    /// the glottal noise modulator. Returns lip plus nostril output.
    pub(crate) fn step(&mut self, glottal: f32, frication: f32, lambda: f32) -> f32 {
        // Plosive bursts.
        for t in &mut self.transients {
            if t.steps_left > 0 {
                self.right[t.position] += t.amplitude * 0.5;
                self.left[t.position] += t.amplitude * 0.5;
                t.amplitude *= self.transient_decay;
                t.steps_left -= 1;
            }
        }

        // Turbulence at each constriction.
        for k in 0..MAX_CONSTRICTIONS {
            if let Some(s) = self.slots[k]
                && s.fricative > 0.0
            {
                let index = self.warp.to_cell(s.c.index);
                self.add_turbulence(0.66 * frication * s.fricative, index, s.c.diameter);
            }
        }

        self.junction_right[0] = self.left[0] * GLOTTAL_REFLECTION + glottal;
        self.junction_left[N] = self.right[N - 1] * LIP_REFLECTION;

        for i in 1..N {
            let r = lerp(self.reflection[i], self.new_reflection[i], lambda);
            let w = r * (self.right[i - 1] + self.left[i]);
            self.junction_right[i] = self.right[i - 1] - w;
            self.junction_left[i] = self.left[i] + w;
        }

        // Three-way junction at the velum.
        let i = self.velum_cell;
        let r = lerp(self.reflection_left, self.new_reflection_left, lambda);
        self.junction_left[i] =
            r * self.right[i - 1] + (1.0 + r) * (self.nose_left[0] + self.left[i]);
        let r = lerp(self.reflection_right, self.new_reflection_right, lambda);
        self.junction_right[i] =
            r * self.left[i] + (1.0 + r) * (self.right[i - 1] + self.nose_left[0]);
        let r = lerp(self.reflection_nose, self.new_reflection_nose, lambda);
        self.nose_junction_right[0] =
            r * self.nose_left[0] + (1.0 + r) * (self.left[i] + self.right[i - 1]);

        for i in 0..N {
            self.right[i] = self.junction_right[i] * self.damping;
            self.left[i] = self.junction_left[i + 1] * self.damping;
            let amp = (self.right[i] + self.left[i]).abs();
            self.max_amplitude[i] = (self.max_amplitude[i] * 0.9999).max(amp);
        }
        let lips = self.right[N - 1];

        self.nose_junction_left[NOSE_LEN] = self.nose_right[NOSE_LEN - 1] * LIP_REFLECTION;
        for i in 1..NOSE_LEN {
            let w = self.nose_reflection[i] * (self.nose_right[i - 1] + self.nose_left[i]);
            self.nose_junction_right[i] = self.nose_right[i - 1] - w;
            self.nose_junction_left[i] = self.nose_left[i] + w;
        }
        for i in 0..NOSE_LEN {
            self.nose_right[i] = self.nose_junction_right[i];
            self.nose_left[i] = self.nose_junction_left[i + 1];
            let amp = (self.nose_right[i] + self.nose_left[i]).abs();
            self.nose_max_amplitude[i] = (self.nose_max_amplitude[i] * 0.9999).max(amp);
        }
        let nose = self.nose_right[NOSE_LEN - 1];

        lips + nose
    }

    /// Adds frication `noise` after the constriction at `index` with `diameter`.
    ///
    /// The fractional part of `index` splits the noise between the next two
    /// cells. The gain is 0 at a diameter of 0.3 or less, 1 from about 0.33 to
    /// 0.575, and 0 at 0.7 or more.
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        clippy::cast_precision_loss,
        reason = "index is in 2..=44 (checked above), so the cast gives its cell and is exact back in f32"
    )]
    fn add_turbulence(&mut self, noise: f32, index: f32, diameter: f32) {
        if !(2.0..=N as f32).contains(&index) || diameter <= 0.0 {
            return;
        }
        let i = index as usize;
        let delta = index - i as f32;
        let thinness = (8.0 * (0.7 - diameter)).clamp(0.0, 1.0);
        let openness = (30.0 * (diameter - 0.3)).clamp(0.0, 1.0);
        let n0 = noise * (1.0 - delta) * thinness * openness;
        let n1 = noise * delta * thinness * openness;
        if i + 1 < N {
            self.right[i + 1] += n0 * 0.5;
            self.left[i + 1] += n0 * 0.5;
        }
        if i + 2 < N {
            self.right[i + 2] += n1 * 0.5;
            self.left[i + 2] += n1 * 0.5;
        }
    }
}

/// Returns `c` with finite values in the valid ranges.
///
/// The index goes to `0..=N`; a non-finite index becomes 0. The diameter goes
/// to `-1..=5`; a non-finite diameter becomes 5, which has no effect.
fn sanitize(c: Constriction) -> Constriction {
    #[expect(clippy::cast_precision_loss, reason = "N = 44 is exact in f32")]
    let index = if c.index.is_finite() {
        c.index.clamp(0.0, N as f32)
    } else {
        0.0
    };
    let diameter = if c.diameter.is_finite() {
        c.diameter.clamp(-1.0, 5.0)
    } else {
        5.0
    };
    Constriction { index, diameter }
}
