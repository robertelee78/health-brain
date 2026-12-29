//! Render only the loopback proof; there is no public release origin yet.
use std::net::SocketAddrV4;

fn main() {
    let origin = env!("HB_RELEASE_ORIGIN");
    let addr: SocketAddrV4 = origin
        .strip_prefix("http://")
        .expect("expected fixture HTTP origin")
        .parse()
        .expect("expected IPv4 socket address");
    assert!(addr.ip().is_loopback() && addr.port() != 0);

    // Require a single bare Ed25519 key, never options or a shell fragment.
    let key = env!("HB_RELEASE_PUBKEY");
    let blob = key.strip_prefix("ssh-ed25519 ").expect("expected Ed25519");
    assert!(blob.len() == 68 && blob.starts_with("AAAAC3NzaC1lZDI1NTE5AAAAI"));
    assert!(blob
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/')));

    print!(
        "{}",
        include_str!("install.sh.in")
            .replace("@HB_RELEASE_ORIGIN@", origin)
            .replace("@HB_RELEASE_PUBKEY@", key)
    );
}
