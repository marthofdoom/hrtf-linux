//! Block-size adaption between the PipeWire quantum `q` (any size, may change at run
//! time) and the core's fixed block `B`. Real-time safe: all buffers are allocated in
//! [`BlockAdapter::new`]; `run` only copies.
//!
//! # Latency
//! The adapter adds `P = B - gcd(q, B)` samples, the minimum for a constant-latency
//! FIFO: after `n` input samples the core has produced `B * floor(n / B)`, so the
//! output side needs a prime of `max(n mod B) = B - gcd(q, B)` samples to never run dry.
//! * `q` a multiple of `B` (e.g. q = 128/256/1024 with B = 128): `P = 0`; the core runs
//!   `q / B` times directly on the PipeWire buffers (no FIFO copy).
//! * `q < B` (q = 64, B = 128): `P = 64`. `q` not a power of two (q = 100, B = 128):
//!   `P = 124`.
//!
//! # Quantum change
//! A new `q` re-primes the FIFOs (pending input < B samples and queued output dropped,
//! `P` zeros inserted): a short discontinuity, counted in `quantum_changes`. Between
//! multiples of `B` nothing is pending or queued, so nothing is dropped.

/// Output lanes per block: wet L, wet R, dry L, dry R (dry = bypass signal, kept
/// time-aligned with the wet one so bypass and fades are sample-aligned).
pub const LANES: usize = 4;
/// Most input planes the adapter takes.
pub const MAX_PLANES: usize = 16;

/// The block processor the adapter drives (the renderer + dry path, or a test fake).
pub trait BlockDsp {
    fn block(&self) -> usize;
    /// `inputs[c]` has len B; every `out` lane has len B.
    fn process_block(&mut self, inputs: &[&[f32]], out: [&mut [f32]; LANES]);
}

/// A zeroed buffer whose pages are really written (malloc + write, not calloc's lazy
/// zero pages), so the RT thread never takes a first-touch page fault on it.
pub fn touched(n: usize) -> Vec<f32> {
    let mut v = Vec::with_capacity(n);
    v.resize(n, 0.0);
    std::hint::black_box(&mut v);
    v
}

pub fn gcd(mut a: usize, mut b: usize) -> usize {
    while b != 0 {
        let t = a % b;
        a = b;
        b = t;
    }
    a
}

