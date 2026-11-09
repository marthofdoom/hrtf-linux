//! Deterministic test signals shared by nulltest and bench.

/// White noise in [-amp, amp] (xorshift64*), same generator as the core tests.
pub fn noise(n: usize, seed: u64, amp: f32) -> Vec<f32> {
    let mut s = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
    (0..n)
        .map(|_| {
            s ^= s >> 12;
            s ^= s << 25;
            s ^= s >> 27;
            let v = (s.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 11) as f64 / (1u64 << 53) as f64;
            ((v * 2.0 - 1.0) as f32) * amp
        })
        .collect()
}

/// Exponential sine sweep 20 Hz -> 20 kHz over `n` samples at `fs`.
pub fn sweep(n: usize, fs: f64, amp: f32) -> Vec<f32> {
    let (f0, f1) = (20.0f64, 20000.0f64);
    let t = n as f64 / fs;
    let k = (f1 / f0).ln();
    (0..n)
        .map(|i| {
            let ti = i as f64 / fs;
            let ph = 2.0 * std::f64::consts::PI * f0 * t / k * ((ti / t * k).exp() - 1.0);
            (ph.sin() as f32) * amp
        })
        .collect()
}
