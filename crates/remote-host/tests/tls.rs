//! Real TLS against a throwaway certificate authority: the desktop's WebSocket and HTTP clients
//! must verify certificates, refuse the wrong host name, and trust an extra CA only when told to.
use futures_util::{SinkExt, StreamExt};
use rustls::{ServerConfig, crypto::aws_lc_rs};
use rustls_pki_types::{CertificateDer, PrivateKeyDer, pem::PemObject};
use std::sync::Arc;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio_rustls::TlsAcceptor;
use tokio_tungstenite::tungstenite::Message;

struct Server { port: u16, ca_pem: std::path::PathBuf }

/// A TLS server on 127.0.0.1 with a certificate for `localhost`; `ws` picks echo-websocket or a tiny HTTP reply.
async fn server(ws: bool) -> Server {
    let ck = rcgen::generate_simple_self_signed(vec!["localhost".to_string()]).unwrap();
    let dir = std::env::temp_dir().join(format!("kochukunj-tls-test-{}-{}", std::process::id(), ck.cert.pem().len() as u64 ^ rand_suffix()));
    std::fs::create_dir_all(&dir).unwrap();
    let ca_pem = dir.join("ca.pem");
    std::fs::write(&ca_pem, ck.cert.pem()).unwrap();
    let cert = CertificateDer::from_pem_slice(ck.cert.pem().as_bytes()).unwrap();
    let key = PrivateKeyDer::from_pem_slice(ck.signing_key.serialize_pem().as_bytes()).unwrap();
    let cfg = ServerConfig::builder_with_provider(Arc::new(aws_lc_rs::default_provider())).with_safe_default_protocol_versions().unwrap()
        .with_no_client_auth().with_single_cert(vec![cert], key).unwrap();
    let acceptor = TlsAcceptor::from(Arc::new(cfg));
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = l.local_addr().unwrap().port();
    tokio::spawn(async move {
        loop {
            let Ok((tcp, _)) = l.accept().await else { return };
            let a = acceptor.clone();
            tokio::spawn(async move {
                let Ok(mut tls) = a.accept(tcp).await else { return }; // a client that rejects our certificate ends up here
                if ws {
                    let Ok(mut s) = tokio_tungstenite::accept_async(tls).await else { return };
                    while let Some(Ok(m)) = s.next().await { if m.is_text() { let _ = s.send(m).await; } }
                } else {
                    // read the whole request head first: closing with unread data can reset the connection and lose the reply
                    let mut head = Vec::new();
                    let mut buf = [0u8; 1024];
                    while !head.windows(4).any(|w| w == b"\r\n\r\n") {
                        match tls.read(&mut buf).await { Ok(0) | Err(_) => break, Ok(n) => head.extend_from_slice(&buf[..n]) }
                    }
                    let _ = tls.write_all(b"HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: 11\r\nconnection: close\r\n\r\n{\"ok\":true}").await;
                    let _ = tls.shutdown().await;
                }
            });
        }
    });
    Server { port, ca_pem }
}
fn rand_suffix() -> u64 { std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos() as u64 }

#[tokio::test]
async fn wss_works_only_with_a_trusted_certificate_and_the_right_host_name() {
    let s = server(true).await;
    let url = format!("wss://localhost:{}/signal", s.port);

    let untrusted = kochukunj_remote_host::tls::connect_with(&url, None).await;
    assert!(untrusted.is_err(), "a self-signed certificate must be refused by default");

    let mut ws = kochukunj_remote_host::tls::connect_with(&url, Some(&s.ca_pem)).await.expect("trusted with the extra CA");
    ws.send(Message::Text("ping".into())).await.unwrap();
    assert_eq!(ws.next().await.unwrap().unwrap().into_text().unwrap().as_str(), "ping");

    // the certificate is for `localhost`, not for the address 127.0.0.1
    let wrong = kochukunj_remote_host::tls::connect_with(&format!("wss://127.0.0.1:{}/signal", s.port), Some(&s.ca_pem)).await;
    assert!(wrong.is_err(), "the host name must match the certificate");

    // a different CA does not vouch for it
    let other = server(true).await;
    assert!(kochukunj_remote_host::tls::connect_with(&url, Some(&other.ca_pem)).await.is_err());
}

#[tokio::test]
async fn https_verifies_the_same_way() {
    let s = server(false).await;
    let url = format!("https://localhost:{}/v1/x", s.port);
    assert!(kochukunj_remote_host::tls::http_client_with(None).unwrap().get(&url).send().await.is_err(), "untrusted by default");
    let r = kochukunj_remote_host::tls::http_client_with(Some(&s.ca_pem)).unwrap().get(&url).send().await.expect("trusted with the extra CA");
    assert_eq!(r.json::<serde_json::Value>().await.unwrap()["ok"], true);
}

#[tokio::test]
async fn cleartext_to_another_machine_is_refused_before_any_connection() {
    let e = kochukunj_remote_host::tls::connect_with("ws://192.168.1.20:8789/signal", None).await.err().unwrap().to_string();
    assert!(e.contains("unencrypted"), "{e}");
    let e = kochukunj_remote_host::email_start("http://acct.example.com", "a@b.c").await.err().unwrap().to_string();
    assert!(e.contains("unencrypted"), "{e}");
    assert!(kochukunj_remote_host::enroll("http://10.0.2.2:8788", "wss://sig.example.com/signal", "s").await.is_err());
}

#[test]
fn a_bad_extra_ca_file_is_reported_clearly() {
    let p = std::env::temp_dir().join(format!("kochukunj-not-a-cert-{}.pem", std::process::id()));
    std::fs::write(&p, "this is not a certificate").unwrap();
    let e = kochukunj_remote_host::tls::http_client_with(Some(&p)).err().expect("a file with no certificate is an error").to_string();
    assert!(e.contains("no certificate"), "{e}");
    assert!(kochukunj_remote_host::tls::http_client_with(Some(std::path::Path::new("/definitely/missing.pem"))).is_err());
}
