# Sourced in the disposable origin by tests/install/run.sh.
new_home
mkdir "$fixture/old-source"
cp -R "$repo_root/src" "$fixture/old-source/"
sed 's/^version = "0\.0\.1"$/version = "0.0.0"/' "$repo_root/Cargo.toml" > old-source/Cargo.toml
awk '/^name = "health-brain"$/ { print; getline; sub(/0\.0\.1/, "0.0.0") } { print }' "$repo_root/Cargo.lock" > old-source/Cargo.lock
cargo build --locked --offline --quiet --features fixture --manifest-path old-source/Cargo.toml
cp "$CARGO_TARGET_DIR/debug/health-brain" old-cli
cp "$binary" new-cli
cp "$book" initial-book
cp "$query" initial-query

publish_cli() {
    cli_version=$1
    cp "$2" "$binary"
    sign_binary
    release
}
requests() {
    printf '%s\n' /v1/manifest.json /v1/manifest.json.sig "$@" > expected-requests
    diff -u expected-requests "$request_log"
    : > "$request_log"
}
check_update() {
    snapshot > before
    : > "$request_log"
    "$link" update --check > preview
    unchanged
    requests
}
preview_component() {
    size=0
    if test "$#" = 4; then size=$(wc -c < "$4" | tr -d ' '); fi
    grep -Fx "$1: $2 -> $3 ($size bytes)" preview
}
assert_current() {
    healthy
    test ! -e "$state/update.json"
    grep -F "\"version\": \"$cli_version\"" "$state/receipt.json"
    grep -F "\"version\": \"$book_version\"" "$state/pack.json"
    grep -F "\"version\": \"$query_version\"" "$state/pack.json"
    "$link" --version | grep -F "$cli_version"
}

publish_cli 0.0.0 old-cli
link="$HOME/bin space/health-brain"
"$binary" install --bin-dir "$HOME/bin space"
assert_current
mkdir -p "$data/books" "$HOME/.config/health-brain"
printf 'selected=1.0.0\n' > "$HOME/.config/health-brain/pins"
printf 'independent edition\n' > "$data/books/other"
cp "$HOME/.config/health-brain/pins" original-pins
cp "$data/books/other" original-other
check_update
preview_component cli 0.0.0 0.0.0
preview_component book 1.0.0 1.0.0
preview_component query 1.0.0 1.0.0
"$link" update
requests
unchanged

book_version=1.1.0
printf 'revised historical edition\n' > "$book"
release
check_update
preview_component cli 0.0.0 0.0.0
preview_component book 1.0.0 1.1.0 "$book"
preview_component query 1.0.0 1.0.0
cp "$state/receipt.json" before-receipt
cp "$book" new-book
echo /v1/book > truncate
reject 'short update' "$link" update
rm truncate
requests /v1/book
unchanged
printf 'Revised historical edition\n' > "$book"
reject 'corrupt update' "$link" update
requests /v1/book
unchanged
cp new-book "$book"
"$link" update
requests /v1/book
assert_current
cmp before-receipt "$state/receipt.json"
cmp initial-book "$data/pack/book/1.0.0"

publish_cli 0.0.1 new-cli
check_update
preview_component cli 0.0.0 0.0.1 "$binary"
preview_component book 1.1.0 1.1.0
preview_component query 1.0.0 1.0.0
cp "$state/pack.json" before-pack
sign "$binary" health-brain-binary-v1 "$fixture/other"
reject 'wrong CLI signer' "$link" update
requests "/v1/$target/health-brain" "/v1/$target/health-brain.sig"
sign_binary
"$link" --version | grep -F 0.0.0
"$link" update
requests "/v1/$target/health-brain" "/v1/$target/health-brain.sig"
assert_current
cmp before-pack "$state/pack.json"
test ! -e "$data/runtime/0.0.0/health-brain"
test ! -e "$HOME/.local/bin/health-brain"
cmp original-pins "$HOME/.config/health-brain/pins"
cmp original-other "$data/books/other"

