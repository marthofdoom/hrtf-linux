#!/usr/bin/env bash
# Cut a LOCAL pre-release: verify, bump version, build, write a source+binaries tarball with checksum, git-tag locally. Publishes NOTHING.
# usage: tools/release.sh VERSION [--dry-run] [--skip-e2e] [--publish-github]      e.g. tools/release.sh 0.1.0-pre.1
# --publish-github: create/use the PRIVATE repo marthofdoom/hrtf-linux, push main + tag, create a GitHub pre-release with the tarball (D-150).
#   Only ever private while KEMAR data is committed: the git history keeps it, so going public needs a history rewrite first.
# The tarball includes the KEMAR HRIR/SOFA data (no stated licence, D-015): PERSONAL USE ONLY, do not share or publish it.
set -euo pipefail
ver="${1:?usage: release.sh VERSION [--dry-run] [--skip-e2e]}"; shift || true
dry=0; e2e=1; pub=0; for a in "$@"; do case "$a" in --dry-run) dry=1;; --skip-e2e) e2e=0;; --publish-github) pub=1;; *) echo "unknown option: $a (a typo must not trigger a real release)" >&2; exit 2;; esac; done
[[ "$ver" =~ ^[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z.]+)?$ ]] || { echo "bad VERSION '$ver' (expected e.g. 0.1.0-pre.1)" >&2; exit 2; }
here="$(cd "$(dirname "$0")/.." && pwd)"; cd "$here"
run() { echo "+ $*"; [ "$dry" = 1 ] || "$@"; }
echo "== release $ver (dry-run=$dry)"
echo "== 1. verify (fmt, clippy, tests, e2e)"
run cargo fmt --all --check
run cargo clippy --release --workspace --all-targets --no-deps -- -D warnings
run cargo test --release --workspace
[ "$e2e" = 1 ] && run tools/e2e_fakegame.sh "${TMPDIR:-/tmp}/hrtf-release-e2e"
echo "== 2. version bump (workspace.package.version)"
run sed -i "s/^version = \".*\"$/version = \"$ver\"/" Cargo.toml
echo "== 3. build"
run cargo build --release -p hrtf-pw -p hrtf-cli -p hrtf-tray
out="dist"; name="hrtf-linux-$ver"; stage="$out/$name"
echo "== 4. stage $stage"
run rm -rf "$stage"; run mkdir -p "$stage/bin"
run install -m 755 target/release/hrtfctl target/release/hrtf-pw target/release/hrtf-tray "$stage/bin/"
[ "$dry" = 1 ] || { mkdir -p "$stage/src"; tar --exclude='./target' --exclude='./dist' --exclude='./.git' --exclude='./evidence/listen' -cf - . | tar -C "$stage/src" -xf -; }
[ "$dry" = 1 ] || cp RELEASE-NOTES.md "$stage/" 2>/dev/null || echo "(no RELEASE-NOTES.md yet)"
echo "== 5. tarball + checksum"
run tar -C "$out" -czf "$out/$name.tar.gz" "$name"
[ "$dry" = 1 ] || ( cd "$out" && sha256sum "$name.tar.gz" > "$name.tar.gz.sha256" && cat "$name.tar.gz.sha256" )
echo "== 6. local git tag (no remote, nothing pushed)"
if [ "$dry" != 1 ]; then
  [ -d .git ] || { git init -q; git config user.name >/dev/null || git config user.name "marth"; git config user.email >/dev/null || git config user.email "marthofdoom@gmail.com"; }
  git add -A   # dist/ and target/ are in .gitignore
  if git diff --cached --quiet && git rev-parse -q --verify HEAD >/dev/null; then echo "(nothing new to commit)"; else
    git commit -q -m "Release $ver (local pre-release)

Co-Authored-By: Claude Sonnet 5.5 <noreply@anthropic.com>"
  fi
  [ -z "$(git status --porcelain --untracked-files=no)" ] || { echo "ABORT: working tree not clean after commit (a file may have failed to read)"; git status --short | head; exit 1; }
  if git rev-parse -q --verify "refs/tags/v$ver" >/dev/null; then echo "(tag v$ver already exists, keeping it)"; else
    git tag -a "v$ver" -m "hrtf-linux $ver (pre-release, personal use: bundles KEMAR data)"
  fi
fi
if [ "$pub" = 1 ]; then
  echo "== 7. GitHub (PRIVATE repo marthofdoom/hrtf-linux)"
  run git branch -M main
  if [ "$dry" = 1 ]; then echo "+ gh repo create marthofdoom/hrtf-linux --private --source . --remote origin --push (if missing)"; else
    if gh repo view marthofdoom/hrtf-linux >/dev/null 2>&1; then
      vis=$(gh repo view marthofdoom/hrtf-linux --json visibility -q .visibility); [ "$vis" = "PRIVATE" ] || { echo "ABORT: repo exists and is $vis, not PRIVATE (KEMAR data is committed)"; exit 1; }
      git remote get-url origin >/dev/null 2>&1 || git remote add origin https://github.com/marthofdoom/hrtf-linux.git
      case "$(git remote get-url origin)" in https://github.com/marthofdoom/hrtf-linux|https://github.com/marthofdoom/hrtf-linux.git|git@github.com:marthofdoom/hrtf-linux.git) ;; *) echo "ABORT: origin is $(git remote get-url origin), not marthofdoom/hrtf-linux"; exit 1;; esac
    else
      gh repo create marthofdoom/hrtf-linux --private --source . --remote origin -d "Low-latency stereo/surround to binaural (HRTF) renderer for PipeWire, for games"
    fi
    git push -u origin main && git push origin "v$ver"
    gh release create "v$ver" --repo marthofdoom/hrtf-linux --prerelease --title "hrtf-linux $ver (pre-release)" --notes-file CHANGELOG.md "$out/$name.tar.gz" "$out/$name.tar.gz.sha256"
  fi
fi
echo "done: $out/$name.tar.gz  (personal use only: contains KEMAR data)"
