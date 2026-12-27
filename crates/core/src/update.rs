//! Update-check rules for the official GitHub Releases feed.
//!
//! Checking is read-only and never installs anything. The parser rejects
//! drafts, prereleases, unparseable or downgrade versions and releases that
//! do not carry the exact expected Windows x64 archive, so the UI can report
//! an honest candidate (or why none is offered) without trusting the feed's
//! ordering.

/// GitHub repository that owns official releases.
pub const UPDATE_REPOSITORY: &str = "sheikhti1205/NorlithCleaner";
/// Latest release endpoint on api.github.com.
pub const LATEST_RELEASE_URL: &str =
    "https://api.github.com/repos/sheikhti1205/NorlithCleaner/releases/latest";
/// Human-facing release page kept as the manual download fallback.
pub const LATEST_RELEASE_PAGE: &str =
    "https://github.com/sheikhti1205/NorlithCleaner/releases/latest";
/// Longest release note text kept for the UI.
pub const MAX_NOTES_CHARS: usize = 4_000;

/// A numeric `MAJOR.MINOR.PATCH` release version.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct ReleaseVersion {
    pub major: u64,
    pub minor: u64,
    pub patch: u64,
}

impl ReleaseVersion {
    /// Parses `v1.2.3` or `1.2.3`; anything else is refused.
    pub fn parse(raw: &str) -> Result<Self, String> {
        let trimmed = raw.trim();
        let digits = trimmed
            .strip_prefix('v')
            .or_else(|| trimmed.strip_prefix('V'))
            .unwrap_or(trimmed);
        let parts: Vec<&str> = digits.split('.').collect();
        if parts.len() != 3 {
            return Err(format!(
                "Release version '{trimmed}' is not MAJOR.MINOR.PATCH."
            ));
        }
        let mut numbers = [0u64; 3];
        for (index, part) in parts.iter().enumerate() {
            if part.is_empty() || !part.bytes().all(|byte| byte.is_ascii_digit()) {
                return Err(format!(
                    "Release version '{trimmed}' has a non-numeric part."
                ));
            }
            numbers[index] = part
                .parse::<u64>()
                .map_err(|_| format!("Release version '{trimmed}' is too large."))?;
        }
        Ok(Self {
            major: numbers[0],
            minor: numbers[1],
            patch: numbers[2],
        })
    }

    /// Parses the build package version or returns a clear error.
    pub fn current(package_version: &str) -> Result<Self, String> {
        Self::parse(package_version)
    }

    /// `vMAJOR.MINOR.PATCH` tag form.
    pub fn tag(self) -> String {
        format!("v{}.{}.{}", self.major, self.minor, self.patch)
    }
}

impl std::fmt::Display for ReleaseVersion {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "{}.{}.{}", self.major, self.minor, self.patch)
    }
}

/// The release archive the portable Windows x64 build ships.
pub fn expected_asset_name(version: ReleaseVersion) -> String {
    format!("NorlithCleaner-{version}-win-x64.zip")
}

/// One downloadable release asset.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReleaseAsset {
    pub name: String,
    pub size_bytes: u64,
    pub download_url: String,
}

/// What a check found for the installed version.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UpdateCheck {
    UpToDate {
        current: ReleaseVersion,
    },
    NewerAvailable {
        current: ReleaseVersion,
        version: ReleaseVersion,
        title: String,
        notes: String,
        asset: ReleaseAsset,
        manifest: ReleaseAsset,
        signature: ReleaseAsset,
    },
    NoNewerRelease {
        current: ReleaseVersion,
        latest: ReleaseVersion,
    },
}

impl UpdateCheck {
    /// Short line shown beside the Check for updates button.
    pub fn summary(&self) -> String {
        match self {
            UpdateCheck::UpToDate { current } => {
                format!("Norlith Cleaner {current} is up to date.")
            }
            UpdateCheck::NewerAvailable { version, .. } => {
                format!("Norlith Cleaner {version} is available.")
            }
            UpdateCheck::NoNewerRelease { current, latest } => format!(
                "No newer release is published; you have {current} and the latest release is {latest}."
            ),
        }
    }
}

