# Round 3 (review fixes) progress log — 2026-11-02 (final state of this session)

Brief: onset rule, clean leakage metric, smoothstep pan, equal-level surround calibration, test/doc hygiene, docs, checks.
Results: `evidence/round3-2026-11-02.md`. Decision ids: the hrtf-pw agent owns D-023..D-028; round 3 uses D-030..D-034.

| item | state | notes |
|---|---|---|
| 1 onset rule | DONE | `UpmixParams::onset_db/onset_ramp_db` = 3/3 (D-030); test `onset_rule_steady_separation_and_onset_block`; sweeps `tests/upmix_sweep.rs round3_*`. OPEN vs D-028 (owner) |
| 2 clean leakage metric/gate | DONE | -131.9/-133.6/-131.5 dB, gate -25 -> -100 (D-031) |
| 3 smoothstep pan + weighted spurious | DONE | flat -44.8/-46.6/-38.7, weighted -54.3/-49.5/-43.9, gates -51/-46.5/-41 (D-032) |
| 4 equal-level surround calibration | DONE | `Layout::calibration_targets` (D-033); single-speaker spread 0.001/0.003 dB |
| 5 tests/docs hygiene | DONE | tests/eq_response.rs; LF delay 4 (unit test); `cross` removed; upmix pink all B + mirror test; clippy 1.99 `as_chunks` (D-034) |
| 6 docs | DONE | DECISIONS (D-022 corrected, D-030..D-034), DESIGN round 3, PERFORMANCE, ROADMAP, evidence |
| 7 fmt/clippy/test | DONE | fmt, clippy -D warnings (core+cli, all targets), cargo test --release core+cli green; workspace builds |

Caveats: absolute CPU not re-gated (host load ~32/16 threads; A/B shows no change). `cargo fmt --all` was run once early
and likely reformatted crates/hrtf-pw/src/main.rs (its mtime matches; formatting only, unverified without git); later runs used `-p hrtf-core -p hrtf-cli`. Nothing listened to.