/// Adapter latency for quantum `q` and block `b`.
pub fn added_latency(q: usize, b: usize) -> usize {
    if q == 0 {
        0
    } else {
        b - gcd(q, b)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AdaptError {
    /// More frames than preallocated for, or wrong plane count.
    Oversize,
}

pub struct BlockAdapter {
    b: usize,
    ch: usize,
    max_q: usize,
    in_stride: usize,
    inbuf: Vec<f32>,
    in_len: usize,
    out_stride: usize,
    outbuf: Vec<f32>,
    out_len: usize,
    quantum: usize,
    prime: usize,
    quantum_changes: u64,
}

impl BlockAdapter {
    /// `ch` input planes, block `b`, largest quantum `max_q`.
    pub fn new(ch: usize, b: usize, max_q: usize) -> Self {
        assert!(b > 0 && ch <= MAX_PLANES && max_q > 0);
        let in_stride = max_q + b;
        let out_stride = max_q + 2 * b;
        BlockAdapter {
            b,
            ch,
            max_q,
            in_stride,
            inbuf: touched(ch.max(1) * in_stride),
            in_len: 0,
            out_stride,
            outbuf: touched(LANES * out_stride),
            out_len: 0,
            quantum: 0,
            prime: 0,
            quantum_changes: 0,
        }
    }

    pub fn channels(&self) -> usize {
        self.ch
    }
    pub fn max_quantum(&self) -> usize {
        self.max_q
    }
    /// Current quantum (0 before the first call).
    pub fn quantum(&self) -> usize {
        self.quantum
    }
    /// Added latency in samples at the current quantum.
    pub fn latency(&self) -> usize {
        self.prime
    }
    pub fn quantum_changes(&self) -> u64 {
        self.quantum_changes
    }

    /// Forget the quantum, FIFO contents and counters (setup thread / tests).
    pub fn reset(&mut self) {
        self.quantum = 0;
        self.prime = 0;
        self.in_len = 0;
        self.out_len = 0;
        self.quantum_changes = 0;
    }

    fn reprime(&mut self, q: usize) {
        if self.quantum != 0 {
            self.quantum_changes += 1;
        }
        self.quantum = q;
        self.prime = added_latency(q, self.b);
        self.in_len = 0;
        self.out_len = self.prime;
        for lane in self.outbuf.chunks_mut(self.out_stride) {
            lane[..self.prime].fill(0.0);
        }
    }

    /// Process one PipeWire cycle: `inputs[c]` has `frames` samples; every `out` lane
    /// receives `frames` samples, delayed by [`Self::latency`].
    pub fn run<D: BlockDsp>(
        &mut self,
        dsp: &mut D,
        inputs: &[&[f32]],
        frames: usize,
        out: [&mut [f32]; LANES],
    ) -> Result<(), AdaptError> {
        if frames > self.max_q
            || inputs.len() != self.ch
            || inputs.iter().any(|x| x.len() < frames)
            || out.iter().any(|x| x.len() < frames)
        {
            return Err(AdaptError::Oversize);
        }
        if frames == 0 {
            return Ok(());
        }
        if frames != self.quantum {
            self.reprime(frames);
        }
        let b = self.b;
        if self.in_len == 0 && self.out_len == 0 && frames.is_multiple_of(b) {
            // Fast path: q multiple of B, nothing queued: run on the buffers directly.
            let [o0, o1, o2, o3] = out;
            for k in 0..frames / b {
                let r = k * b..(k + 1) * b;
                let mut refs: [&[f32]; MAX_PLANES] = [&[]; MAX_PLANES];
                for (dst, x) in refs.iter_mut().zip(inputs) {
                    *dst = &x[r.clone()];
                }
                dsp.process_block(
                    &refs[..self.ch],
                    [
                        &mut o0[r.clone()],
                        &mut o1[r.clone()],
                        &mut o2[r.clone()],
                        &mut o3[r.clone()],
                    ],
                );
            }
            return Ok(());
        }
        // FIFO path. Append the input.
        for (c, x) in inputs.iter().enumerate() {
            let base = c * self.in_stride + self.in_len;
            self.inbuf[base..base + frames].copy_from_slice(&x[..frames]);
        }
        let total = self.in_len + frames;
        let nblk = total / b;
        {
            let BlockAdapter {
                inbuf,
                outbuf,
                in_stride,
                out_stride,
                out_len,
                ch,
                ..
            } = self;
            for k in 0..nblk {
                let mut refs: [&[f32]; MAX_PLANES] = [&[]; MAX_PLANES];
                for (c, dst) in refs.iter_mut().enumerate().take(*ch) {
                    let s = c * *in_stride + k * b;
                    *dst = &inbuf[s..s + b];
                }
                let mut lanes = outbuf.chunks_mut(*out_stride);
                let mut lane = || {
                    let l = lanes.next().unwrap_or_default();
                    &mut l[*out_len..*out_len + b]
                };
                let o = [lane(), lane(), lane(), lane()];
                dsp.process_block(&refs[..*ch], o);
                *out_len += b;
            }
        }
        // Keep the remainder (< B) of the input.
        let rem = total - nblk * b;
        if nblk > 0 && rem > 0 {
            for c in 0..self.ch {
                let base = c * self.in_stride;
                self.inbuf.copy_within(base + nblk * b..base + total, base);
            }
        }
        self.in_len = rem;
        // Read `frames` (always available: out_len + in_len == prime + frames here and
        // in_len <= prime, see module docs).
        let avail = self.out_len.min(frames);
        for (l, o) in out.into_iter().enumerate() {
            let base = l * self.out_stride;
            o[..avail].copy_from_slice(&self.outbuf[base..base + avail]);
            o[avail..frames].fill(0.0);
            self.outbuf
                .copy_within(base + avail..base + self.out_len, base);
        }
        self.out_len -= avail;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Identity DSP with a block-alignment check: wet = in0/in1, dry = in0/in1 negated.
    struct Ident {
        b: usize,
        calls: usize,
    }
    impl BlockDsp for Ident {
        fn block(&self) -> usize {
            self.b
        }
        fn process_block(&mut self, inputs: &[&[f32]], out: [&mut [f32]; LANES]) {
            assert!(inputs.iter().all(|x| x.len() == self.b));
            self.calls += 1;
            let [a, b, c, d] = out;
            a.copy_from_slice(inputs[0]);
            b.copy_from_slice(inputs[1]);
            for (o, x) in c.iter_mut().zip(inputs[0]) {
                *o = -x;
            }
            for (o, x) in d.iter_mut().zip(inputs[1]) {
                *o = -x;
            }
        }
    }

    fn drive(b: usize, quanta: &[usize]) -> (Vec<f32>, Vec<f32>, Vec<(usize, usize)>) {
        let max_q = *quanta.iter().max().unwrap();
        let mut ad = BlockAdapter::new(2, b, max_q);
        let mut dsp = Ident { b, calls: 0 };
        let mut t = 0usize;
        let (mut y, mut d) = (Vec::new(), Vec::new());
        let mut lat = Vec::new();
        let mut o = vec![vec![0f32; max_q]; LANES];
        for &q in quanta {
            let x0: Vec<f32> = (t..t + q).map(|i| i as f32 + 1.0).collect();
            let x1: Vec<f32> = x0.iter().map(|v| v + 0.5).collect();
            let [o0, o1, o2, o3] = &mut o[..] else {
                unreachable!()
            };
            ad.run(&mut dsp, &[&x0, &x1], q, [o0, o1, o2, o3]).unwrap();
            y.extend_from_slice(&o[0][..q]);
            d.extend_from_slice(&o[2][..q]);
            assert_eq!(
                &o[1][..q]
                    .iter()
                    .map(|v| if *v == 0.0 { 0.0 } else { v - 0.5 })
                    .collect::<Vec<_>>(),
                &o[0][..q].to_vec()
            );
            lat.push((q, ad.latency()));
            t += q;
        }
        (y, d, lat)
    }

    #[test]
    fn latency_formula() {
        assert_eq!(added_latency(128, 128), 0);
        assert_eq!(added_latency(1024, 128), 0);
        assert_eq!(added_latency(64, 128), 64);
        assert_eq!(added_latency(32, 128), 96);
        assert_eq!(added_latency(100, 128), 124);
        assert_eq!(added_latency(192, 128), 64);
    }

    #[test]
    fn constant_latency_any_fixed_quantum() {
        for b in [64usize, 128] {
            for q in [16usize, 32, 48, 64, 100, 128, 192, 256, 1000, 1024] {
                let (y, d, lat) = drive(b, &vec![q; 40]);
                let p = lat[0].1;
                assert_eq!(p, added_latency(q, b));
                for (i, v) in y.iter().enumerate() {
                    let want = if i < p { 0.0 } else { (i - p) as f32 + 1.0 };
                    assert_eq!(*v, want, "b {b} q {q} i {i}");
                    assert_eq!(d[i], -want);
                }
            }
        }
    }

    #[test]
    fn quantum_change_reprimes_and_stays_consistent() {
        let qs: Vec<usize> = [64usize, 64, 256, 256, 100, 100, 100, 1024, 128, 32, 32]
            .iter()
            .flat_map(|&q| std::iter::repeat_n(q, 7))
            .collect();
        let (y, _, lat) = drive(128, &qs);
        // Within each constant-quantum run, the output is the input delayed by that
        // run's latency, except where a re-prime dropped pending data at the run start.
        let mut t = 0usize;
        let mut idx = 0;
        while idx < qs.len() {
            let q = qs[idx];
            let p = lat[idx].1;
            let run: usize = qs[idx..].iter().take_while(|&&x| x == q).count();
            // Last cycle of the run: steady state reached -> exact delayed copy.
            let s = t + (run - 1) * q;
            for (i, v) in y.iter().enumerate().skip(s).take(q) {
                let want = if i < p { 0.0 } else { (i - p) as f32 + 1.0 };
                assert_eq!(*v, want, "q {q} i {i}");
            }
            t += run * q;
            idx += run;
        }
    }

    #[test]
    fn fast_path_calls_per_block() {
        let mut ad = BlockAdapter::new(2, 128, 1024);
        let mut dsp = Ident { b: 128, calls: 0 };
        let x = vec![1f32; 1024];
        let mut o = vec![vec![0f32; 1024]; LANES];
        let [o0, o1, o2, o3] = &mut o[..] else {
            unreachable!()
        };
        ad.run(&mut dsp, &[&x, &x], 1024, [o0, o1, o2, o3]).unwrap();
        assert_eq!(dsp.calls, 8);
        assert_eq!(ad.latency(), 0);
        assert!(o[0].iter().all(|v| *v == 1.0));
    }

    #[test]
    fn oversize_is_an_error() {
        let mut ad = BlockAdapter::new(2, 128, 256);
        let mut dsp = Ident { b: 128, calls: 0 };
        let x = vec![0f32; 512];
        let mut o = vec![vec![0f32; 512]; LANES];
        let [o0, o1, o2, o3] = &mut o[..] else {
            unreachable!()
        };
        assert_eq!(
            ad.run(&mut dsp, &[&x, &x], 512, [o0, o1, o2, o3]),
            Err(AdaptError::Oversize)
        );
    }
}