/// Parses the GitHub latest-release JSON and evaluates it against the
/// installed version. Drafts, prereleases, malformed versions and releases
/// without the exact Windows x64 archive are refused with a reason.
pub fn evaluate_latest_release(current: ReleaseVersion, json: &str) -> Result<UpdateCheck, String> {
    let document: serde_json::Value = serde_json::from_str(json)
        .map_err(|error| format!("The update feed returned invalid JSON: {error}"))?;
    let object = document
        .as_object()
        .ok_or_else(|| "The update feed did not return a release object.".to_string())?;
    if object.get("draft").and_then(serde_json::Value::as_bool) == Some(true) {
        return Err("The release feed returned a draft; no update is offered.".to_string());
    }
    if object
        .get("prerelease")
        .and_then(serde_json::Value::as_bool)
        == Some(true)
    {
        return Err("Only prereleases are available; no stable update is offered.".to_string());
    }
    let tag = object
        .get("tag_name")
        .and_then(serde_json::Value::as_str)
        .ok_or_else(|| "The release feed did not include a tag name.".to_string())?;
    let version = ReleaseVersion::parse(tag)?;
    let title = object
        .get("name")
        .and_then(serde_json::Value::as_str)
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .unwrap_or(tag)
        .to_string();
    let notes = object
        .get("body")
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default()
        .trim()
        .chars()
        .take(MAX_NOTES_CHARS)
        .collect::<String>();
    let expected_name = expected_asset_name(version);
    let expected_manifest = expected_manifest_name(version);
    let expected_signature = expected_signature_name(version);
    let assets = object
        .get("assets")
        .and_then(serde_json::Value::as_array)
        .ok_or_else(|| "The release feed did not list any assets.".to_string())?;
    let mut matched_asset: Option<ReleaseAsset> = None;
    let mut matched_manifest: Option<ReleaseAsset> = None;
    let mut matched_signature: Option<ReleaseAsset> = None;
    for asset in assets {
        let Some(name) = asset.get("name").and_then(serde_json::Value::as_str) else {
            continue;
        };
        let kind = if name == expected_name {
            0
        } else if name == expected_manifest {
            1
        } else if name == expected_signature {
            2
        } else {
            continue;
        };
        let slot = match kind {
            0 => &mut matched_asset,
            1 => &mut matched_manifest,
            _ => &mut matched_signature,
        };
        if slot.is_some() {
            return Err(format!("The release lists more than one {name} asset."));
        }
        let size = asset.get("size").and_then(serde_json::Value::as_u64);
        let size = match kind {
            0 => size
                .filter(|size| *size > 0 && *size <= MAX_ARCHIVE_BYTES)
                .ok_or_else(|| format!("The {name} asset has no usable size."))?,
            1 => size
                .filter(|size| *size > 0 && *size <= MAX_MANIFEST_BYTES as u64)
                .ok_or_else(|| format!("The {name} asset has no usable size."))?,
            _ => size
                .filter(|size| *size == ED25519_SIGNATURE_BYTES as u64)
                .ok_or_else(|| format!("The {name} asset must be exactly 64 bytes."))?,
        };
        let url = asset
            .get("browser_download_url")
            .and_then(serde_json::Value::as_str)
            .unwrap_or_default();
        validate_release_asset_url(url, name)?;
        *slot = Some(ReleaseAsset {
            name: name.to_string(),
            size_bytes: size,
            download_url: url.to_string(),
        });
    }
    let Some(asset) = matched_asset else {
        return Err(format!(
            "Release {version} does not include {expected_name} for Windows x64."
        ));
    };
    let Some(manifest) = matched_manifest else {
        return Err(format!(
            "Release {version} does not include the signed manifest {expected_manifest}."
        ));
    };
    let Some(signature) = matched_signature else {
        return Err(format!(
            "Release {version} does not include the detached signature {expected_signature}."
        ));
    };
    if version > current {
        Ok(UpdateCheck::NewerAvailable {
            current,
            version,
            title,
            notes,
            asset,
            manifest,
            signature,
        })
    } else if version == current {
        Ok(UpdateCheck::UpToDate { current })
    } else {
        Ok(UpdateCheck::NoNewerRelease {
            current,
            latest: version,
        })
    }
}

/// Manifest product identifier accepted for authenticated updates.
pub const UPDATE_PRODUCT: &str = "norlith-cleaner";
/// Only stable release manifests are authenticated for in-app replacement.
pub const UPDATE_CHANNEL: &str = "stable";
/// Only Windows x64 archives are authenticated for in-app replacement.
pub const UPDATE_ARCHITECTURE: &str = "x64";
/// Exact regular files allowed at the release archive root.
pub const EXPECTED_ARCHIVE_FILES: [&str; 3] = ["NorlithCleaner.exe", "LICENSE", "NOTICE"];
/// Bound on the reviewed manifest bytes kept in memory.
pub const MAX_MANIFEST_BYTES: usize = 64 * 1024;
/// Bound on one release archive or the sum of its expanded files.
pub const MAX_ARCHIVE_BYTES: u64 = 256 * 1024 * 1024;
/// Raw Ed25519 detached signature length.
pub const ED25519_SIGNATURE_BYTES: usize = 64;

/// Detached manifest asset name attached beside a release archive.
pub fn expected_manifest_name(version: ReleaseVersion) -> String {
    format!("NorlithCleaner-{version}-win-x64.manifest.json")
}

/// Detached Ed25519 signature asset name attached beside a release archive.
pub fn expected_signature_name(version: ReleaseVersion) -> String {
    format!("NorlithCleaner-{version}-win-x64.zip.sig")
}

/// Accepts only the exact official GitHub release asset URL under the product
/// repository, with no query, fragment, alternate host or path traversal.
pub fn validate_release_asset_url(url: &str, asset_name: &str) -> Result<(), String> {
    let prefix = format!("https://github.com/{UPDATE_REPOSITORY}/releases/download/");
    let Some(rest) = url.strip_prefix(&prefix) else {
        return Err(format!(
            "The {asset_name} asset does not have the official HTTPS GitHub release download link."
        ));
    };
    let Some((tag, file)) = rest.split_once('/') else {
        return Err(format!(
            "The {asset_name} asset does not have the official HTTPS GitHub release download link."
        ));
    };
    if tag.is_empty()
        || tag.contains('/')
        || tag.contains(['?', '#', '@', '\\'])
        || file != asset_name
    {
        return Err(format!(
            "The {asset_name} asset does not have the official HTTPS GitHub release download link."
        ));
    }
    Ok(())
}

/// Checks that a release feed's archive entry matches the verified manifest.
pub fn verify_release_asset_against_manifest(
    asset: &ReleaseAsset,
    manifest: &UpdateManifest,
) -> Result<(), String> {
    if asset.name != manifest.archive.name {
        return Err(format!(
            "The release archive '{}' does not match the manifest archive '{}'.",
            asset.name, manifest.archive.name
        ));
    }
    if asset.size_bytes != manifest.archive.size_bytes {
        return Err(format!(
            "The release archive size {} does not match the manifest size {}.",
            asset.size_bytes, manifest.archive.size_bytes
        ));
    }
    validate_release_asset_url(&asset.download_url, &asset.name)
}

