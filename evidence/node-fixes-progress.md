# Node/CLI review fixes (2026-11-03), decisions D-060..D-064

1. Idle rule: busy heuristic removed; leases only, one grace (lease.rs, main.rs timer). Tests use the real rule. DONE.
2. Lease inheritance: pre_exec clears CLOEXEC on the lease socket in the child (run.rs). Real-child tests + live. DONE.
3. Core loss: core error + stream Error/Unconnected listeners, exit 1, `status` pipewire/exiting, `run` readiness. Live (isolated PW). DONE.
4. No --target in run mode; verified in isolated PipeWire 1.4.2 + WirePlumber 0.5.8 (null sinks): output follows default. DONE.
5. Exiting flag: atomic close bit in Leases; `error: exiting`; run waits for old node to go, starts a fresh one, else plain. DONE.
6. `hrtfctl on` refuses when a same-name node answers and the service is inactive. DONE.
7. HRIR resolution order + loud error; wireplumber docs/comment; Proton rules marked UNVERIFIED. DONE.
8. Hardening: bounded lines, per-conn threads, 3-ping bind, wall-time readiness, signal race (pending bitmask + waitid WNOWAIT),
   node.log for fallback spawn, corrupt state tolerated by on/off/status. DONE.
Isolated instance: /tmp/hli (short path: socket limit 108), HOME/XDG redirected, DBUS disabled, no ALSA monitor; torn down; the
live pipewire/wireplumber pids were untouched.
Note: `cargo fmt --all` also reformatted crates/hrtf-cli/src/bench.rs (formatting only).
