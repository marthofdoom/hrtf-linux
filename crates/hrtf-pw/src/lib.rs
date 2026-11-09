//! hrtf-pw: PipeWire node hosting hrtf-core (M2). The PipeWire glue lives in the
//! `hrtf-pw` binary (`main.rs`); everything here is PipeWire-independent and unit
//! tested: channel mapping, block adaption, engine (renderer + dry + fade), the RT
//! wrapper, the lock-free hand-over, config and the control socket.

pub mod adapter; // quantum <-> core block FIFO (zero-alloc), latency B - gcd(q, B)
pub mod chmap; // negotiated positions -> core layout plan (+ loud fold-down)
pub mod config; // hrtf.toml [hrtf] [render] [node]
pub mod control; // Unix control socket (status / bypass / reset)
pub mod engine; // one RT processing unit per negotiated format
pub mod lease; // lease counting + idle-exit rule (D-050)
pub mod mailbox; // single-slot lock-free Box hand-over
pub mod rt; // RT-thread state: swap, counters, emergency passthrough
pub mod shared; // atomics shared with non-RT threads, flat JSON
