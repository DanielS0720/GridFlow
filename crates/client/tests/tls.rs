use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener};
use std::sync::Arc;
use std::thread::JoinHandle;

use gridflow_client::api::fx::install_crypto_provider;
use gridflow_client::{ApiClient, Url};
use rcgen::{CertificateParams, KeyPair, date_time_ymd};
use rustls::crypto::CryptoProvider;
use rustls::pki_types::PrivateKeyDer;
use rustls::{ServerConfig, ServerConnection, StreamOwned};

fn certificate(name: &str, expired: bool) -> (CertificateParams, KeyPair) {
    let mut params = CertificateParams::new(vec![name.to_owned()]).unwrap();
    if expired {
        params.not_before = date_time_ymd(2020, 1, 1);
        params.not_after = date_time_ymd(2021, 1, 1);
    }
    (params, KeyPair::generate().unwrap())
}

fn serve_tls((params, key): (CertificateParams, KeyPair)) -> (SocketAddr, JoinHandle<bool>) {
    let certificate = params.self_signed(&key).unwrap().der().clone();
    let key = PrivateKeyDer::Pkcs8(key.serialize_der().into());
    install_crypto_provider();
    let provider = Arc::clone(CryptoProvider::get_default().unwrap());
    let config = ServerConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(vec![certificate], key)
        .unwrap();
    let config = Arc::new(config);
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let got_a_request = std::thread::spawn(move || {
        let connection = ServerConnection::new(config).unwrap();
        let (stream, _) = listener.accept().unwrap();
        let read = StreamOwned::new(connection, stream).read(&mut [0; 1024]);
        matches!(read, Ok(length) if length > 0)
    });
    (address, got_a_request)
}

async fn failure(host: &str, address: SocketAddr) -> (String, String) {
    let url = Url::parse(&format!("https://{host}:{}/", address.port())).unwrap();
    let error = ApiClient::new(url).unwrap().health().await.unwrap_err();
    (error.code().to_owned(), error.to_string())
}

#[tokio::test]
async fn self_signed_and_expired_certificates_give_the_tls_code() {
    for (name, expired) in [
        ("127.0.0.1", false),
        ("127.0.0.1", true),
        ("other.test", false),
    ] {
        let (address, got_a_request) = serve_tls(certificate(name, expired));
        let (code, shown) = failure("127.0.0.1", address).await;
        assert_eq!(code, "tls", "{name}, expired {expired}: {shown}");
        assert!(!got_a_request.join().unwrap(), "{name}");
    }
}

#[tokio::test]
async fn a_server_without_tls_is_a_network_error() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        assert_ne!(stream.read(&mut [0; 1024]).unwrap(), 0);
        stream
            .write_all(b"HTTP/1.1 400 Bad Request\r\n\r\n")
            .unwrap();
    });
    let (code, shown) = failure("127.0.0.1", address).await;
    assert_eq!(code, "network", "{shown}");
}
