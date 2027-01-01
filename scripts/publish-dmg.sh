#!/bin/bash
# Publish only the already verified DMG, its checksum and the release notes.
# Never push local commits. In local mode the tag points to the distribution
# repository's existing main commit. In Actions a matching tag must exist.
set -euo pipefail
cd "$(dirname "$0")/.."
repo=kot13/btrack-studio
id=$(scripts/cargo.sh pkgid --locked -p btrack-studio)
version=${id##*@}
tag="v$version"
[[ ${1:-} == "$tag" ]] || { echo "Usage: scripts/publish-dmg.sh $tag" >&2; exit 2; }
name="BTrack-Studio-$version-macos-arm64.dmg"
notes="docs/releases/$tag.md"
test -s "$notes"
(cd target/dist && shasum -a 256 -c "$name.sha256")
if [[ ${GITHUB_ACTIONS:-} == true ]]; then
    [[ "$GITHUB_REPOSITORY" == "$repo" && "$GITHUB_REF" == "refs/tags/$tag" ]]
    target=(--verify-tag)
else
    sha=$(gh api "repos/$repo/commits/main" --jq .sha)
    [[ "$sha" =~ ^[0-9a-f]{40}$ ]]
    target=(--target "$sha")
fi
gh release create "$tag" --repo "$repo" "${target[@]}" \
    --title "BTrack Studio $version" --notes-file "$notes" \
    "target/dist/$name" "target/dist/$name.sha256"
