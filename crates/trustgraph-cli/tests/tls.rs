//! HTTPS has a TLS crypto provider: ureq is built without one, and `trust`
//! gives each agent ring (#117).

#![allow(clippy::unwrap_used)] // Panicking is how tests fail.

mod common;

use std::io::{Read, Write};
use std::net::{Shutdown, TcpListener};
use std::thread;

use assert_cmd::Command;
use predicates::prelude::*;

#[test]
fn https_fetches_reach_the_tls_handshake() {
    // A plain TCP server that answers a TLS ClientHello with plain HTTP. It
    // reads the ClientHello first and drains until the client closes: a socket
    // closed with unread bytes sends a reset, and Windows then aborts the
    // client's read (os error 10053) before it sees the reply.
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let origin = format!("https://{}", listener.local_addr().unwrap());
    thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = stream.unwrap();
            let mut hello = [0_u8; 4096];
            let _ = stream.read(&mut hello);
            let _ = stream.write_all(b"HTTP/1.1 400 Bad Request\r\nConnection: close\r\n\r\n");
            let _ = stream.shutdown(Shutdown::Write);
            let _ = std::io::copy(&mut stream, &mut std::io::sink());
        }
    });

    // With no provider, ureq panics (exit 101) as soon as TCP connects; with
    // one, the handshake fails and `trust` reports it as an ordinary error.
    let home = common::tempdir().unwrap();
    let mut cmd = Command::cargo_bin("trust").unwrap();
    cmd.env("TRUST_HOME", home.path()).env_remove("TRUST_KEY").env_remove("TRUST_OFFLINE");
    for var in ["HTTP_PROXY", "HTTPS_PROXY", "ALL_PROXY", "http_proxy", "https_proxy", "all_proxy"] {
        cmd.env_remove(var);
    }
    cmd.args(["follow", &format!("{origin}/index.json")])
        .assert()
        .code(1)
        .stderr(predicate::str::contains(format!("fetching {origin}/index.json")))
        // rustls read the plain-HTTP reply as a TLS record, so TLS ran.
        .stderr(predicate::str::contains("corrupt message"))
        .stderr(predicate::str::contains("offline").not())
        .stderr(predicate::str::contains("panicked").not());
}
