//! Noise sources: white noise, a band-pass biquad, and 1-D simplex noise
//! for the slow, organic pitch and tenseness wobble.

use crate::math::{cos, floor_i64, sin};
use core::f32::consts::PI;

/// Xorshift32 white noise. Small, fast and seedable, no allocation.
#[derive(Clone, Debug)]
pub(crate) struct Rng(u32);

impl Rng {
    /// Makes a generator from `seed`. A zero seed becomes a fixed non-zero seed.
    pub(crate) fn new(seed: u32) -> Self {
        // Zero is a fixed point of xorshift.
        Self(if seed == 0 { 0x9E37_79B9 } else { seed })
    }

    /// Returns the next 32-bit value and advances the state.
    pub(crate) fn next_u32(&mut self) -> u32 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.0 = x;
        x
    }

    /// Uniform white noise in `[-1, 1)`.
    #[expect(
        clippy::cast_precision_loss,
        reason = "the value has 24 bits, so it is exact in the f32 mantissa"
    )]
    pub(crate) fn bipolar(&mut self) -> f32 {
        // 24 high bits map exactly onto the f32 mantissa.
        (self.next_u32() >> 8) as f32 * (2.0 / 16_777_216.0) - 1.0
    }
}

/// Constant-peak-gain band-pass biquad (RBJ cookbook).
#[derive(Clone, Debug)]
pub(crate) struct BandPass {
    /// Feedforward gain of the current input, normalized by a0. b2 is -b0 and b1 is 0.
    b0: f32,
    /// Feedback gain of the last output, normalized by a0.
    a1: f32,
    /// Feedback gain of the output two samples ago, normalized by a0.
    a2: f32,
    /// The last input.
    x1: f32,
    /// The input two samples ago.
    x2: f32,
    /// The last output.
    y1: f32,
    /// The output two samples ago.
    y2: f32,
}

impl BandPass {
    /// Makes a filter with center frequency `f0` in Hz and quality `q`.
    ///
    /// `sample_rate` is in Hz. The state starts at zero.
    pub(crate) fn new(f0: f32, q: f32, sample_rate: f32) -> Self {
        let mut filter = Self {
            b0: 0.0,
            a1: 0.0,
            a2: 0.0,
            x1: 0.0,
            x2: 0.0,
            y1: 0.0,
            y2: 0.0,
        };
        filter.tune(f0, q, sample_rate);
        filter
    }

    /// Sets the coefficients for center frequency `f0` and quality `q` at
    /// `sample_rate`, all in Hz. The state stays, so a running signal does
    /// not click.
    pub(crate) fn tune(&mut self, f0: f32, q: f32, sample_rate: f32) {
        let w0 = 2.0 * PI * f0 / sample_rate;
        let alpha = sin(w0) / (2.0 * q);
        let a0 = 1.0 + alpha;
        self.b0 = alpha / a0;
        self.a1 = -2.0 * cos(w0) / a0;
        self.a2 = (1.0 - alpha) / a0;
    }

    /// Filters one input sample and returns one output sample.
    pub(crate) fn process(&mut self, x: f32) -> f32 {
        // b1 = 0, b2 = -b0
        let y = self.b0 * (x - self.x2) - self.a1 * self.y1 - self.a2 * self.y2;
        self.x2 = self.x1;
        self.x1 = x;
        self.y2 = self.y1;
        self.y1 = y;
        y
    }

    /// Sets the filter state to zero. The coefficients stay.
    pub(crate) fn reset(&mut self) {
        self.x1 = 0.0;
        self.x2 = 0.0;
        self.y1 = 0.0;
        self.y2 = 0.0;
    }
}

/// 1-D simplex noise (after Stefan Gustavson), output roughly in `[-1, 1]`.
#[derive(Clone, Debug)]
pub(crate) struct Simplex {
    /// A random permutation of 0..=255. It hashes the lattice points.
    perm: [u8; 256],
}

impl Simplex {
    /// Makes a noise source with a permutation that `rng` shuffles (Fisher-Yates).
    pub(crate) fn new(rng: &mut Rng) -> Self {
        let mut perm = [0u8; 256];
        for (p, i) in perm.iter_mut().zip(0u8..=255) {
            *p = i;
        }

        for i in (1..256u32).rev() {
            let j = rng.next_u32() % (i + 1);
            perm.swap(i as usize, j as usize);
        }

        Self { perm }
    }

    /// Returns the gradient for `hash` times `x`. The gradient is ±1 to ±8.
    fn grad(hash: u8, x: f32) -> f32 {
        let h = hash & 15;
        let g = 1.0 + f32::from(h & 7);
        if h & 8 == 0 { g * x } else { -g * x }
    }

    /// Returns the noise value at position `x`, roughly from -1 to 1.
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        clippy::cast_precision_loss,
        reason = "`& 255` keeps the index in 0..=255; the floor is far below 2^53; the fraction is in 0..1"
    )]
    pub(crate) fn sample(&self, x: f64) -> f32 {
        let i0 = floor_i64(x);
        let x0 = (x - i0 as f64) as f32;
        let x1 = x0 - 1.0;
        let h0 = self.perm[(i0 & 255) as usize];
        let h1 = self.perm[((i0 + 1) & 255) as usize];
        let t0 = 1.0 - x0 * x0;
        let t1 = 1.0 - x1 * x1;
        let n0 = t0 * t0 * t0 * t0 * Self::grad(h0, x0);
        let n1 = t1 * t1 * t1 * t1 * Self::grad(h1, x1);
        0.395 * (n0 + n1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn white_noise_is_bipolar_and_centred() {
        let mut rng = Rng::new(1);
        let mut sum = 0.0f64;
        for _ in 0..100_000 {
            let x = rng.bipolar();
            assert!((-1.0..1.0).contains(&x));
            sum += f64::from(x);
        }
        assert!((sum / 100_000.0).abs() < 0.01);
    }

    #[test]
    fn simplex_is_bounded_and_continuous() {
        let s = Simplex::new(&mut Rng::new(7));
        let mut prev = s.sample(0.0);
        for i in 1..20_000 {
            let v = s.sample(f64::from(i) * 0.001);
            assert!(v.abs() <= 1.0, "{v}");
            assert!((v - prev).abs() < 0.05, "jump at {i}");
            prev = v;
        }
    }
}
