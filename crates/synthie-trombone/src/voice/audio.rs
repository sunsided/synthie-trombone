//! Sample generation of [`Trombone`]: the internal model step, the
//! resampler, the DC blocker and the output gain.

use super::{BLOCK, Trombone};

impl Trombone {
    /// Output gain (default `1.0`).
    pub fn set_gain(&mut self, gain: f32) {
        if gain.is_finite() {
            self.gain = gain.max(0.0);
        }
    }

    /// One output sample.
    #[expect(
        clippy::cast_possible_truncation,
        reason = "frac is from 0 to 1 after the loop. f32 precision is enough for an interpolation weight."
    )]
    pub fn process(&mut self) -> f32 {
        while self.frac >= 1.0 {
            self.prev = self.cur;
            self.cur = self.internal_sample();
            self.frac -= 1.0;
        }

        let x = self.prev + (self.cur - self.prev) * self.frac as f32;
        self.frac += self.step;

        // DC blocker: the glottal flow derivative is not quite zero-mean.
        let y = x - self.dc_x + self.dc_r * self.dc_y;
        self.dc_x = x;
        self.dc_y = y;
        y * self.gain
    }

    /// Fill `out` with mono samples.
    pub fn render(&mut self, out: &mut [f32]) {
        for s in out {
            *s = self.process();
        }
    }

    /// One sample at the internal rate.
    ///
    /// At the start of each block, the tract size glides, and the glottis
    /// and the tract update their parameters. The tract runs two steps per call, at twice the internal
    /// rate. If the output is not finite, the waveguide and the glottis
    /// reset, and the sample is 0.
    fn internal_sample(&mut self) -> f32 {
        if self.block_pos == 0 {
            let dt = f32::from(BLOCK) / self.internal_rate;
            self.glide_shape(dt);
            self.glottis.update_block(dt, &self.simplex);
            self.tract.update_block(dt);
        }

        let lambda1 = f32::from(self.block_pos) / f32::from(BLOCK);
        let lambda2 = (f32::from(self.block_pos) + 0.5) / f32::from(BLOCK);
        self.block_pos = (self.block_pos + 1) % BLOCK;

        let glottal = self
            .glottis
            .step(lambda1, self.rng.bipolar(), &self.simplex);
        let frication = self.frication.process(self.rng.bipolar()) * self.glottis.noise_modulator();
        let out = self.tract.step(glottal, frication, lambda1)
            + self.tract.step(glottal, frication, lambda2);
        let out = out * 0.125;
        if out.is_finite() {
            out
        } else {
            // Never let a NaN circulate in the waveguide.
            self.tract.reset_waves();
            self.glottis.reset();
            0.0
        }
    }
}
