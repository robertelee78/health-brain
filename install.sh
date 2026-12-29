#!/bin/sh
# For a pinned bootstrap, obtain install.sh at an immutable
# release commit, compare its SHA-256 to the independently published digest,
# and compare the embedded key's `ssh-keygen -lf key.pub -E sha256` fingerprint
# with the release fingerprint before running `sh install.sh`.
{
    set -eu
    origin='https://github.com/robertelee78/health-brain/releases/latest/download'
    pubkey='ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIFZz3PqEfrNWgkUp6rM5flfG4UWDAMQy1tWy451XZipS'

    case "$(uname -s):$(uname -m)" in
        Darwin:arm64) target=macos-arm64 ;;
        Linux:aarch64|Linux:arm64) target=linux-arm64 ;;
        Linux:x86_64) target=linux-x86_64 ;;
        *) echo 'health-brain: unsupported host' >&2; exit 1 ;;
    esac
    for tool in curl ssh-keygen; do
        if ! command -v "$tool" >/dev/null 2>&1; then
            echo "health-brain: missing $tool" >&2
            exit 1
        fi
    done

    umask 077
    dir=$(mktemp -d "${TMPDIR:-/tmp}/health-brain.XXXXXXXXXX")
    trap 'rm -rf -- "$dir"' EXIT
    trap 'exit 1' HUP INT TERM
    printf 'release %s\n' "$pubkey" > "$dir/signers"
    binary=$dir/health-brain
    case "$origin" in
        https://*) url=$origin/health-brain-$target; protocols='=https' ;;
        http://127.*) url=$origin/v1/$target/health-brain; protocols='=http' ;;
        *) exit 1 ;;
    esac
    curl -q -fsSL --proto "$protocols" --proto-redir "$protocols" -o "$binary" "$url"
    curl -q -fsSL --proto "$protocols" --proto-redir "$protocols" -o "$binary.sig" "$url.sig"
    if ! ssh-keygen -q -Y verify -f "$dir/signers" -I release -n health-brain-binary-v1 \
        -s "$binary.sig" < "$binary"; then
        echo 'health-brain: binary signature verification failed' >&2
        exit 1
    fi
    chmod 700 "$binary"
    "$binary" install "$@"
}
