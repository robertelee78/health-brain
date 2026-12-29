# Sourced inside the disposable release fixture. No transport or verification
# tools are on PATH during diagnostics, even for the loopback origin.
new_home
other_bin=$fixture/other-bin
mkdir "$other_bin"
cp "$binary" "$other_bin/health-brain"

offline() (
    PATH=$other_bin
    export PATH
    "$@"
)

listing() {
    (cd "$HOME" && find . -exec ls -ld {} + | LC_ALL=C sort)
}

before_diagnostics() {
    : > "$request_log"
    snapshot > before
    listing > modes.before
}

after_diagnostics() {
    unchanged
    listing > modes.after
    diff -u modes.before modes.after
    test ! -s "$request_log"
}

sick() {
    before_diagnostics
    reject "$1" offline health-brain doctor
    grep -F "$2" result
    grep -F "$3" result
    after_diagnostics
}

sick 'no installation' 'no managed receipt' 'health-brain install'
export XDG_DATA_HOME="$HOME/custom data" XDG_STATE_HOME="$HOME/custom state"
data=$XDG_DATA_HOME/health-brain
state=$XDG_STATE_HOME/health-brain/install
link="$HOME/custom bin/health-brain"
"$binary" install --bin-dir "$HOME/custom bin"
runtime=$(readlink "$link")
before_diagnostics
offline "$link" status > managed
grep -F "recorded: health-brain $cli_version ($target, default)" managed
grep -F "$link -> $runtime" managed
grep -F "receipt: $state/receipt.json" managed
grep -F "pack: book $book_version, query $query_version" managed
if grep -F 'differs' managed; then exit 1; fi
offline "$link" doctor > control
grep -F 'managed installation healthy' control
# An identically versioned copy earlier on PATH is not a broken install.
offline health-brain status > alternate
grep -F "running: health-brain $cli_version at " alternate
grep -F '/other-bin/health-brain' alternate
grep -F 'differs' alternate
grep -F "$link -> $runtime" alternate
offline health-brain doctor > alternate
grep -F 'check PATH' alternate
grep -F 'managed installation healthy' alternate
after_diagnostics

rm "$link"
ln -s "$HOME/nowhere" "$link"
sick 'wrong link target' 'unexpected link target' 'health-brain install'
rm "$link"
sick 'missing managed link' "$link" 'health-brain install'
ln -s "$runtime" "$link"
chmod 600 "$runtime"
sick 'runtime not executable' "$runtime" 'restore mode 700'
chmod 700 "$runtime"
chmod 644 "$state/receipt.json"
sick 'exposed receipt' 'receipt.json' 'restore mode 600'
chmod 600 "$state/receipt.json"
managed_book=$data/pack/book/$book_version
printf 'Historical edition fixture\n' > "$managed_book"
sick 'same-length book edit' 'digest mismatch' 'preserve local changes'
cp "$book" "$managed_book"
mv "$runtime" "$fixture/saved-runtime"
printf 'not the signed executable' > "$runtime"
chmod 700 "$runtime"
sick 'replaced runtime' 'length mismatch' 'preserve local changes'
mv -f "$fixture/saved-runtime" "$runtime"
rm "$data/pack/query/$query_version"
sick 'missing query' "$data/pack/query/$query_version" 'health-brain install'
printf 'unknown' > "$state/receipt.json"
before_diagnostics
test "$(offline health-brain --version)" = "health-brain $cli_version"
reject 'status with damaged receipt' offline health-brain status
grep -F "running: health-brain $cli_version" result
grep -F "$state/receipt.json" result
after_diagnostics
sick 'damaged receipt' 'receipt.json' 'matching backup'

for point in switch receipt; do
    new_home
    interrupt "$point" "$binary" install --cli-only
    case $point in
        switch) phase=staged ;;
        receipt) phase=switched ;;
    esac
    sick "interrupted install at $point" "recorded phase: \"$phase\"" 'retry health-brain install'
    "$binary" install --cli-only
done
before_diagnostics
offline "$link" status > managed
grep -F "($target, cli-only)" managed
offline "$link" doctor > control
grep -F 'managed installation healthy' control
after_diagnostics
for operation in update uninstall; do
    printf 'unreadable journal' > "$state/$operation.json"
    sick "damaged $operation journal" "unfinished $operation" "retrying health-brain $operation"
    rm "$state/$operation.json"
done
printf 'offline diagnostics passed: %s\n' "$target"
