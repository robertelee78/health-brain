# Sourced by suites run under tests/bootstrap/harness.sh. Build against the
# ephemeral origin, then exercise the installed binary without a checkout.
set -eu
. tests/bootstrap/release.sh
repo_root=$PWD
export CARGO_HOME=$1 CARGO_TARGET_DIR=$2 CARGO_PROFILE_DEV_DEBUG=0
# Render another isolated release at build time. Strip exactly the two
# permitted substitutions and compare both scripts with the same template.
ssh-keygen -q -t ed25519 -N '' -C wrong -f "$fixture/other"
other_key=$(cut -d ' ' -f 1-2 "$fixture/other.pub")
other_origin=http://127.0.0.1:$tls_port
HB_RELEASE_PUBKEY=$other_key HB_RELEASE_ORIGIN=$other_origin \
    rustc --edition=2021 bootstrap/render.rs -o "$fixture/other-render"
"$fixture/other-render" > "$fixture/variant"
compare_template() {
    grep -Fxq "    origin='$2'" "$1"
    grep -Fxq "    pubkey='$3'" "$1"
    sed -e "s|^    origin=.*|    origin='@HB_RELEASE_ORIGIN@'|" \
        -e "s|^    pubkey=.*|    pubkey='@HB_RELEASE_PUBKEY@'|" "$1" | cmp - bootstrap/install.sh.in
}
compare_template "$origin_root/install.sh" "$HB_RELEASE_ORIGIN" "$HB_RELEASE_PUBKEY"
compare_template "$fixture/variant" "$other_origin" "$other_key"
echo 'template parity: only embedded origin and public key differ'
cargo build --locked --offline --features fixture --quiet
cp "$CARGO_TARGET_DIR/debug/health-brain" "$binary"
sign_binary
cd "$fixture"
book=$origin_root/v1/book
query=$origin_root/v1/query
printf 'historical edition fixture\n' > "$book"
printf 'bounded index fixture\n' > "$query"

sha() { shasum -a 256 "$1" | cut -d ' ' -f 1; }
metadata() {
    printf '"version":"%s","length":%s,"sha256":"%s"' "$2" "$(wc -c < "$1")" "$(sha "$1")"
}
cli_version=0.0.1
book_version=1.0.0
query_version=1.0.0
release() {
    cat > "$manifest" <<EOF
{"schema":1,"version":"$cli_version","target":"$target",
 "cli":{$(metadata "$binary" "$cli_version")},
 "book":{$(metadata "$book" "$book_version"),"requires_cli":"=$cli_version"},
 "query":{$(metadata "$query" "$query_version"),"requires_cli":"=$cli_version","requires_book":"^1"}}
EOF
    sign_manifest
}
release
new_home() {
    HOME=$(mktemp -d "$fixture/home.XXXXXX")
    export HOME
    unset XDG_DATA_HOME XDG_STATE_HOME
    data=$HOME/.local/share/health-brain
    state=$HOME/.local/state/health-brain/install
    link=$HOME/.local/bin/health-brain
    mkdir -p "$HOME/.config"
    echo untouched > "$HOME/.config/client"
    : > "$request_log"
}
bootstrap() { curl -fsSL "$HB_RELEASE_ORIGIN/install.sh" | sh -s -- "$@"; }
reject() {
    label=$1; shift
    if "$@" > "$fixture/result" 2>&1; then
        echo "unexpected success: $label" >&2; exit 1
    fi
    test -s "$fixture/result"
    printf 'rejected: %s\n' "$label"
}
snapshot() {
    (cd "$HOME" && find . -print | LC_ALL=C sort | while IFS= read -r p; do
        printf '%s ' "$p"
        if [ -L "$p" ]; then readlink "$p"; elif [ -f "$p" ]; then sha "$p"; else echo directory; fi
    done)
}
unchanged() {
    snapshot > "$fixture/after"
    diff -u "$fixture/before" "$fixture/after"
}
interrupt() {
    point=$1; shift
    code=0
    HB_INSTALL_INTERRUPT=$point "$@" || code=$?
    test "$code" = 86 && test -s "$state/journal.json" || { echo "no interruption at $point: $code"; exit 1; }
    echo "interrupted: $point"
}
new_home
