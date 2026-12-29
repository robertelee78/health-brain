# Sourced from the isolated install suite, with the original signed release.
new_home
custom="$HOME/my programs"
link=$custom/health-brain
"$binary" install --bin-dir "$custom"
healthy
runtime=$(readlink "$link")
for name in pins settings sources overlays reviews exports scans/book.pdf imports/book runtime/other/health-brain; do
    mkdir -p "$(dirname "$data/$name")"
    printf 'user file: %s\n' "$name" > "$data/$name"
done
: > "$request_log"
snapshot > before
"$link" uninstall --dry-run > preview
unchanged
"$link" uninstall > removed
sed 's/^would remove /removed /' preview > expected
diff -u expected removed
for path in "$link" "$runtime" "$state/receipt.json"; do
    grep -Fx "removed $path" removed
    test ! -L "$path"
    test ! -e "$path"
done
test ! -e "$state/uninstall.json"
test ! -s "$request_log"
# Include directories and untracked siblings, not just the pack digests.
for path in "$link" "$runtime" "$state/receipt.json"; do
    grep -Fv ".${path#"$HOME"} " before > retained
    mv retained before
done
unchanged
"$binary" install --bin-dir "$custom"
healthy
if grep -E '^/v1/(book|query)' "$request_log"; then exit 1; fi

# The identity ledger stays intact even when a book was edited in place.
printf 'edition notes' >> "$data/pack/book/$book_version"
saved_book=$(sha "$data/pack/book/$book_version")
saved_pack=$(sha "$state/pack.json")
"$link" uninstall
test "$(sha "$state/pack.json")" = "$saved_pack"
snapshot > before
reject 'reinstall over edited book' "$binary" install
unchanged
test "$(sha "$data/pack/book/$book_version")" = "$saved_book"

new_home
"$binary" install --cli-only
runtime=$(readlink "$link")
printf 'local changes' | dd of="$runtime" conv=notrunc 2>/dev/null
saved=$(sha "$runtime")
rm "$link"
ln -s "$HOME/another program" "$link"
snapshot > before
reject 'preview names both conflicts' "$binary" uninstall --dry-run
unchanged
grep -F "preserved $runtime" result
grep -F "preserved $link" result
reject 'preserve modified runtime and replaced link' "$binary" uninstall
grep -F "preserved $runtime" result
grep -F "preserved $link" result
test "$(sha "$runtime")" = "$saved"
test "$(readlink "$link")" = "$HOME/another program"
test ! -e "$state/receipt.json"
test ! -e "$state/uninstall.json"
snapshot > before
reject 'different bin cannot replace edited runtime' "$binary" install --cli-only --bin-dir "$HOME/other"
unchanged
mv "$runtime" "$HOME/saved runtime"
reject 'reinstall over foreign link' "$binary" install --cli-only
"$binary" install --cli-only --bin-dir "$HOME/other"
test "$(readlink "$link")" = "$HOME/another program"
test "$(sha "$HOME/saved runtime")" = "$saved"
"$HOME/other/health-brain" uninstall
test ! -e "$runtime"
test ! -L "$HOME/other/health-brain"
test ! -e "$state/pack.json"

# A replacement parent symlink must not redirect deletion into user data,
# even when the executable there is exactly the one recorded.
new_home
"$binary" install --cli-only
runtime=$(readlink "$link")
mv "$data/runtime" "$HOME/other"
ln -s "$HOME/other" "$data/runtime"
reject 'symlinked runtime directory' "$binary" uninstall
grep -F "preserved $runtime" result
cmp "$HOME/other/$cli_version/health-brain" "$binary"
test ! -L "$link"

new_home
"$binary" install
runtime=$(readlink "$link")
for journal in journal update uninstall; do
    echo '{}' > "$state/$journal.json"
    snapshot > before
    reject "unknown or pending $journal journal" "$binary" uninstall
    unchanged
    rm "$state/$journal.json"
done
interrupt_removal() {
    code=0
    HB_INSTALL_INTERRUPT=$1 "$link" uninstall || code=$?
    test "$code" = 86
    test ! -L "$link"
    test -s "$state/uninstall.json"
}
interrupt_removal uninstall-link
snapshot > before
"$binary" uninstall --dry-run > preview
unchanged
grep -Fx "would remove $runtime" preview
"$binary" uninstall
test ! -e "$runtime"
test ! -e "$state/receipt.json"
test ! -e "$state/uninstall.json"
"$binary" install
healthy
# An interrupted removal must not acquire a replacement even if its bytes match.
interrupt_removal uninstall-link
mv "$runtime" "$HOME/original"
cp -p "$HOME/original" "$runtime"
snapshot > before
reject 'install while removal pending' "$binary" install
unchanged
reject 'resume after runtime replacement' "$binary" uninstall
grep -F "preserved $runtime" result
cmp "$runtime" "$binary"
test ! -e "$state/uninstall.json"
rm "$runtime"
"$binary" install
healthy
interrupt_removal uninstall-receipt
test ! -e "$state/receipt.json"
snapshot > before
"$binary" uninstall --dry-run
unchanged
"$binary" uninstall
test ! -e "$state/uninstall.json"
"$binary" install
healthy
echo "uninstall suite passed: $target"
