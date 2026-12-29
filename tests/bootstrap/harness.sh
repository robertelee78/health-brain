#!/bin/sh
# From the repository root: sh tests/bootstrap/harness.sh SUITE [ARGS...]
# SUITE runs under sh. Source tests/bootstrap/release.sh to render and sign.
set -eu
umask 077
case "$(uname -s):$(uname -m)" in
    Darwin:arm64) target=macos-arm64 ;;
    Linux:aarch64|Linux:arm64) target=linux-arm64 ;;
    Linux:x86_64) target=linux-x86_64 ;;
    *) echo 'unsupported fixture host' >&2; exit 1 ;;
esac
if [ -n "${EXPECTED_TARGET:-}" ] && [ "$target" != "$EXPECTED_TARGET" ]; then
    echo "expected $EXPECTED_TARGET, got $target" >&2
    exit 1
fi
case $target in
    linux-*)
        # CI provides a fresh namespace. On other Linux hosts use unprivileged
        # user namespaces when available; never fall back to host networking.
        if [ "$(ip -o link show | awk '{print $2}')" != lo: ]; then
            exec unshare -Urn sh -ec 'ip link set lo up; exec sh "$@"' sh "$0" "$@"
        fi ;;
esac

tmp=${TMPDIR:-/tmp}
fixture=$(mktemp -d "${tmp%/}/hb-proof.XXXXXXXXXX")
trap 'rm -rf -- "$fixture"' EXIT
trap 'exit 1' HUP INT TERM
origin_root=$fixture/www
request_log=$fixture/requests
mkdir -p "$origin_root/v1/$target" "$fixture/home" "$fixture/temp space"
ssh-keygen -q -t ed25519 -N '' -C fixture -f "$fixture/key"
HB_RELEASE_PUBKEY=$(cut -d ' ' -f 1-2 "$fixture/key.pub")
echo "Signed fixture: $target"
ssh-keygen -lf "$fixture/key.pub" -E sha256
rustc --edition=2021 tests/bootstrap/origin.rs -o "$fixture/origin"
# Preserve build tool locations, not the operator's settings, proxy, or credentials.
env -i PATH="$PATH" RUSTUP_HOME="${RUSTUP_HOME:-$HOME/.rustup}" \
    HOME="$fixture/home" TMPDIR="$fixture/temp space" \
    fixture="$fixture" origin_root="$origin_root" request_log="$request_log" \
    HB_RELEASE_PUBKEY="$HB_RELEASE_PUBKEY" target="$target" \
    "$fixture/origin" "$@"