snapshot > before
for problem in downgrade book-downgrade query-downgrade republish format incompatible signature; do
    release
    case $problem in
        downgrade) publish_cli 0.0.0 old-cli ;;
        book-downgrade) (book_version=1.0.0; release) ;;
        query-downgrade) (query_version=0.9.0; release) ;;
        republish) printf 'altered\n' >> "$book"; release; cp new-book "$book" ;;
        format) sed 's/"schema":1/"schema":2/' "$manifest" > bad; mv bad "$manifest"; sign_manifest ;;
        incompatible) sed 's/"requires_book":"^1"/"requires_book":"^2"/' "$manifest" > bad; mv bad "$manifest"; sign_manifest ;;
        signature) sign "$manifest" health-brain-manifest-v1 "$fixture/other" ;;
    esac
    reject "$problem check" "$link" update --check
    requests
    reject "$problem" "$link" update
    requests
    unchanged
    if test "$problem" = downgrade; then publish_cli 0.0.1 new-cli; fi
done
query_version=1.0.1
printf 'corrected query data\n' > "$query"
release
check_update
preview_component cli 0.0.1 0.0.1
preview_component book 1.1.0 1.1.0
preview_component query 1.0.0 1.0.1 "$query"
"$link" update
requests /v1/query
assert_current
cmp original-pins "$HOME/.config/health-brain/pins"
printf 'user edits\n' >> "$data/pack/book/$book_version"
snapshot > before
reject 'modified installed edition' "$link" update
unchanged

new_home
publish_cli 0.0.0 old-cli
"$binary" install --cli-only
publish_cli 0.0.1 new-cli
check_update
preview_component cli 0.0.0 0.0.1 "$binary"
if grep -E 'book|query' preview; then exit 1; fi
"$link" update
requests "/v1/$target/health-brain" "/v1/$target/health-brain.sig"
cmp "$binary" "$link"
test ! -e "$data/pack"
test ! -e "$state/pack.json"
grep -F '"mode": "cli-only"' "$state/receipt.json"

combined() {
    new_home
    book_version=1.0.0; query_version=1.0.0
    cp initial-book "$book"; cp initial-query "$query"
    publish_cli 0.0.0 old-cli
    "$binary" install
    book_version=1.1.0; query_version=1.2.0
    cp new-book "$book"; printf 'new query data\n' > "$query"
    publish_cli 0.0.1 new-cli
    check_update
    preview_component cli 0.0.0 0.0.1 "$binary"
    preview_component book 1.0.0 1.1.0 "$book"
    preview_component query 1.0.0 1.2.0 "$query"
}
for point in switch receipt; do
    combined
    code=0
    HB_INSTALL_INTERRUPT=$point "$link" update || code=$?
    test "$code" = 86
    test -s "$state/update.json"
    requests /v1/book /v1/query "/v1/$target/health-brain" "/v1/$target/health-brain.sig"
    cmp old-cli "$data/runtime/0.0.0/health-brain"
    snapshot > before
    reject 'check cannot activate' "$link" update --check
    unchanged
    cp "$state/update.json" interrupted
    sed 's/BEGIN SSH SIGNATURE/INVALID SIGNATURE/' interrupted > "$state/update.json"
    snapshot > before
    reject 'tampered retained signature' "$link" update
    unchanged
    cp interrupted "$state/update.json"
    # The recovery path must not adopt a byte-identical replacement.
    mv "$link" original-link
    ln -s "$(readlink original-link)" "$link"
    snapshot > before
    reject 'foreign link during recovery' "$link" update
    unchanged
    mv -f original-link "$link"
    mv "$manifest" unavailable
    "$link" update
    test ! -s "$request_log"
    mv unavailable "$manifest"
    assert_current
done

combined
cp "$book" "$data/pack/book/$book_version"
snapshot > before
reject 'unowned update path even with matching bytes' "$link" update
unchanged
rm "$data/pack/book/$book_version"
: > "$request_log"
"$link" update > first 2>&1 & pid=$!
second=0; "$link" update > second 2>&1 || second=$?
first=0; wait "$pid" || first=$?
if test "$first" != 0; then grep -F 'another installation' first; test "$second" = 0; fi
if test "$second" != 0; then grep -F 'another installation' second; test "$first" = 0; fi
assert_current
for asset in book query "$target/health-brain" "$target/health-brain.sig"; do
    test "$(grep -Fxc "/v1/$asset" "$request_log")" = 1
done

# Return the shared origin to the baseline for the next suite.
cp initial-book "$book"; cp initial-query "$query"
book_version=1.0.0; query_version=1.0.0
publish_cli 0.0.1 new-cli
echo "update suite passed: $target"
