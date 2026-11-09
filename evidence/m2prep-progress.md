# M2-prep (round 2) progress log — 2026-11-02 (final state of this session)

DONE (tests green: `cargo fmt`, `clippy -D warnings`, `cargo test --release`):
items 1, 2, 3, 4, 5, 6, 7, 9, 10, 11 — see evidence/m2prep-2026-11-02.md and DECISIONS D-017..D-022.
Proof: tests/levels.rs (levels, rate independence, DAR sweep, anti-phase/split, not-a-ducker), tests/robust.rs
(NaN/Inf/overflow/reset/denormal), tests/alloc.rs (incl. guard paths), tests/latency.rs (trim, zero latency),
tests/null.rs (core + whole path), `hrtfctl info|levels|nulltest|bench`.

NOT DONE: item 8 (fast-pan fix) — analysis and options in DESIGN.md "Round 2"; flick d2 ratio unchanged (report-only test).
OPEN for review: D-020 (lead-trim reference), D-021 (split law), D-022 (gate changes, upmix leakage/spurious regression),
EQ LF cap 20 vs 24 dB (D-017). No listening done.

CAVEAT (item 8 metric): with the DF EQ the flick test's edge/inner d2 ratio reads 0.65-0.68 (M1 5-10), but the
"inner" maximum likely includes the EQ's long (min-phase, ~120 ms LF) start-up transient of the sine onset,
so the metric is confounded. Do NOT read it as "fast pans fixed". Next: measure d2 at block edges relative to a
static-pan render of the same sine (or start the sine with a fade-in) before judging item 8.
