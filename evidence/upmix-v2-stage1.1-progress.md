# Upmix v2 Stage 1.1 (Opus review fixes of Stage 1) — progress log, 2026-11-03

Brief: fix review findings 1-6 of Stage 1 (classify/split_keep), add gate items + cargo tests. Opus-authored (tier A).
Harness: scratch copy of the reviewer's rvexp (session scratchpad `rv11/`, `rv11 gate B`, `rv11 diag B`). Pre-fix tree copy:
scratchpad `pre11/` (Stage 1 binary for A/B and gate). Results: `evidence/upmix-v2-stage1.1/`.

- DONE: reproduced 1-4 (B=128 burst relocated 62 %, B=64 57 %, B=256 77 %; DRR +10/+5/0/-5 keep 0.95/0.80/0.12/0.00;
  bin<2k+pan>2k pan bands 0.73; pan<2k+bin>2k 0/1/0/1 scatter).
- DONE: classifier rewrite (D-070), see DESIGN-upmix-v2 §7. No env tunables left; constants documented in spatial.rs.
- DONE: finding 5 measured (render::tests::partial_split_comb_probe, D-072); finding 6 docs + Haas 10 ms (D-073).
- DONE: tests: tests/upmix_v2_review.rs (bursts after silence/pan, own-reverb DRR sweep, band-disjoint mixtures, steady w
  jumps + partial share, all at B=64/128/256); cp_lin test start-up exemption for amb = 1 (D-071, NEEDS sign-off).
- DONE: tools/make_game_stereo_signals.py class 7 (9 items, appended last: classes 1-6 bit-identical, checked by cmp).
  Relocate results incl. class 7: evidence/upmix-v2-stage1.1/rel_b{64,128,256}.json (relocate = pre-v2 bit for bit); the
  2026-11-03 baseline files are unchanged (they have no class 7, so `gate` skips those items against them).
- DONE: location gate B=64/128/256 (relocate / Stage 1 / Stage 1.1 / bypass): classes 1-6 no regression outside D-036 matrix
  items; class 7 informative (Stage 1.1 = bypass on the reverb items; metric unreliable for own-reverb / band-limited sources).
- DONE: CPU A/B (loaded host) new/old 1.01-1.03 on upmix rows; fmt, clippy -D warnings, cargo test --release -p hrtf-core
  -p hrtf-cli green; hrtf-pw compiles unchanged.
- DONE: docs: DESIGN-upmix-v2 §7, DECISIONS D-070..D-073, ROADMAP, PERFORMANCE.
- NOT STARTED: Opus re-review of the Stage 1.1 diff, owner sign-off D-071, listening.
