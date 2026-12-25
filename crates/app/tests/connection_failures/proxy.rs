//! A connection that can be cut or go silent at any byte.

use std::{
    io::{Read, Write},
    net::{Shutdown, TcpListener, TcpStream},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    thread,
};

pub struct Proxy {
    pub port: u16,
    shared: Arc<Shared>,
}

struct Shared {
    /// Bytes that the server may still send before the line is cut.
    left: AtomicU64,
    /// Passes nothing on, and tells nobody.
    silent: AtomicBool,
    /// What the server has sent in total.
    pub sent: AtomicU64,
}

impl Proxy {
    pub fn to(server: u16) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let shared = Arc::new(Shared {
            left: AtomicU64::new(u64::MAX),
            silent: AtomicBool::new(false),
            sent: AtomicU64::new(0),
        });
        let inner = shared.clone();
        thread::spawn(move || {
            for client in listener.incoming().flatten() {
                let Ok(server) = TcpStream::connect(("127.0.0.1", server)) else { continue };
                for (from, to, counts) in [
                    (client.try_clone().unwrap(), server.try_clone().unwrap(), false),
                    (server, client, true),
                ] {
                    let shared = inner.clone();
                    thread::spawn(move || shared.copy(from, to, counts));
                }
            }
        });
        Self { port, shared }
    }

    /// Cuts the line after the server has sent this much more.
    pub fn cut_after(&self, bytes: u64) {
        self.shared.left.store(bytes, Ordering::SeqCst);
    }

    pub fn repair(&self) {
        self.cut_after(u64::MAX);
        self.shared.silent.store(false, Ordering::SeqCst);
    }

    pub fn go_silent(&self) {
        self.shared.silent.store(true, Ordering::SeqCst);
    }

    pub fn sent(&self) -> u64 {
        self.shared.sent.load(Ordering::SeqCst)
    }
}

impl Shared {
    fn copy(&self, mut from: TcpStream, mut to: TcpStream, counts: bool) {
        let mut buffer = [0; 4096];
        while let Ok(length @ 1..) = from.read(&mut buffer) {
            if self.silent.load(Ordering::SeqCst) {
                continue;
            }
            let mut allowed = length;
            if counts {
                let left = self.left.load(Ordering::SeqCst);
                allowed = length.min(usize::try_from(left).unwrap_or(usize::MAX));
                if left != u64::MAX {
                    self.left.fetch_sub(allowed as u64, Ordering::SeqCst);
                }
                self.sent.fetch_add(allowed as u64, Ordering::SeqCst);
            }
            if to.write_all(&buffer[..allowed]).is_err() || allowed < length {
                break;
            }
        }
        let _ = from.shutdown(Shutdown::Both);
        let _ = to.shutdown(Shutdown::Both);
    }
}
