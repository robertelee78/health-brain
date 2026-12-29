#!/bin/sh
set -eu
if [ "$#" = 0 ] || [ "$1" = --reviewed ]; then
    reviewed=
    if [ "$#" != 0 ]; then
        test "$#" = 2 && test -s "$2" || exit 2
        reviewed=$(cd "$(dirname "$2")" && pwd)/$(basename "$2")
    fi
    exec sh tests/bootstrap/harness.sh "$0" "${CARGO_HOME:-$HOME/.cargo}" "${CARGO_TARGET_DIR:-$PWD/target}/fixture" "$reviewed"
fi
reviewed=$3
. tests/install/fixture.sh

healthy() {
    test -L "$link"
    test "$(readlink "$link")" = "$data/runtime/$cli_version/health-brain"
    cmp "$binary" "$link"
    cmp "$book" "$data/pack/book/$book_version"
    cmp "$query" "$data/pack/query/$query_version"
    test -s "$state/receipt.json" && test -s "$state/pack.json" && test ! -e "$state/journal.json" || exit 1
    test "$(cat "$HOME/.config/client")" = untouched
    "$link" --version
}

cp "$book" small-book
( . "$repo_root/tests/install/accept.sh" )
: > "$request_log"
snapshot > before
bootstrap --dry-run > preview
test -s preview
unchanged
bootstrap
healthy
snapshot > before
"$link" install
unchanged
rm "$data/pack/book/$book_version" "$link"
"$binary" install
healthy
snapshot > before
cp "$manifest" original
cp "$manifest.sig" original.sig
bad_release() {
    reject "$1" "$binary" install
    unchanged
    "$link" --version
    cp original "$manifest"
    cp original.sig "$manifest.sig"
}
sign "$manifest" health-brain-manifest-v1 "$fixture/other"
bad_release 'wrong manifest signer'
sign "$manifest" health-brain-binary-v1
bad_release 'binary signature namespace'
printf ' ' >> "$manifest"
bad_release 'modified manifest'
echo /v1/manifest.json > truncate
bad_release 'short manifest'
rm truncate
for field in target version compatibility schema missing; do
    case $field in
        target) sed "s/$target/not-this-host/" original ;;
        version) sed '1s/0\.0\.1/0.0.2/' original ;;
        compatibility) sed 's/"=0.0.1"/"=9.0.0"/g' original ;;
        schema) sed 's/"schema":1/"schema":2/' original ;;
        missing) sed -n '1p;2s/,$/}/p' original ;;
    esac > "$manifest"
    sign_manifest
    bad_release "$field"
done
# Repairs must validate the downloaded bytes before exposing them.
rm "$data/pack/book/$book_version"
snapshot > before
cp "$book" good.book
printf 'Historical edition fixture\n' > "$book"
bad_release 'same-length corrupt book'
cp good.book "$book"
echo /v1/book > truncate
bad_release 'short book'
rm truncate
"$binary" install
healthy
printf 'local changes' >> "$data/pack/book/$book_version"
snapshot > before
reject 'modified managed file' "$binary" install
unchanged
printf 'unknown' > "$state/receipt.json"
snapshot > before
reject 'unknown receipt' "$binary" install
unchanged

new_home
custom="$HOME/bin with spaces"
mkdir "$custom"
link=$custom/health-brain
echo foreign > "$link"
chmod 755 "$link"
snapshot > before
"$binary" install --bin-dir "$custom" --dry-run > preview 2>&1 || :
grep -F "$link" preview
unchanged
reject 'foreign executable' "$binary" install --bin-dir "$custom"
test "$(cat "$link")" = foreign
test ! -e "$state/receipt.json"
test ! -e "$data"
rm "$link"
export XDG_DATA_HOME="$HOME/custom data" XDG_STATE_HOME="$HOME/custom state"
data=$XDG_DATA_HOME/health-brain
state=$XDG_STATE_HOME/health-brain/install
bootstrap --bin-dir "$custom"
healthy

new_home
bootstrap --dry-run --cli-only
bootstrap --cli-only
rm "$link"
"$binary" install --cli-only
cmp "$binary" "$link"
if grep -E '^/v1/(book|query)' "$request_log"; then exit 1; fi
test ! -e "$data/pack/book/$book_version"
echo 'tools-only: no pack requests'

for point in switch receipt; do
    new_home
    interrupt "$point" "$binary" install
    "$binary" install
    healthy
    echo "recovered: $point"
done
new_home
mkdir -p "$(dirname "$link")"
chmod 500 "$(dirname "$link")"
reject 'unwritable bin directory' "$binary" install
test ! -e "$link"
chmod 700 "$(dirname "$link")"
"$binary" install
healthy
echo "install suite passed: $target"
for command in diagnostics uninstall update; do
    ( . "$repo_root/tests/install/$command.sh" )
done
