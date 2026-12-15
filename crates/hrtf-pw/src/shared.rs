//! State shared between the RT thread and the non-RT threads: relaxed atomics only on
//! the RT side (no locks). Non-RT threads poll them for logging and `status`.

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};

#[derive(Debug, Default)]
pub struct Shared {
    /// Requested bypass (control socket / config default).
    pub bypass: AtomicBool,
    /// Bumped by the main thread on every negotiated format change.
    pub format_gen: AtomicU64,
    /// Generation of the engine currently running on the RT thread (0 = none).
    pub active_gen: AtomicU64,
    /// The active engine hit a fatal core fault: forced bypass until rebuilt.
    pub fatal: AtomicBool,
    pub fatal_events: AtomicU64,
    /// Output is (partly) dry right now: bypass, fatal, or a fade in progress.
    pub dry_active: AtomicBool,
    pub cycles: AtomicU64,
    /// Cycles with no capture buffer (input under-run) / no playback buffer.
    pub no_input: AtomicU64,
    pub no_output: AtomicU64,
    /// Cycles with no engine matching the negotiated format: plain passthrough
    /// (first two channels / mono duplicated), reported loudly.
    pub transitional: AtomicU64,
    /// Cycles larger than the preallocated maximum quantum: output muted.
    pub oversize: AtomicU64,
    pub swaps: AtomicU64,
    pub quantum_changes: AtomicU64,
    pub quantum: AtomicU32,
    /// Block-adapter latency at the current quantum (samples).
    pub adapter_latency: AtomicU32,
    pub block: AtomicU32,
    /// Graph clock rate seen by the RT thread.
    pub graph_rate: AtomicU32,
    /// Rate the active engine was built for.
    pub engine_rate: AtomicU32,
    /// DSP time accounting (ns): sum and count since start, max since last `take_max`.
    pub dsp_ns_sum: AtomicU64,
    pub dsp_cycles: AtomicU64,
    pub dsp_ns_max: AtomicU64,
    /// Sum of graph cycle periods (ns) over the same cycles (for a load figure).
    pub period_ns_sum: AtomicU64,
    /// `layout = "auto"` (D-250): what the active engine takes the content for
    /// (`hrtf_core::Detected::code`; 0 = the engine is not an auto engine).
    pub detected: AtomicU32,
    /// Mode changes of the auto engine since it was built.
    pub auto_transitions: AtomicU64,
    /// Main-loop hint for the auto engine: no stream is linked to the sink (D-251).
    pub no_streams: AtomicBool,
}

/// Plain copy of the counters.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Counters {
    pub bypass: bool,
    pub fatal: bool,
    pub dry_active: bool,
    pub format_gen: u64,
    pub active_gen: u64,
    pub fatal_events: u64,
    pub cycles: u64,
    pub no_input: u64,
    pub no_output: u64,
    pub transitional: u64,
    pub oversize: u64,
    pub swaps: u64,
    pub quantum_changes: u64,
    pub quantum: u32,
    pub adapter_latency: u32,
    pub block: u32,
    pub graph_rate: u32,
    pub engine_rate: u32,
    pub dsp_ns_sum: u64,
    pub dsp_cycles: u64,
    pub period_ns_sum: u64,
    pub detected: u32,
    pub auto_transitions: u64,
}

impl Shared {
    #[inline]
    pub fn bump(c: &AtomicU64) {
        c.fetch_add(1, Ordering::Relaxed);
    }

    pub fn counters(&self) -> Counters {
        let r = Ordering::Relaxed;
        Counters {
            bypass: self.bypass.load(r),
            fatal: self.fatal.load(r),
            dry_active: self.dry_active.load(r),
            format_gen: self.format_gen.load(r),
            active_gen: self.active_gen.load(r),
            fatal_events: self.fatal_events.load(r),
            cycles: self.cycles.load(r),
            no_input: self.no_input.load(r),
            no_output: self.no_output.load(r),
            transitional: self.transitional.load(r),
            oversize: self.oversize.load(r),
            swaps: self.swaps.load(r),
            quantum_changes: self.quantum_changes.load(r),
            quantum: self.quantum.load(r),
            adapter_latency: self.adapter_latency.load(r),
            block: self.block.load(r),
            graph_rate: self.graph_rate.load(r),
            engine_rate: self.engine_rate.load(r),
            dsp_ns_sum: self.dsp_ns_sum.load(r),
            dsp_cycles: self.dsp_cycles.load(r),
            period_ns_sum: self.period_ns_sum.load(r),
            detected: self.detected.load(r),
            auto_transitions: self.auto_transitions.load(r),
        }
    }

    /// Worst DSP time of one cycle since the last call (ns), and reset it.
    pub fn take_max(&self) -> u64 {
        self.dsp_ns_max.swap(0, Ordering::Relaxed)
    }
}

/// Minimal flat JSON object writer (string / number / bool values only).
#[derive(Default)]
pub struct JsonObj {
    s: String,
}

impl JsonObj {
    fn key(&mut self, k: &str) {
        self.s.push(if self.s.is_empty() { '{' } else { ',' });
        self.s.push('"');
        self.s.push_str(k);
        self.s.push_str("\":");
    }
    pub fn str(&mut self, k: &str, v: &str) -> &mut Self {
        self.key(k);
        self.s.push('"');
        for c in v.chars() {
            match c {
                '"' => self.s.push_str("\\\""),
                '\\' => self.s.push_str("\\\\"),
                '\n' => self.s.push_str("\\n"),
                c if (c as u32) < 0x20 => self.s.push(' '),
                c => self.s.push(c),
            }
        }
        self.s.push('"');
        self
    }
    pub fn num<T: std::fmt::Display>(&mut self, k: &str, v: T) -> &mut Self {
        self.key(k);
        self.s.push_str(&v.to_string());
        self
    }
    pub fn float(&mut self, k: &str, v: f64) -> &mut Self {
        self.key(k);
        if v.is_finite() {
            self.s.push_str(&format!("{v:.4}"));
        } else {
            self.s.push_str("null");
        }
        self
    }
    pub fn bool(&mut self, k: &str, v: bool) -> &mut Self {
        self.key(k);
        self.s.push_str(if v { "true" } else { "false" });
        self
    }
    pub fn finish(&mut self) -> String {
        if self.s.is_empty() {
            self.s.push('{');
        }
        self.s.push('}');
        std::mem::take(&mut self.s)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn json_flat() {
        let s = JsonObj::default()
            .str("a", "x\"y")
            .num("n", 3)
            .bool("b", true)
            .float("f", f64::NAN)
            .finish();
        assert_eq!(s, r#"{"a":"x\"y","n":3,"b":true,"f":null}"#);
    }
}