/// Checks a downloaded archive's length and SHA-256 against the signed manifest.
pub fn verify_archive_download(
    manifest: &UpdateManifest,
    size_bytes: u64,
    sha256: &str,
) -> Result<(), String> {
    if size_bytes != manifest.archive.size_bytes {
        return Err(format!(
            "The downloaded archive is {size_bytes} bytes; the manifest requires {}.",
            manifest.archive.size_bytes
        ));
    }
    if sha256.len() != 64
        || !sha256.bytes().all(|byte| byte.is_ascii_hexdigit())
        || !sha256.eq_ignore_ascii_case(&manifest.archive.sha256)
    {
        return Err(
            "The downloaded archive SHA-256 does not match the signed manifest.".to_string(),
        );
    }
    Ok(())
}

/// Checks one extracted archive file's name, length and SHA-256 against the
/// signed manifest before replacement.
pub fn verify_staged_file(
    manifest: &UpdateManifest,
    file_name: &str,
    size_bytes: u64,
    sha256: &str,
) -> Result<(), String> {
    let Some(expected) = manifest.files.iter().find(|file| file.name == file_name) else {
        return Err(format!(
            "The staged file '{file_name}' is not listed in the signed update manifest."
        ));
    };
    if size_bytes != expected.size_bytes {
        return Err(format!(
            "The staged file '{file_name}' is {size_bytes} bytes; the manifest requires {}.",
            expected.size_bytes
        ));
    }
    if sha256.len() != 64
        || !sha256.bytes().all(|byte| byte.is_ascii_hexdigit())
        || !sha256.eq_ignore_ascii_case(&expected.sha256)
    {
        return Err(format!(
            "The staged file '{file_name}' SHA-256 does not match the signed update manifest."
        ));
    }
    Ok(())
}

/// One file entry bound by the signed manifest.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UpdateManifestFile {
    pub name: String,
    pub size_bytes: u64,
    pub sha256: String,
}

/// Reviewed update manifest signed offline for one release archive.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UpdateManifest {
    pub product: String,
    pub channel: String,
    pub version: ReleaseVersion,
    pub architecture: String,
    pub archive: UpdateManifestFile,
    pub files: Vec<UpdateManifestFile>,
}

fn reject_unknown_manifest_keys(
    object: &serde_json::Map<String, serde_json::Value>,
    allowed: &[&str],
    context: &str,
) -> Result<(), String> {
    for key in object.keys() {
        if !allowed.contains(&key.as_str()) {
            return Err(format!(
                "The update manifest has an unexpected field '{key}' in {context}."
            ));
        }
    }
    Ok(())
}

fn parse_manifest_file(
    value: &serde_json::Value,
    context: &str,
) -> Result<UpdateManifestFile, String> {
    let object = value
        .as_object()
        .ok_or_else(|| format!("The update manifest entry for {context} is not an object."))?;
    reject_unknown_manifest_keys(object, &["name", "size", "sha256"], context)?;
    let name = object
        .get("name")
        .and_then(serde_json::Value::as_str)
        .filter(|name| {
            !name.is_empty()
                && !name.contains('/')
                && !name.contains('\\')
                && *name != "."
                && *name != ".."
        })
        .ok_or_else(|| format!("The update manifest entry for {context} has no valid file name."))?
        .to_string();
    let size_bytes = object
        .get("size")
        .and_then(serde_json::Value::as_u64)
        .filter(|size| *size > 0 && *size <= MAX_ARCHIVE_BYTES)
        .ok_or_else(|| format!("The update manifest entry for {context} has no usable size."))?;
    let digest = object
        .get("sha256")
        .and_then(serde_json::Value::as_str)
        .ok_or_else(|| format!("The update manifest entry for {context} has no SHA-256 digest."))?;
    if digest.len() != 64 || !digest.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err(format!(
            "The update manifest entry for {context} has an invalid SHA-256 digest."
        ));
    }
    Ok(UpdateManifestFile {
        name,
        size_bytes,
        sha256: digest.to_ascii_lowercase(),
    })
}

