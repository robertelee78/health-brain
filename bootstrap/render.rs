//! Production is the default. Fixture builds supply both trust inputs.
use std::net::SocketAddrV4;

fn main() {
    let (origin, key) = match (
        option_env!("HB_RELEASE_ORIGIN"),
        option_env!("HB_RELEASE_PUBKEY"),
    ) {
        (None, None) => (
            "https://github.com/robertelee78/health-brain/releases/latest/download",
            include_str!("../src/install/release.pub").trim(),
        ),
        (Some(origin), Some(key)) => {
            let addr: SocketAddrV4 = origin
                .strip_prefix("http://")
                .expect("expected fixture HTTP origin")
                .parse()
                .expect("expected IPv4 socket address");
            assert!(addr.ip().is_loopback() && addr.port() != 0);
            (origin, key)
        }
        _ => panic!("incomplete fixture configuration"),
    };

    // Require a single bare Ed25519 key, never options or a shell fragment.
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
