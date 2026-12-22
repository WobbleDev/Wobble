//! What `wobble-core` depends on: it must work without the desktop app, the network or an async
//! runtime. This reads the packages used on the machine running the test, not every platform's.

use std::collections::BTreeSet;
use std::process::Command;

/// `openssl-sys` is deliberately absent, because SQLCipher needs it.
const FORBIDDEN_NAMES: &[&str] = &[
    "wobble-sync",
    "wobble-dev-shim",
    "wobble-tauri",
    "tokio",
    "async-std",
    "mio",
    "socket2",
    "hyper",
    "reqwest",
    "ureq",
    "rustls",
    "native-tls",
    "quinn",
    "tungstenite",
];

const FORBIDDEN_PREFIXES: &[&str] = &["tauri", "arti", "tor-"];

fn is_forbidden(name: &str) -> bool {
    FORBIDDEN_NAMES.contains(&name)
        || FORBIDDEN_PREFIXES
            .iter()
            .any(|prefix| name.starts_with(prefix))
}

#[test]
fn forbidden_names_and_prefixes_are_recognised() {
    assert!(is_forbidden("tokio"));
    assert!(is_forbidden("tor-rtcompat"));
    assert!(!is_forbidden("openssl-sys"));
}

#[test]
fn core_does_not_depend_on_the_app_or_the_network() {
    let output = Command::new(env!("CARGO"))
        .args(["tree", "--locked", "--offline", "-p", "wobble-core"])
        .args(["-e", "normal,build", "--prefix", "none"])
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .output()
        .expect("cargo tree should start");
    assert!(
        output.status.success(),
        "cargo tree failed:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );

    let tree = String::from_utf8(output.stdout).expect("cargo tree prints UTF-8");
    let names: BTreeSet<&str> = tree
        .lines()
        .filter_map(|line| line.split_whitespace().next())
        .collect();
    assert!(
        names.contains("wobble-core"),
        "cargo tree did not list wobble-core:\n{tree}"
    );

    let forbidden: Vec<&str> = names
        .into_iter()
        .filter(|name| is_forbidden(name))
        .collect();
    assert!(
        forbidden.is_empty(),
        "wobble-core must not depend on: {}",
        forbidden.join(", ")
    );
}
