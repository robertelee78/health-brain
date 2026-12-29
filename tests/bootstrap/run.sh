#!/bin/sh
set -eu
if [ "$#" -eq 0 ]; then
    exec sh tests/bootstrap/harness.sh "$0" isolated
fi
. tests/bootstrap/release.sh
rustc --edition=2021 tests/bootstrap/recorder.rs -o "$binary"
sign_binary
ssh-keygen -q -t ed25519 -N '' -C wrong -f "$fixture/wrong"
wrong=$(cut -d ' ' -f 1-2 "$fixture/wrong.pub")

# Give the installer only host utilities, no toolchain or checkout.
tools=$fixture/tools
mkdir "$tools" "$HOME/.config"
for tool in sh curl ssh-keygen uname mktemp chmod rm; do
    ln -s "$(command -v "$tool")" "$tools/$tool"
done
cd "$HOME"
printf 'untouched\n' > .config/client
cp -R "$HOME" "$fixture/before"
export ARGV_LOG=$fixture/handoff
url=$HB_RELEASE_ORIGIN/install.sh
path=/v1/$target/health-brain
printf '/install.sh\n%s\n%s.sig\n' "$path" "$path" > "$fixture/requests.expected"

# Attempt both overrides even on the positive path. The signed recorder and
# rendered bootstrap must still agree on the original build-time inputs.
invoke() (
    export PATH=$tools HB_RELEASE_ORIGIN=http://127.0.0.1:1 HB_RELEASE_PUBKEY=$wrong
    unset RUSTUP_HOME
    if [ "$#" -eq 0 ]; then
        curl -fsSL "$url" | sh
    else
        curl -fsSL "$url" | sh -s -- "$@"
    fi
)

clean() {
    diff -r "$fixture/before" "$HOME"
    test -z "$(ls -A "$TMPDIR")"
}

accept() {
    : > "$request_log"
    {
        printf '%s\n%s\n' "$HB_RELEASE_ORIGIN" "$HB_RELEASE_PUBKEY"
        printf '%s\000' install "$@"
    } > "$fixture/want"
    HB_RELEASE_ORIGIN=http://127.0.0.1:1 HB_RELEASE_PUBKEY=$wrong "$binary" install "$@"
    cmp "$fixture/want" "$ARGV_LOG"
    rm "$ARGV_LOG"
    invoke "$@"
    cmp "$fixture/want" "$ARGV_LOG"
    cmp "$fixture/requests.expected" "$request_log"
    clean
    echo "verified: install $*"
}
accept
accept --dry-run
accept --cli-only
accept --dry-run --cli-only --bin-dir "$HOME/a 'quoted' * path"
accept '' 'two
lines' '$(exit 1)'
FAIL_INSTALL=1 invoke || status=$?
test "${status:-0}" = 37
clean

reject() {
    echo "reject: $1"
    rm -f "$ARGV_LOG"
    : > "$request_log"
    if invoke --cli-only 2> "$fixture/errors"; then
        echo 'unexpected bootstrap success' >&2
        exit 1
    fi
    test ! -e "$ARGV_LOG"
    clean
    case $2 in
        preflight) test "$(cat "$request_log")" = /install.sh ;;
        partial)
            printf '/install.sh\n%s\n' "$path" | cmp - "$request_log"
            grep -q 'curl: (18)' "$fixture/errors" ;;
        fetched|signature)
            cmp "$fixture/requests.expected" "$request_log"
            if [ "$2" = signature ]; then
                grep -q 'binary signature verification failed' "$fixture/errors"
            fi ;;
    esac
    cat "$fixture/errors"
}

mv "$origin_root/install.sh" "$fixture/full"
sed '$d' "$fixture/full" > "$origin_root/install.sh"
reject 'cut before closing brace' preflight
sed '/^    curl /q' "$fixture/full" > "$origin_root/install.sh"
reject 'cut after first fetch command' preflight
mv "$fixture/full" "$origin_root/install.sh"

mv "$tools/uname" "$fixture/uname"
printf '#!/bin/sh\necho unsupported\n' > "$tools/uname"
chmod 700 "$tools/uname"
reject 'unsupported host' preflight
mv "$fixture/uname" "$tools/uname"
mv "$tools/ssh-keygen" "$fixture/ssh-keygen"
reject 'missing ssh-keygen' preflight
mv "$fixture/ssh-keygen" "$tools/ssh-keygen"

printf '%s\n' "$path" > "$fixture/truncate"
reject 'partial binary' partial
printf '%s.sig\n' "$path" > "$fixture/truncate"
reject 'partial signature' fetched
rm "$fixture/truncate"

sign "$binary" health-brain-binary-v1 "$fixture/wrong"
reject 'wrong key supplied via runtime override' signature
sign "$binary" health-brain-manifest-v1
reject 'manifest namespace on binary' signature
sign_binary
printf 'tampered' >> "$binary"
reject 'modified binary' signature
rm "$binary.sig"
reject 'missing signature' fetched

echo "bootstrap suite passed: $target"
