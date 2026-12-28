//! The signed list of packages: what it must look like before anything in it is believed.

use minisign_verify::{PublicKey, Signature};
use semver::Version;
use velopack::VelopackAssetFeed;

use super::{Available, PACKAGE_ID, Release, UpdateError};

/// The most characters of the release notes that are kept, in all their languages.
pub(super) const MAX_NOTES: usize = 20_000;

/// Reads the list of packages `json` if `signature`, a minisign signature by `key`, covers
/// exactly those bytes.
///
/// The signature is checked before anything is parsed. A signed list is refused whole when one of
/// its assets has no SHA-256 or size, a name that is not a plain file name or a version that
/// cannot be read.
///
/// Only prehashed Ed25519 signatures are accepted, which minisign makes with an Ed25519 key
/// (`minisign -G -E`). The default of minisign 2 is another algorithm, SLH-DSA.
pub fn verify_feed(
    json: &[u8],
    signature: &str,
    key: &PublicKey,
) -> Result<VelopackAssetFeed, UpdateError> {
    // `ED`, prehashed Ed25519, in base64. With it, `verify` also refuses a key that is not Ed25519.
    let line = signature.lines().nth(1).unwrap_or_default();
    if !matches!(line.as_bytes(), [b'R', b'U', b'Q'..=b'T', ..]) {
        return Err(UpdateError::Signature);
    }
    let signature = Signature::decode(signature).map_err(|_| UpdateError::Signature)?;
    key.verify(json, &signature, false)
        .map_err(|_| UpdateError::Signature)?;
    let feed: VelopackAssetFeed =
        serde_json::from_slice(json).map_err(|_| UpdateError::Feed("it is not a package list"))?;
    for asset in &feed.Assets {
        if asset.SHA256.len() != 64 || !asset.SHA256.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(UpdateError::Feed("a package has no SHA-256"));
        }
        if asset.Size == 0 {
            return Err(UpdateError::Feed("a package has no size"));
        }
        if !is_plain_file_name(&asset.FileName) {
            return Err(UpdateError::Feed("a package name is not a file name"));
        }
        if parse_version(&asset.Version).is_none() {
            return Err(UpdateError::Feed("a version cannot be read"));
        }
    }
    Ok(feed)
}

/// Refuses a list that is correctly signed but made for another program or another `channel`.
///
/// The list does not name its channel; the package names do. `vpk` always calls them
/// `<id>-<version>-<channel>-<full|delta>.nupkg`.
pub(super) fn check_identity(feed: &VelopackAssetFeed, channel: &str) -> Result<(), UpdateError> {
    for asset in &feed.Assets {
        if asset.PackageId != PACKAGE_ID {
            return Err(UpdateError::Feed("it is for another program"));
        }
        let kind = asset.Type.to_ascii_lowercase();
        let name = format!("{PACKAGE_ID}-{}-{channel}-{kind}.nupkg", asset.Version);
        if !matches!(kind.as_str(), "full" | "delta") || asset.FileName != name {
            return Err(UpdateError::Feed("it is for another channel"));
        }
    }
    Ok(())
}

/// The newest full package of `feed`, if it is newer than `current`. A version to try (`0.4.0-rc.1`)
/// is only for who runs one already: GitHub does not offer them, unless its mark is taken off by
/// mistake.
pub(super) fn newest(feed: &VelopackAssetFeed, current: &Version) -> Option<Release> {
    let (version, asset) = feed
        .Assets
        .iter()
        .filter(|asset| asset.Type.eq_ignore_ascii_case("Full"))
        .filter_map(|asset| Some((parse_version(&asset.Version)?, asset)))
        .filter(|(version, _)| version.pre.is_empty() || !current.pre.is_empty())
        .max_by(|(a, _), (b, _)| a.cmp(b))?;
    (version > *current).then(|| Release {
        available: Available {
            version: asset.Version.clone(),
            notes: clean_notes(&asset.NotesMarkdown),
        },
        asset: asset.clone(),
    })
}

/// The public key in `line`, the second line of a minisign key file. Only Ed25519: `build.rs`
/// refuses any other key, so this one never should.
pub(super) fn parse_key(line: &str) -> Result<PublicKey, UpdateError> {
    // `Ed` in base64.
    if !matches!(line.as_bytes(), [b'R', b'W', b'Q'..=b'T', ..]) {
        return Err(UpdateError::Off);
    }
    PublicKey::from_base64(line).map_err(|_| UpdateError::Off)
}

/// A version without build metadata: `0.3.0+1` and `0.3.0` are the same version, but sort apart.
pub(super) fn parse_version(text: &str) -> Option<Version> {
    Version::parse(text).ok().filter(|v| v.build.is_empty())
}

fn is_plain_file_name(name: &str) -> bool {
    let plain = |b: u8| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_');
    !name.is_empty() && !name.starts_with('.') && name.bytes().all(plain)
}

/// The notes without control characters, and at most [`MAX_NOTES`] characters.
fn clean_notes(notes: &str) -> String {
    let mut shown = notes
        .trim()
        .chars()
        .filter(|c| *c == '\n' || !c.is_control());
    let mut text: String = shown.by_ref().take(MAX_NOTES).collect();
    if shown.next().is_some() {
        text.pop();
        text.push('…');
    }
    text
}
