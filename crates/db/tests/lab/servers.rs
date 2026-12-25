//! The lab itself: every server is what its name says.

use std::{io::Read, net::TcpStream, time::Duration};

use crate::lab;

/// What a server says first, before any login.
fn greeting(name: &str) -> Vec<u8> {
    let mut stream = TcpStream::connect(("127.0.0.1", lab::port(name))).expect("it listens");
    stream.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    let mut buffer = [0; 256];
    let count = stream.read(&mut buffer).expect("it says something");
    buffer[..count].to_vec()
}

#[test]
fn the_versions_are_the_supported_ones() {
    for (server, version) in [("MYSQL80", "8.0."), ("MYSQL84", "8.4."), ("MYSQL97", "9.7.")] {
        let text = String::from_utf8_lossy(&greeting(server)).into_owned();
        assert!(text.contains(version), "{server} says {text:?}");
    }
}

#[test]
fn only_one_server_is_without_tls() {
    for (server, expected) in [("NOTLS", false), ("MYSQL84", true), ("WRONGHOST", true)] {
        let bytes = greeting(server);
        // After the version: the thread id, 8 bytes, a zero, then the capabilities.
        let end = 5 + bytes[5..].iter().position(|&b| b == 0).unwrap();
        let capabilities = u16::from_le_bytes([bytes[end + 14], bytes[end + 15]]);
        assert_eq!(capabilities & 0x0800 != 0, expected, "{server}");
    }
}

#[test]
fn the_ssh_servers_answer() {
    for server in ["SSH", "JUMP"] {
        assert!(greeting(server).starts_with(b"SSH-2.0-"), "{server}");
    }
}
