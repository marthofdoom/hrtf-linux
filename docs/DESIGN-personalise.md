# Personalisation: `hrtfctl fit` (optometry-style selection) — design note, 2026-11-03

Status: aspects 1-3 built as setup-time knobs (2026-11-08, see 'Built API' at the end); the interactive `hrtfctl fit` tool is not built. Decision: D-100 (personalisation is a planned release feature), D-101 (this approach first).
Prerequisite: an openly licensed multi-subject dataset (HUTUBS, CC BY 4.0, ~96 subjects, is the candidate; verify its licence and the
CIPIC licence) converted with `tools/sofa2hrir.py` (ear order is checked via ReceiverPosition). KEMAR is dev-only (D-015).

## Flow
1. **Pool.** Cluster subjects by HRTF cue distance (reuse the model in `tools/location_eval.py`). Take ~8 representatives spanning the space.
2. **Coarse round.** For each trial render a short game-like stimulus through candidate A then B; user answers `1`, `2` or `same`
   (like choosing between lenses). Knockout bracket: 8 -> 1.
3. **Refine round.** Compare the winner against its nearest neighbours in cue space; repeat until no neighbour wins.
4. **Objective checks.** Subjective "better" is noisy. Interleave localisation tasks with KNOWN positions (front/back, up/level, left/right):
   candidates that yield correct answers more often score higher. Front/back and elevation are where generic HRTFs fail most.
5. **Result.** Store the chosen subject (and runner-up) in the config; `hrtfctl fit --reset` restores the default.

## Practicalities
- Stimuli: footsteps, noise bursts, a sweep around the head; not music. Pre-render offline with `hrtfctl render` and play with `pw-cat`
  to an explicit target (never touch the default sink).
- Switching candidates is cheap: EQ and calibration are recomputed per dataset at load (~30 ms upmix, 2-3 ms fixed layouts); the node already hot-swaps engines.
- Selection is made on the headphones worn at the time (D-008 caveat); a per-headphone layer is a separate, later decision.
- Photo-based matching (owner's ear photo, scale reference such as a coin/card, local processing only) comes after this, only if still wanted.

## Open questions
- Trials needed for a stable result (target < 5 minutes); test-retest reliability must be measured with the owner.
- How to score "same"/ties; whether to randomise A/B order and repeat trials (yes).
- Whether a blend of two subjects beats the best single subject (unproven).

## Revision (owner, 2026-11-03): aspect-by-aspect test, designed for efficiency
Replaces the knockout flow above as the primary method. For each aspect in turn:
1. A/B at the two extremes of the aspect; user picks (or 'neither').
2. Follow-up 1: the winner vs the midpoint between the winner and centre.
3. Follow-up 2 (only if follow-up 1 was close): winner vs quarter-step toward the winning side.
4. Lock the aspect, move to the next. One pass over ~4 aspects = ~10-12 trials (target a couple of minutes).
Interleave the objective front/back and up/level tasks so the final setting can be compared against the unscaled default; ship only if it wins.

Aspects (continuous parameters applied to a base set at load time; EQ and calibration recomputed; stimuli pre-rendered offline):
1. Head size: scale the interaural delays (time transform). Largest effect, first.
2. Pinna scale: scale the frequency axis of the direction-dependent spectral features (notches/peaks). Literature (Middlebrooks, frequency scaling) reportedly reduces
   localisation errors for mismatched listeners: UNVERIFIED, check before relying on it.
3. Elevation-cue strength: contrast of direction-dependent spectral detail vs the diffuse-field average.
4. (Optional, needs the open multi-subject dataset) base subject: coarse choice among representatives, then aspects 1-3 on top.
Out of scope: bass/treble balance (headphone correction, D-008).
Aspects 1-3 need NO database, so the test can be prototyped on KEMAR before the open dataset exists. Biggest risk: the transforms may not help; the objective tasks decide.

## Built API (2026-11-08; D-130..D-133, D-160..D-166)
Aspects 1-3 exist as setup-time knobs on the native-rate set (before DF curve, resample, lead trim, EQ, calibration), all
default 1.0 = bit-identical (transform skipped). Config keys under `[render]` in hrtf.toml; CLI flags on `hrtfctl render|bench|info`.

| aspect | key / flag | range | what it does |
|---|---|---|---|
| 1 head size | `itd_scale` / `--itd-scale` | 0.7..1.3 | LF ITD (300-1400 Hz xcorr) of every direction x s; only the later (far) ear moves (Thiran allpass, causal, \|H\| = 1); near ear, median plane, lead trim unchanged (`src/itd.rs`) |
| 2 pinna size | `pinna_freq_scale` / `--pinna-freq-scale` | 0.8..1.25 | detail above the 2.5-5 kHz ramp warped, D'(w) = D(w/f); envelope/ILD kept, min-phase correction (`src/pinna.rs`) |
| 3 cue strength | `pinna_strength` (+ `pinna_smooth_oct`) | 0..1 (0.1..3 oct) | detail scaled by s, applied after the frequency scale |

For the fit tool (`hrtf_core::PersonalSettings`):
```rust
let raw = hrtf_core::HrirSet::load(&path)?;                  // once
let s = hrtf_core::PersonalSettings::new(strength, smooth_oct, itd_scale, freq_scale)?;  // validating, Err names the range
let hrtf = s.build(&raw, rate)?;                              // prepared Hrtf; then Renderer::new per layout
print!("{s}");                                                // TOML lines: pinna_strength = 1.0 ... (parse back via [render])
s.set("itd_scale", 1.1)?; s.get("itd_scale"); s.is_identity(); PersonalSettings::KEYS;
```
`Hrtf::from_raw_personal(raw, rate, &EqParams, &PersonalSettings)` and `prepare_personal(path, rate, &s)` are the general forms.
Build time per trial (release, KEMAR 44.1 -> 48 kHz, host load ~2-5): identity 125-140 ms, itd only ~180-210 ms, any pinna knob
~420-440 ms, all knobs ~470-540 ms (pinna transform ~275 ms of it), + `Renderer::new` stereo upmix ~25-30 ms. The 0.5 s target is
met only marginally with pinna knobs active; to render trials faster, cache the pinna stage per (strength, freq_scale) and vary
`itd_scale` on top (~35 ms), or pre-render the stimuli offline (the plan above).
Caveats for the tool: the location metric (`tools/location_eval.py`) uses UNMODIFIED KEMAR templates, so any knob != 1 reads as
"worse" there by construction; it cannot judge personalisation. The objective localisation tasks (step 4 of the flow) must.