/// Parses and validates the reviewed manifest schema without checking its
/// signature or whether its version is newer than the installed build.
pub fn parse_update_manifest(bytes: &[u8]) -> Result<UpdateManifest, String> {
    if bytes.is_empty() {
        return Err("The update manifest is empty.".to_string());
    }
    if bytes.len() > MAX_MANIFEST_BYTES {
        return Err("The update manifest is too large.".to_string());
    }
    let text = std::str::from_utf8(bytes)
        .map_err(|_| "The update manifest is not UTF-8 text.".to_string())?;
    let document: serde_json::Value = serde_json::from_str(text)
        .map_err(|error| format!("The update manifest is not valid JSON: {error}"))?;
    let object = document
        .as_object()
        .ok_or_else(|| "The update manifest is not a JSON object.".to_string())?;
    reject_unknown_manifest_keys(
        object,
        &[
            "product",
            "channel",
            "version",
            "architecture",
            "archive",
            "files",
        ],
        "the manifest",
    )?;
    let product = object
        .get("product")
        .and_then(serde_json::Value::as_str)
        .ok_or_else(|| "The update manifest has no product field.".to_string())?;
    if product != UPDATE_PRODUCT {
        return Err(format!(
            "The update manifest is for product '{product}', not Norlith Cleaner."
        ));
    }
    let channel = object
        .get("channel")
        .and_then(serde_json::Value::as_str)
        .ok_or_else(|| "The update manifest has no channel field.".to_string())?;
    if channel != UPDATE_CHANNEL {
        return Err(format!(
            "The update manifest channel '{channel}' is not the stable channel."
        ));
    }
    let architecture = object
        .get("architecture")
        .and_then(serde_json::Value::as_str)
        .ok_or_else(|| "The update manifest has no architecture field.".to_string())?;
    if architecture != UPDATE_ARCHITECTURE {
        return Err(format!(
            "The update manifest architecture '{architecture}' is not Windows x64."
        ));
    }
    let version_text = object
        .get("version")
        .and_then(serde_json::Value::as_str)
        .ok_or_else(|| "The update manifest has no version field.".to_string())?;
    let version = ReleaseVersion::parse(version_text)?;
    let archive_value = object
        .get("archive")
        .ok_or_else(|| "The update manifest has no archive entry.".to_string())?;
    let archive = parse_manifest_file(archive_value, "the archive")?;
    let expected_archive = expected_asset_name(version);
    if archive.name != expected_archive {
        return Err(format!(
            "The update manifest archive '{}' does not match {expected_archive}.",
            archive.name
        ));
    }
    let file_values = object
        .get("files")
        .and_then(serde_json::Value::as_array)
        .ok_or_else(|| "The update manifest has no files list.".to_string())?;
    if file_values.len() != EXPECTED_ARCHIVE_FILES.len() {
        return Err(format!(
            "The update manifest must list exactly {} archive files.",
            EXPECTED_ARCHIVE_FILES.len()
        ));
    }
    let mut files = Vec::with_capacity(EXPECTED_ARCHIVE_FILES.len());
    let mut expanded_size = 0u64;
    for value in file_values {
        let file = parse_manifest_file(value, "a file entry")?;
        if !EXPECTED_ARCHIVE_FILES.contains(&file.name.as_str()) {
            return Err(format!(
                "The update manifest lists unexpected archive file '{}'.",
                file.name
            ));
        }
        if files
            .iter()
            .any(|existing: &UpdateManifestFile| existing.name == file.name)
        {
            return Err(format!(
                "The update manifest lists '{}' more than once.",
                file.name
            ));
        }
        expanded_size = expanded_size
            .checked_add(file.size_bytes)
            .filter(|total| *total <= MAX_ARCHIVE_BYTES)
            .ok_or_else(|| {
                "The update manifest's archive files exceed the allowed expanded size.".to_string()
            })?;
        files.push(file);
    }
    for expected in EXPECTED_ARCHIVE_FILES {
        if !files.iter().any(|file| file.name == expected) {
            return Err(format!("The update manifest is missing {expected}."));
        }
    }
    Ok(UpdateManifest {
        product: product.to_string(),
        channel: channel.to_string(),
        version,
        architecture: architecture.to_string(),
        archive,
        files,
    })
}

fn base64_decode(input: &str) -> Result<Vec<u8>, String> {
    let bytes = input.as_bytes();
    if bytes.len() % 4 != 0 || bytes.is_empty() {
        return Err("The pinned update key is not valid base64.".to_string());
    }
    let value = |byte: u8| -> Option<u8> {
        match byte {
            b'A'..=b'Z' => Some(byte - b'A'),
            b'a'..=b'z' => Some(byte - b'a' + 26),
            b'0'..=b'9' => Some(byte - b'0' + 52),
            b'+' => Some(62),
            b'/' => Some(63),
            _ => None,
        }
    };
    let mut output = Vec::with_capacity(bytes.len() / 4 * 3);
    for (index, chunk) in bytes.chunks_exact(4).enumerate() {
        let last = (index + 1) * 4 == bytes.len();
        let padding = if chunk[2] == b'=' {
            2
        } else if chunk[3] == b'=' {
            1
        } else {
            0
        };
        if padding > 0 && !last {
            return Err("The pinned update key has misplaced base64 padding.".to_string());
        }
        if padding == 2 && chunk[3] != b'=' {
            return Err("The pinned update key has invalid base64 padding.".to_string());
        }
        let a = value(chunk[0])
            .ok_or_else(|| "The pinned update key is not valid base64.".to_string())?;
        let b = value(chunk[1])
            .ok_or_else(|| "The pinned update key is not valid base64.".to_string())?;
        let c = if padding == 2 {
            0
        } else {
            value(chunk[2])
                .ok_or_else(|| "The pinned update key is not valid base64.".to_string())?
        };
        let d = if padding >= 1 {
            0
        } else {
            value(chunk[3])
                .ok_or_else(|| "The pinned update key is not valid base64.".to_string())?
        };
        output.push((a << 2) | (b >> 4));
        if padding < 2 {
            output.push((b << 4) | (c >> 2));
        }
        if padding < 1 {
            output.push((c << 6) | d);
        }
    }
    Ok(output)
}

/// Decodes the pinned `SubjectPublicKeyInfo` PEM into a raw Ed25519 public key.
pub fn decode_ed25519_public_key(pem: &str) -> Result<[u8; 32], String> {
    let body: String = pem
        .lines()
        .filter(|line| !line.trim().starts_with("-----"))
        .flat_map(|line| {
            line.chars()
                .filter(|character| !character.is_ascii_whitespace())
        })
        .collect();
    let der = base64_decode(&body)?;
    const PREFIX: [u8; 12] = [
        0x30, 0x2a, 0x30, 0x05, 0x06, 0x03, 0x2b, 0x65, 0x70, 0x03, 0x21, 0x00,
    ];
    if der.len() != 44 || der[..12] != PREFIX {
        return Err(
            "The pinned update key is not an Ed25519 SubjectPublicKeyInfo public key.".to_string(),
        );
    }
    let mut key = [0u8; 32];
    key.copy_from_slice(&der[12..]);
    Ok(key)
}

