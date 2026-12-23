//! Reads the files that decide which updates a build trusts. Used by `build.rs`, which stops the
//! build on an error, and by the tests.

/// The key line of a minisign public key file (`minisign.pub`: a comment, then the key), if it is
/// an Ed25519 key.
///
/// Minisign 2 makes SLH-DSA keys unless it is asked not to. Their signatures have another name and
/// another size, and the app does not look for them.
pub fn public_key(text: &str) -> Result<String, String> {
    minisign_verify::PublicKey::decode(text).map_err(|error| error.to_string())?;
    let line = text.lines().nth(1).unwrap_or_default();
    // `Ed`, the algorithm, in base64. The third character also has bits of what follows.
    if !matches!(line.as_bytes(), [b'R', b'W', b'Q'..=b'T', ..]) {
        return Err("it is not an Ed25519 key; create the key with `minisign -G -E`".to_owned());
    }
    Ok(line.to_owned())
}

/// Checks that `pem` holds exactly one certificate.
pub fn one_certificate(pem: &str) -> Result<(), String> {
    match pem.matches("-----BEGIN CERTIFICATE-----").count() {
        1 => Ok(()),
        count => Err(format!("it must hold one certificate, not {count}")),
    }
}
