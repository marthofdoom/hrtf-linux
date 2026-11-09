# M2 progress log (hrtf-pw native node) — 2026-11-02

- STEP 1 spike: DONE. pipewire 0.10.1 builds (lockfile pins, D-023). Loopback-style node (Audio/Sink capture + TRIGGER
  playback). pw-cat (explicit --target, node.dont-fallback) -> spike sink -> pw-record (linked by pw-link, autoconnect off),
  48 kHz, Dummy-Driver quantum 1024: 2 s stereo noise BIT-EXACT; output onset == sink monitor onset (0 added latency).
  Note: the last 768 samples of an unpadded file differ identically on monitor and output (pw-cat end-of-file drain),
  so test files are padded with 1 s of silence.
- STEP 2 node: DONE (code). hrtf-pw lib (chmap, adapter, engine, rt, mailbox, shared, config, control) + main.rs glue.
  Tests: 15 unit + 6 engine (bit-exact adaption vs core for q 32..1024, bit-exact bypass, 5.1 downmix, reordered 7.1,
  fatal latch, zero-alloc RT path across swaps/quantum changes/transitional). Late change: identical renegotiation keeps
  the engine + engine pre-built at start (removes the ~190 ms dry start after every suspend) — re-verify live.
- STEP 3 hrtfctl: DONE (sonnet-coder, reviewed; one fix: `on` no longer erases a recorded previous default when the
  current default is unknown). 20 tests with fake runner/socket. NOT run live (by rule).
- STEP 4: DONE as far as testable. Bit-exact vs render at q 256/1024 (all cases) and up to harness drops at 64/128; soak
  2 x 600 s (q 128/256) + pw-loopback baseline; xrun gate NOT testable (no RT scheduling, load 30-38). evidence/m2-2026-11-02.md.
- Docs: DONE (DESIGN node section + core requests, DECISIONS D-023..D-027, ROADMAP, README, PERFORMANCE).
- Toolchain note: `cargo` switched from 1.83 to 1.99.1 during this session (not by this agent). With 1.99 clippy,
  `hrtf-core` fails `-D warnings` (21 x chunks_exact_to_as_chunks, a new lint); hrtf-pw/hrtf-cli are clean with --no-deps.
