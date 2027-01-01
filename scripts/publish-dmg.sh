#!/bin/bash
# Publish only the already verified DMG, its checksum and the release notes.
# Never create a tag on a different commit than the source used for the build.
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
else
    [[ "$(git rev-parse HEAD)" == "$(gh api "repos/$repo/commits/$tag" --jq .sha)" ]] ||
        { echo "Local HEAD does not match the published tag $tag" >&2; exit 1; }
fi
gh release create "$tag" --repo "$repo" --verify-tag \
    --title "BTrack Studio $version" --notes-file "$notes" \
    "target/dist/$name" "target/dist/$name.sha256"
