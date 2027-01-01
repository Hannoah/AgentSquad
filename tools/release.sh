#!/usr/bin/env bash
# macOS counterpart of release.ps1: bump, check, build, install, commit, tag, push.
#   tools/release.sh -s "<English summary>" -n "<Korean note for wiki/releases.md>" [-P]
#   -P: do not push.
set -euo pipefail
cd "$(dirname "$0")/.."

summary="" notes="" push=1
while getopts "s:n:P" opt; do
  case $opt in
    s) summary=$OPTARG ;;
    n) notes=$OPTARG ;;
    P) push=0 ;;
    *) exit 2 ;;
  esac
done
[ -n "$summary" ] && [ -n "$notes" ] || { echo "-s and -n are required" >&2; exit 2; }
branch=$(git rev-parse --abbrev-ref HEAD)
[ "$push" = 0 ] || [ "$branch" = main ] || { echo "Push releases from main, not $branch" >&2; exit 1; }

cur=$(perl -ne 'if (/^version\s*=\s*"(\d+\.\d+\.\d+)"/) { print $1; exit }' Cargo.toml)
new="${cur%.*}.$(( ${cur##*.} + 1 ))"
tag="v$new"
[ -z "$(git tag -l "$tag")" ] || { echo "Tag $tag already exists" >&2; exit 1; }

# The checks run before the bump, so a failure leaves no half-made release.
cargo fmt
cargo clippy --all-targets -- -D warnings
rustup target add x86_64-pc-windows-gnu
cargo clippy --target x86_64-pc-windows-gnu --all-targets -- -D warnings
cargo test --locked

NEW=$new perl -pi -e 's/^version\s*=\s*"\d+\.\d+\.\d+"/version = "$ENV{NEW}"/ && ($done = 1) unless $done' Cargo.toml
NEW=$new perl -0pi -e 's/(name = "agentsquad"\nversion = ")\d+\.\d+\.\d+/$1$ENV{NEW}/' Cargo.lock
NEW=$new perl -pi -e 's/(-Version |SQUAD_VERSION=)v\d+\.\d+\.\d+/$1v$ENV{NEW}/g' README.md
ROW="| $tag | $(printf '%s' "$notes" | tr '\n' ' ') | 태그 \`$tag\` 참고 |" \
  perl -pi -e '$done = 1, $_ .= "$ENV{ROW}\n" if !$done && /^\|---\|---\|---\|/' wiki/releases.md

cargo build --release --locked

dir=${SQUAD_INSTALL_DIR:-$HOME/.local/bin}
mkdir -p "$dir"
# Rename over the old file: a running squad keeps its own copy.
install -m 755 target/release/squad "$dir/squad.new"
mv -f "$dir/squad.new" "$dir/squad"
got=$("$dir/squad" --version)
[ "$got" = "squad $new" ] || { echo "Installed '$got', expected 'squad $new'" >&2; exit 1; }

git add -A
git commit -m "Release $tag: $summary"
git tag "$tag"
if [ "$push" = 1 ]; then
  git push origin "$branch" "$tag"
else
  echo "Not pushed. Run: git push origin $branch $tag"
fi
