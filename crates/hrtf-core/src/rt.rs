//! Real-time thread helpers.
//!
//! # Denormals (L1)
//! Subnormal f32 operands can cost ~100x per operation on x86 (microcode assist). The
//! convolution never decays into subnormals by itself (FIR; f64 IIR states are flushed
//! below 1e-30), but subnormal INPUT samples (a fading stream, a sloppy producer) would
//! hit the FFTs and MACs. The host calls [`enable_ftz_daz`] ONCE on its audio thread
//! before the first `process()` (and may restore the previous state with
//! [`restore`] when the thread leaves real-time duty):
//! * x86_64: MXCSR FTZ (bit 15, results flushed to zero) + DAZ (bit 6, subnormal inputs
//!   read as zero). SSE/AVX only; the renderer has no x87 code.
//! * other targets: no-op (returns a state that `restore` ignores).
//!
//! The setting is per thread. It changes results only for values below ~1.2e-38
//! (f32 min normal), i.e. < -758 dBFS: inaudible and far below the null-test gate.
//! `process()` does not set it itself: changing the thread FP mode behind the host's
//! back is the host's decision (the PipeWire node, M2, will call it in its RT thread init).

/// Opaque previous floating-point control state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FpState(u32);

const FTZ: u32 = 1 << 15;
const DAZ: u32 = 1 << 6;

#[cfg(target_arch = "x86_64")]
fn get_mxcsr() -> u32 {
    let mut v: u32 = 0;
    // SAFETY: stmxcsr writes 4 bytes to the given valid, aligned stack location.
    unsafe {
        core::arch::asm!("stmxcsr [{}]", in(reg) &mut v, options(nostack, preserves_flags));
    }
    v
}

#[cfg(target_arch = "x86_64")]
fn set_mxcsr(v: u32) {
    // SAFETY: ldmxcsr reads 4 bytes from a valid location; only FTZ/DAZ (and bits the
    // caller previously read back) are ever written, so no FP exception is unmasked.
    unsafe {
        core::arch::asm!("ldmxcsr [{}]", in(reg) &v, options(nostack, readonly, preserves_flags));
    }
}

/// Set flush-to-zero and denormals-are-zero for the CALLING thread. Returns the
/// previous state for [`restore`]. Real-time safe (two instructions).
pub fn enable_ftz_daz() -> FpState {
    #[cfg(target_arch = "x86_64")]
    {
        let old = get_mxcsr();
        set_mxcsr(old | FTZ | DAZ);
        FpState(old)
    }
    #[cfg(not(target_arch = "x86_64"))]
    {
        FpState(0)
    }
}

/// Restore a state returned by [`enable_ftz_daz`] on the same thread.
pub fn restore(state: FpState) {
    #[cfg(target_arch = "x86_64")]
    set_mxcsr(state.0);
    #[cfg(not(target_arch = "x86_64"))]
    let _ = state;
}

/// True if FTZ and DAZ are both active on the calling thread (always false off x86_64).
pub fn ftz_daz_active() -> bool {
    #[cfg(target_arch = "x86_64")]
    {
        get_mxcsr() & (FTZ | DAZ) == (FTZ | DAZ)
    }
    #[cfg(not(target_arch = "x86_64"))]
    {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[cfg(target_arch = "x86_64")]
    fn ftz_daz_flushes_and_restores() {
        let tiny = std::hint::black_box(1.0e-39f32); // subnormal
        assert!(tiny.is_subnormal());
        let before = ftz_daz_active();
        let st = enable_ftz_daz();
        assert!(ftz_daz_active());
        // DAZ: subnormal operand reads as 0; FTZ: subnormal result flushed.
        let y = std::hint::black_box(tiny) * std::hint::black_box(1.0f32);
        assert_eq!(y, 0.0);
        let z = std::hint::black_box(1.0e-30f32) * std::hint::black_box(1.0e-10f32);
        assert_eq!(z, 0.0);
        restore(st);
        assert_eq!(ftz_daz_active(), before);
        let y = std::hint::black_box(tiny) * std::hint::black_box(1.0f32);
        assert!(y.is_subnormal());
    }
}
