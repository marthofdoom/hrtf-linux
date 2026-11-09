# Node/CLI lifecycle re-review fixes (2026-11-03), decisions D-090..D-092
1. Bind flock + SocketGuard dev/ino (control.rs; tests with real sockets). DONE (unit).
2. Idle exit blocked while a foreign stream is linked to the capture node (registry Link tracking, 10 min ceiling). DONE; live in isolated PW+WP (/tmp/hlf, torn down): node stayed up > 8 s with grace 3 while pw-cat was linked (dont-fallback), exited ~4 s after it ended.
3. wait_gone wall-time budget. DONE (no dedicated test: same guard as wait_ready).
4. systemd-run -E HRTF_LINUX_DATA/XDG_CONFIG_HOME; `--target ""` in run mode. DONE (unit; systemd-run path not run live).
5. Doc overclaims corrected (README, D-061 note, D-092, DESIGN). DONE.
6. Tests: lease fd passed to launcher, bind lock/guard, linked-input idle rule. DONE.