/// Verifies a detached Ed25519 signature over the exact manifest bytes.
pub fn verify_update_manifest_signature(
    manifest_bytes: &[u8],
    signature: &[u8],
    public_key: &[u8; 32],
) -> Result<(), String> {
    if manifest_bytes.is_empty() || manifest_bytes.len() > MAX_MANIFEST_BYTES {
        return Err("The update manifest size is out of bounds.".to_string());
    }
    if signature.len() != ED25519_SIGNATURE_BYTES {
        return Err(format!(
            "The update signature must be exactly {ED25519_SIGNATURE_BYTES} bytes."
        ));
    }
    let mut signature_bytes = [0u8; ED25519_SIGNATURE_BYTES];
    signature_bytes.copy_from_slice(signature);
    if !crate::ed25519::verify(public_key, manifest_bytes, &signature_bytes) {
        return Err(
            "The update manifest signature does not match the pinned Norlith Cleaner update key."
                .to_string(),
        );
    }
    Ok(())
}

/// Verifies a signed manifest before download and checks that it names a newer
/// stable Windows x64 release whose archive and files match the reviewed shape.
pub fn verify_update_manifest(
    current: ReleaseVersion,
    manifest_bytes: &[u8],
    signature: &[u8],
    public_key: &[u8; 32],
) -> Result<UpdateManifest, String> {
    verify_update_manifest_signature(manifest_bytes, signature, public_key)?;
    let manifest = parse_update_manifest(manifest_bytes)?;
    if manifest.version <= current {
        return Err(format!(
            "Update {} is not newer than the installed version {current}.",
            manifest.version
        ));
    }
    Ok(manifest)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex_digest(character: char) -> String {
        character.to_string().repeat(64)
    }

    fn manifest_value(version: &str) -> serde_json::Value {
        let digest = hex_digest('a');
        serde_json::json!({
            "product": UPDATE_PRODUCT,
            "channel": UPDATE_CHANNEL,
            "version": version,
            "architecture": UPDATE_ARCHITECTURE,
            "archive": {
                "name": format!("NorlithCleaner-{version}-win-x64.zip"),
                "size": 4096,
                "sha256": digest,
            },
            "files": [
                {"name": "NorlithCleaner.exe", "size": 2048, "sha256": hex_digest('b')},
                {"name": "LICENSE", "size": 1024, "sha256": hex_digest('c')},
                {"name": "NOTICE", "size": 512, "sha256": hex_digest('d')}
            ]
        })
    }

    fn release_json(tag: &str, draft: bool, prerelease: bool, asset_name: &str) -> String {
        let version = tag.trim_start_matches(['v', 'V']);
        let manifest = format!("NorlithCleaner-{version}-win-x64.manifest.json");
        let signature = format!("NorlithCleaner-{version}-win-x64.zip.sig");
        format!(
            r##"{{
                "tag_name": "{tag}",
                "name": "Norlith Cleaner {tag}",
                "body": "Chart and update notes.",
                "draft": {draft},
                "prerelease": {prerelease},
                "assets": [
                    {{
                        "name": "{asset_name}",
                        "size": 123456,
                        "browser_download_url": "https://github.com/sheikhti1205/NorlithCleaner/releases/download/{tag}/{asset_name}"
                    }},
                    {{
                        "name": "{manifest}",
                        "size": 2048,
                        "browser_download_url": "https://github.com/sheikhti1205/NorlithCleaner/releases/download/{tag}/{manifest}"
                    }},
                    {{
                        "name": "{signature}",
                        "size": 64,
                        "browser_download_url": "https://github.com/sheikhti1205/NorlithCleaner/releases/download/{tag}/{signature}"
                    }}
                ]
            }}"##
        )
    }

    #[test]
    fn version_parsing_is_numeric_and_ordered() {
        assert_eq!(
            ReleaseVersion::parse("v1.2.3").unwrap(),
            ReleaseVersion {
                major: 1,
                minor: 2,
                patch: 3
            }
        );
        assert_eq!(
            ReleaseVersion::parse("0.10.0").unwrap(),
            ReleaseVersion {
                major: 0,
                minor: 10,
                patch: 0
            }
        );
        assert!(
            ReleaseVersion::parse("v1.10.0").unwrap() > ReleaseVersion::parse("1.9.9").unwrap()
        );
        assert!(ReleaseVersion::parse("1.2").is_err());
        assert!(ReleaseVersion::parse("1.2.x").is_err());
        assert!(ReleaseVersion::parse("1.2.3-beta").is_err());
        assert_eq!(ReleaseVersion::parse("v2.0.1").unwrap().tag(), "v2.0.1");
    }

    #[test]
    fn newer_release_requires_the_exact_windows_archive() {
        let current = ReleaseVersion::parse("0.1.0").unwrap();
        let json = release_json("v0.2.0", false, false, "NorlithCleaner-0.2.0-win-x64.zip");
        let check = evaluate_latest_release(current, &json).unwrap();
        assert!(check.summary().contains("0.2.0"));
        match check {
            UpdateCheck::NewerAvailable {
                version,
                title,
                asset,
                manifest,
                signature,
                notes,
                ..
            } => {
                assert_eq!(version, ReleaseVersion::parse("0.2.0").unwrap());
                assert_eq!(title, "Norlith Cleaner v0.2.0");
                assert_eq!(asset.size_bytes, 123456);
                assert!(asset.download_url.starts_with("https://github.com/"));
                assert_eq!(manifest.name, "NorlithCleaner-0.2.0-win-x64.manifest.json");
                assert_eq!(manifest.size_bytes, 2048);
                assert_eq!(signature.name, "NorlithCleaner-0.2.0-win-x64.zip.sig");
                assert_eq!(signature.size_bytes, 64);
                assert_eq!(notes, "Chart and update notes.");
            }
            other => panic!("expected a newer release, got {other:?}"),
        }
    }

    #[test]
    fn equal_and_older_releases_are_not_offered_as_updates() {
        let current = ReleaseVersion::parse("0.2.0").unwrap();
        let json = release_json("v0.2.0", false, false, "NorlithCleaner-0.2.0-win-x64.zip");
        let check = evaluate_latest_release(current, &json).unwrap();
        assert_eq!(check, UpdateCheck::UpToDate { current });
        let older = release_json("v0.1.0", false, false, "NorlithCleaner-0.1.0-win-x64.zip");
        let check = evaluate_latest_release(current, &older).unwrap();
        assert_eq!(
            check,
            UpdateCheck::NoNewerRelease {
                current,
                latest: ReleaseVersion::parse("0.1.0").unwrap()
            }
        );
        assert!(check.summary().contains("No newer release"));
    }

    #[test]
    fn drafts_prereleases_wrong_assets_and_bad_json_are_refused() {
        let current = ReleaseVersion::parse("0.1.0").unwrap();
        let draft = release_json("v0.2.0", true, false, "NorlithCleaner-0.2.0-win-x64.zip");
        assert!(evaluate_latest_release(current, &draft)
            .unwrap_err()
            .contains("draft"));
        let pre = release_json("v0.2.0", false, true, "NorlithCleaner-0.2.0-win-x64.zip");
        assert!(evaluate_latest_release(current, &pre)
            .unwrap_err()
            .contains("prerelease"));
        let wrong_arch = release_json("v0.2.0", false, false, "NorlithCleaner-0.2.0-win-arm64.zip");
        assert!(evaluate_latest_release(current, &wrong_arch)
            .unwrap_err()
            .contains("does not include"));
        assert!(evaluate_latest_release(current, "not json").is_err());
        let no_tag = r#"{ "assets": [] }"#;
        assert!(evaluate_latest_release(current, no_tag).is_err());
        let mut insecure: serde_json::Value = serde_json::from_str(&release_json(
            "v0.2.0",
            false,
            false,
            "NorlithCleaner-0.2.0-win-x64.zip",
        ))
        .unwrap();
        insecure["assets"][0]["browser_download_url"] =
            serde_json::Value::String("http://example.test/file.zip".to_string());
        assert!(evaluate_latest_release(current, &insecure.to_string())
            .unwrap_err()
            .contains("HTTPS"));
        let mut missing_manifest: serde_json::Value = serde_json::from_str(&release_json(
            "v0.2.0",
            false,
            false,
            "NorlithCleaner-0.2.0-win-x64.zip",
        ))
        .unwrap();
        missing_manifest["assets"].as_array_mut().unwrap().remove(1);
        assert!(
            evaluate_latest_release(current, &missing_manifest.to_string())
                .unwrap_err()
                .contains("signed manifest")
        );
        let mut missing_signature: serde_json::Value = serde_json::from_str(&release_json(
            "v0.2.0",
            false,
            false,
            "NorlithCleaner-0.2.0-win-x64.zip",
        ))
        .unwrap();
        missing_signature["assets"]
            .as_array_mut()
            .unwrap()
            .remove(2);
        assert!(
            evaluate_latest_release(current, &missing_signature.to_string())
                .unwrap_err()
                .contains("detached signature")
        );
        let mut wrong_signature_size: serde_json::Value = serde_json::from_str(&release_json(
            "v0.2.0",
            false,
            false,
            "NorlithCleaner-0.2.0-win-x64.zip",
        ))
        .unwrap();
        wrong_signature_size["assets"][2]["size"] = serde_json::json!(63);
        assert!(
            evaluate_latest_release(current, &wrong_signature_size.to_string())
                .unwrap_err()
                .contains("exactly 64 bytes")
        );
        let mut wrong_host: serde_json::Value = serde_json::from_str(&release_json(
            "v0.2.0",
            false,
            false,
            "NorlithCleaner-0.2.0-win-x64.zip",
        ))
        .unwrap();
        wrong_host["assets"][0]["browser_download_url"] =
            serde_json::json!("https://example.test/NorlithCleaner-0.2.0-win-x64.zip");
        assert!(evaluate_latest_release(current, &wrong_host.to_string())
            .unwrap_err()
            .contains("official HTTPS"));
    }

    #[test]
    fn archive_and_staged_file_checks_match_the_signed_manifest() {
        let manifest =
            parse_update_manifest(manifest_value("0.2.0").to_string().as_bytes()).unwrap();
        let asset = ReleaseAsset {
            name: "NorlithCleaner-0.2.0-win-x64.zip".to_string(),
            size_bytes: 4096,
            download_url: "https://github.com/sheikhti1205/NorlithCleaner/releases/download/v0.2.0/NorlithCleaner-0.2.0-win-x64.zip".to_string(),
        };
        verify_release_asset_against_manifest(&asset, &manifest).unwrap();
        let mut wrong = asset.clone();
        wrong.size_bytes = 4095;
        assert!(verify_release_asset_against_manifest(&wrong, &manifest)
            .unwrap_err()
            .contains("size"));
        let mut wrong = asset;
        wrong.download_url = "https://github.com/other/repo/releases/download/v0.2.0/NorlithCleaner-0.2.0-win-x64.zip".to_string();
        assert!(verify_release_asset_against_manifest(&wrong, &manifest)
            .unwrap_err()
            .contains("official HTTPS"));

        verify_archive_download(&manifest, 4096, &hex_digest('a')).unwrap();
        verify_archive_download(&manifest, 4096, &"A".repeat(64)).unwrap();
        assert!(verify_archive_download(&manifest, 4095, &hex_digest('a'))
            .unwrap_err()
            .contains("4095"));
        assert!(verify_archive_download(&manifest, 4096, &hex_digest('b'))
            .unwrap_err()
            .contains("SHA-256"));
        assert!(verify_archive_download(&manifest, 4096, "bad")
            .unwrap_err()
            .contains("SHA-256"));

        verify_staged_file(&manifest, "NorlithCleaner.exe", 2048, &hex_digest('b')).unwrap();
        assert!(
            verify_staged_file(&manifest, "NorlithCleaner.exe", 2048, &hex_digest('c'))
                .unwrap_err()
                .contains("SHA-256")
        );
        assert!(
            verify_staged_file(&manifest, "LICENSE", 2047, &hex_digest('c'))
                .unwrap_err()
                .contains("2047")
        );
        assert!(
            verify_staged_file(&manifest, "extra.dll", 1, &hex_digest('b'))
                .unwrap_err()
                .contains("not listed")
        );
    }

    #[test]
    fn long_notes_are_capped() {
        let current = ReleaseVersion::parse("0.1.0").unwrap();
        let mut document: serde_json::Value = serde_json::from_str(&release_json(
            "v0.2.0",
            false,
            false,
            "NorlithCleaner-0.2.0-win-x64.zip",
        ))
        .unwrap();
        document["body"] = serde_json::Value::String("x".repeat(MAX_NOTES_CHARS + 100));
        let check = evaluate_latest_release(current, &document.to_string()).unwrap();
        match check {
            UpdateCheck::NewerAvailable { notes, .. } => {
                assert_eq!(notes.chars().count(), MAX_NOTES_CHARS);
            }
            other => panic!("expected newer release, got {other:?}"),
        }
    }

    #[test]
    fn update_manifest_requires_stable_x64_shape_and_exact_files() {
        let valid = manifest_value("0.2.0").to_string();
        let manifest = parse_update_manifest(valid.as_bytes()).unwrap();
        assert_eq!(manifest.product, UPDATE_PRODUCT);
        assert_eq!(manifest.channel, UPDATE_CHANNEL);
        assert_eq!(manifest.architecture, UPDATE_ARCHITECTURE);
        assert_eq!(manifest.version, ReleaseVersion::parse("0.2.0").unwrap());
        assert_eq!(manifest.archive.name, "NorlithCleaner-0.2.0-win-x64.zip");
        assert_eq!(manifest.archive.size_bytes, 4096);
        assert_eq!(manifest.files.len(), 3);
        assert_eq!(manifest.files[0].name, "NorlithCleaner.exe");
        assert_eq!(manifest.files[0].sha256, hex_digest('b'));
        assert_eq!(
            expected_manifest_name(manifest.version),
            "NorlithCleaner-0.2.0-win-x64.manifest.json"
        );
        assert_eq!(
            expected_signature_name(manifest.version),
            "NorlithCleaner-0.2.0-win-x64.zip.sig"
        );

        let mut upper = manifest_value("0.2.0");
        upper["archive"]["sha256"] = serde_json::json!("A".repeat(64));
        assert_eq!(
            parse_update_manifest(upper.to_string().as_bytes())
                .unwrap()
                .archive
                .sha256,
            "a".repeat(64)
        );

        assert!(parse_update_manifest(b"").is_err());
        assert!(parse_update_manifest(&vec![b'x'; MAX_MANIFEST_BYTES + 1]).is_err());
        assert!(parse_update_manifest(b"not json").is_err());

        let check = |value: &serde_json::Value, needle: &str| {
            let error = parse_update_manifest(value.to_string().as_bytes()).unwrap_err();
            assert!(
                error.contains(needle),
                "expected error containing {needle:?}, got {error:?}"
            );
        };

        let mut wrong = manifest_value("0.2.0");
        wrong["product"] = serde_json::json!("other");
        check(&wrong, "product");
        let mut wrong = manifest_value("0.2.0");
        wrong["channel"] = serde_json::json!("beta");
        check(&wrong, "stable channel");
        let mut wrong = manifest_value("0.2.0");
        wrong["architecture"] = serde_json::json!("arm64");
        check(&wrong, "Windows x64");
        let mut wrong = manifest_value("0.2.0");
        wrong["version"] = serde_json::json!("0.2.0-beta.1");
        check(&wrong, "MAJOR.MINOR.PATCH");
        let mut wrong = manifest_value("0.2.0");
        wrong["somethingElse"] = serde_json::json!(true);
        check(&wrong, "unexpected field");

        let mut wrong = manifest_value("0.2.0");
        wrong["archive"]["name"] = serde_json::json!("NorlithCleaner-0.2.1-win-x64.zip");
        check(&wrong, "does not match");
        let mut wrong = manifest_value("0.2.0");
        wrong["archive"]["sha256"] = serde_json::json!("abcd");
        check(&wrong, "SHA-256");
        let mut wrong = manifest_value("0.2.0");
        wrong["archive"]["size"] = serde_json::json!(MAX_ARCHIVE_BYTES + 1);
        check(&wrong, "usable size");

        let mut wrong = manifest_value("0.2.0");
        wrong["files"]
            .as_array_mut()
            .unwrap()
            .push(serde_json::json!({
                "name": "extra.dll", "size": 1, "sha256": hex_digest('e')
            }));
        check(&wrong, "exactly 3");
        let mut wrong = manifest_value("0.2.0");
        wrong["files"][1]["name"] = serde_json::json!("NorlithCleaner.exe");
        check(&wrong, "more than once");
        let mut wrong = manifest_value("0.2.0");
        wrong["files"][1] = serde_json::json!({
            "name": "extra.dll", "size": 1, "sha256": hex_digest('e')
        });
        check(&wrong, "unexpected archive file");
        let mut wrong = manifest_value("0.2.0");
        wrong["files"][0]["name"] = serde_json::json!("../NorlithCleaner.exe");
        check(&wrong, "valid file name");
        let mut wrong = manifest_value("0.2.0");
        wrong["files"].as_array_mut().unwrap().pop();
        check(&wrong, "exactly 3");
        let mut wrong = manifest_value("0.2.0");
        wrong["files"] = serde_json::json!([{
            "name": "NorlithCleaner.exe",
            "size": MAX_ARCHIVE_BYTES,
            "sha256": hex_digest('b'),
        }, {
            "name": "LICENSE",
            "size": 4096,
            "sha256": hex_digest('c'),
        }, {
            "name": "NOTICE",
            "size": 4096,
            "sha256": hex_digest('d'),
        }]);
        check(&wrong, "expanded size");
    }

    #[test]
    fn signed_update_manifest_round_trip_checks_newer_and_rejects_tampering() {
        let seed = [7u8; 32];
        let bytes = manifest_value("0.2.0").to_string().into_bytes();
        let (public, signature) = crate::ed25519::sign_for_test(&seed, &bytes);
        let current = ReleaseVersion::parse("0.1.0").unwrap();
        let manifest = verify_update_manifest(current, &bytes, &signature, &public).unwrap();
        assert_eq!(manifest.version, ReleaseVersion::parse("0.2.0").unwrap());
        assert_eq!(manifest.files.len(), 3);

        let same = ReleaseVersion::parse("0.2.0").unwrap();
        assert!(verify_update_manifest(same, &bytes, &signature, &public)
            .unwrap_err()
            .contains("not newer"));
        let newer = ReleaseVersion::parse("0.3.0").unwrap();
        assert!(verify_update_manifest(newer, &bytes, &signature, &public)
            .unwrap_err()
            .contains("not newer"));

        let mut tampered = bytes.clone();
        tampered.push(b' ');
        assert!(
            verify_update_manifest(current, &tampered, &signature, &public)
                .unwrap_err()
                .contains("signature")
        );
        let mut bad_signature = signature;
        bad_signature[0] ^= 1;
        assert!(
            verify_update_manifest(current, &bytes, &bad_signature, &public)
                .unwrap_err()
                .contains("signature")
        );
        let mut wrong_key = public;
        wrong_key[0] ^= 1;
        assert!(
            verify_update_manifest(current, &bytes, &signature, &wrong_key)
                .unwrap_err()
                .contains("signature")
        );
        assert!(
            verify_update_manifest_signature(&bytes, &signature[..63], &public)
                .unwrap_err()
                .contains("64 bytes")
        );

        let mut invalid_shape = manifest_value("0.2.0");
        invalid_shape["product"] = serde_json::json!("other");
        let invalid_bytes = invalid_shape.to_string().into_bytes();
        let (_, valid_over_invalid) = crate::ed25519::sign_for_test(&seed, &invalid_bytes);
        assert!(
            verify_update_manifest(current, &invalid_bytes, &valid_over_invalid, &public)
                .unwrap_err()
                .contains("product")
        );
    }

    fn base64_encode(bytes: &[u8]) -> String {
        const ALPHABET: &[u8; 64] =
            b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let mut output = String::new();
        for chunk in bytes.chunks(3) {
            let first = chunk[0];
            let second = *chunk.get(1).unwrap_or(&0);
            let third = *chunk.get(2).unwrap_or(&0);
            output.push(ALPHABET[(first >> 2) as usize] as char);
            output.push(ALPHABET[(((first & 3) << 4) | (second >> 4)) as usize] as char);
            if chunk.len() > 1 {
                output.push(ALPHABET[(((second & 15) << 2) | (third >> 6)) as usize] as char);
            } else {
                output.push('=');
            }
            if chunk.len() > 2 {
                output.push(ALPHABET[(third & 63) as usize] as char);
            } else {
                output.push('=');
            }
        }
        output
    }

    #[test]
    fn pinned_update_public_key_decodes_from_ed25519_spki() {
        let key_bytes = [9u8; 32];
        let mut der = vec![
            0x30, 0x2a, 0x30, 0x05, 0x06, 0x03, 0x2b, 0x65, 0x70, 0x03, 0x21, 0x00,
        ];
        der.extend_from_slice(&key_bytes);
        let pem = format!(
            "-----BEGIN PUBLIC KEY-----\n{}\n-----END PUBLIC KEY-----\n",
            base64_encode(&der)
        );
        assert_eq!(decode_ed25519_public_key(&pem).unwrap(), key_bytes);
        let key = decode_ed25519_public_key(&pem).unwrap();
        assert!(verify_update_manifest_signature(b"{}", &[0u8; 64], &key).is_err());
        assert!(decode_ed25519_public_key(
            "-----BEGIN PUBLIC KEY-----\nAAAA\n-----END PUBLIC KEY-----"
        )
        .is_err());
        assert!(decode_ed25519_public_key("not base64").is_err());
    }
}
