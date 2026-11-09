# Upmix v2 Stage 1.2 (Opus re-review findings of Stage 1.1) — progress log, 2026-11-03

Brief: fix re-review findings 1-4 (spatial.rs classify, tests, docs). Opus-authored (tier A).
Harness: copy of the re-reviewer's harness in the session scratchpad (`h12/`, its modes + f1 f1b f2 f3 rw d2); pre-fix tree
copy `pre12/` (Stage 1.1 binary for A/B and gate). Results: `evidence/upmix-v2-stage1.2/` (harness_<mode>_stage1.{1,2}.txt,
gate.txt, v12_b*.json, cpu_ab_*).

- DONE: reproduced 1-3 exactly (pan90 bed-30 keep 0.70/0.83/0.82, az88 bed-20 0.61/0.81/0.80, ~80 flips/2 s; pan bed after
  binaural events 0.24/0.33/0.34; refl 1 ms az+80 0/0/0.31).
- DONE: finding 1 = D-080 one-channel onset (weak-channel non-real part vs its own pre-onset history, broadband gate,
  one-block hold + confirmation). Finding 2 = D-081 real-frame run. Finding 3 measured + documented (D-082, sign-off).
  Finding 4 = D-071 numbers corrected (D-083, DESIGN §7 limit 6).
- DONE: tests/upmix_v2_stage12.rs (hard pans az 80..90 over beds -10..-30, lateral binaural az 60/80/90/-90 over beds,
  pan bed after binaural events, flip count). fmt, clippy -D warnings, cargo test --release -p hrtf-core -p hrtf-cli green;
  hrtf-pw compiles unchanged.
- DONE: location gate B=64/128/256: vs Stage 1.1 0 failures at every B; vs relocate the same failure set as Stage 1.1
  (D-036 matrix items + class 7 informative). CPU A/B upmix rows 1.02-1.05, controls 0.98-1.03.
- DONE: docs DESIGN-upmix-v2 §7, DECISIONS D-071 note + D-080..D-083, ROADMAP, PERFORMANCE.
- NOT STARTED: Opus review of the Stage 1.2 diff, owner sign-off D-071/D-082, listening.
