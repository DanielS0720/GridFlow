//! Reads the files that decide which updates a build trusts. Used by `build.rs`, which stops the
//! build on an error, and by the tests.

/// The key line of a minisign public key file (`minisign.pub`: a comment, then the key).
pub fn public_key(text: &str) -> Result<String, String> {
    minisign_verify::PublicKey::decode(text).map_err(|error| error.to_string())?;
    let line = text.lines().nth(1).unwrap_or_default();
    Ok(line.to_owned())
}

/// Checks that `pem` holds exactly one certificate.
pub fn one_certificate(pem: &str) -> Result<(), String> {
    match pem.matches("-----BEGIN CERTIFICATE-----").count() {
        1 => Ok(()),
        count => Err(format!("it must hold one certificate, not {count}")),
    }
}
