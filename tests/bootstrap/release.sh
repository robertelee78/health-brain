# Source under tests/bootstrap/harness.sh. Build the binary in the same
# environment so the bootstrap and CLI embed identical trust inputs.
binary=$origin_root/v1/$target/health-brain
manifest=$origin_root/v1/manifest.json
rustc --edition=2021 bootstrap/render.rs -o "$fixture/render"
"$fixture/render" > "$origin_root/install.sh"

sign() {
    rm -f "$1.sig"
    ssh-keygen -q -Y sign -f "${3:-$fixture/key}" -n "$2" "$1"
}

sign_binary() {
    sign "$binary" health-brain-binary-v1
}

sign_manifest() {
    sign "$manifest" health-brain-manifest-v1
}
