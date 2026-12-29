# Sourced in a subshell. The public URL is a contract, not a live service.
# Only the outer curl uses this test CA and connect-to rule. The bootstrap's
# own curl -q fetches from the independently embedded loopback release origin.
set -eu
new_home
if test -n "$reviewed"; then
    cp "$reviewed" "$book"
    release
fi
trap 'if test -n "${server:-}"; then kill "$server" 2>/dev/null || :; wait "$server" || :; fi; cp "$fixture/small-book" "$book"; release' EXIT
mkdir -p tls/www/robertelee78/health-brain/main tools
cp "$origin_root/install.sh" tls/www/robertelee78/health-brain/main/install.sh
cat > tls/cert.conf <<'EOF'
[req]
distinguished_name=dn
x509_extensions=ext
prompt=no
[dn]
CN=raw.githubusercontent.com
[ext]
subjectAltName=DNS:raw.githubusercontent.com
EOF
openssl req -x509 -newkey rsa:2048 -nodes -days 1 -config tls/cert.conf \
    -keyout tls/key -out tls/cert 2> tls/setup.log
(cd tls/www && exec openssl s_server -quiet -WWW -accept "127.0.0.1:$tls_port" \
    -cert ../cert -key ../key) >tls/server.log 2>&1 &
server=$!
# Bounded readiness probe, with an explicit numeric loopback destination.
curl -q -fsS --retry 4 --retry-connrefused --retry-max-time 10 --cacert tls/cert \
    --resolve "raw.githubusercontent.com:$tls_port:127.0.0.1" \
    "https://raw.githubusercontent.com:$tls_port/robertelee78/health-brain/main/install.sh" > fetched
cmp fetched "$origin_root/install.sh"
cat > tls/.curlrc <<EOF
connect-to = "raw.githubusercontent.com:443:127.0.0.1:$tls_port"
resolve = "raw.githubusercontent.com:443:127.0.0.1"
cacert = "$fixture/tls/cert"
write-out = "%{stderr}bootstrap %{url_effective} via %{remote_ip}:%{remote_port} status %{http_code} bytes %{size_download}\\n"
EOF
for tool in sh uname curl ssh-keygen mktemp chmod rm; do
    ln -s "$(command -v "$tool")" "tools/$tool"
done
literal() (
    cd "$HOME"
    export CURL_HOME="$fixture/tls" PATH="$fixture/tools"
    unset RUSTUP_HOME CARGO_HOME CARGO_TARGET_DIR HB_RELEASE_ORIGIN HB_RELEASE_PUBKEY
    curl -fsSL https://raw.githubusercontent.com/robertelee78/health-brain/main/install.sh | sh
)
cp "$HOME/.config/client" client.before
snapshot > before
mv "$book" withheld
reject 'missing default book on first install' literal
mv withheld "$book"
test ! -e "$link" && test ! -e "$state/receipt.json" && test ! -e "$state/pack.json"
cmp client.before "$HOME/.config/client"
cat "$request_log"
grep -Fx /v1/book "$request_log"
new_home
literal
healthy
cat "$request_log"
for asset in manifest.json manifest.json.sig "$target/health-brain" "$target/health-brain.sig" book query; do
    grep -Fxq "/v1/$asset" "$request_log"
done
installed=$data/pack/book/$book_version
echo "installed $target cli=$(sha "$link") book=$(sha "$installed") query=$(sha "$query") script=$(sha fetched)"
if test -n "$reviewed"; then
    cmp "$reviewed" "$installed"
    . "$repo_root/tests/install/navigation.sh"
    cmp "$reviewed" "$installed"
else
    echo 'lifecycle only: reviewed edition not supplied; not navigation acceptance'
fi
"$link" doctor
"$link" uninstall
test ! -e "$link"
cmp "$book" "$installed"
literal
healthy
cmp client.before "$HOME/.config/client"
echo "literal bootstrap passed: $target"
