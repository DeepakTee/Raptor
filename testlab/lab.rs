// Reads the lab's settings. Included by the database tests of several crates:
//
//     #[path = "../../../testlab/lab.rs"]
//     mod lab;

use std::{fs, path::PathBuf, process::Command};

pub fn folder() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../testlab")
}

/// A port that the lab published, such as `MYSQL84` or `SSH`. Fails, and does
/// not skip, if the lab is not running.
pub fn port(name: &str) -> u16 {
    let path = folder().join("run/env");
    let text = fs::read_to_string(path).expect("start the lab first: testlab/lab.sh up");
    let prefix = format!("LAB_{name}=");
    let line = text.lines().find_map(|l| l.strip_prefix(&prefix));
    line.and_then(|p| p.parse().ok()).unwrap_or_else(|| panic!("the lab has no `{name}`"))
}

/// The certificate authority that signed the servers' certificates.
pub fn authority() -> PathBuf {
    folder().join("run/tls/ca.pem")
}

/// A file made for SSH, such as `client_plain`.
pub fn ssh_file(name: &str) -> PathBuf {
    folder().join("run/ssh").join(name)
}

/// Runs `testlab/lab.sh` and returns what it prints.
pub fn run(arguments: &[&str]) -> String {
    let output = Command::new(folder().join("lab.sh")).args(arguments).output();
    let output = output.expect("the lab's script starts");
    let error = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "lab.sh {arguments:?} failed: {error}");
    String::from_utf8_lossy(&output.stdout).into_owned()
}

pub const APP: (&str, &str) = ("app", "lab-app-password");
pub const READER: (&str, &str) = ("reader", "lab-reader-password");
pub const ROOT: (&str, &str) = ("root", "lab-root-password");
pub const SSH_USER: &str = "tester";
pub const SSH_PASSWORD: &str = "lab-ssh-password";
pub const KEY_PASSPHRASE: &str = "lab-key-passphrase";
