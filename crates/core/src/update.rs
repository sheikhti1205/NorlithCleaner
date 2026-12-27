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
    let assets = object
        .get("assets")
        .and_then(serde_json::Value::as_array)
        .ok_or_else(|| "The release feed did not list any assets.".to_string())?;
    let mut matched_asset: Option<ReleaseAsset> = None;
    for asset in assets {
        let Some(name) = asset.get("name").and_then(serde_json::Value::as_str) else {
            continue;
        };
        if name != expected_name {
            continue;
        }
        if matched_asset.is_some() {
            return Err(format!(
                "The release lists more than one {expected_name} asset."
            ));
        }
        let size = asset
            .get("size")
            .and_then(serde_json::Value::as_u64)
            .filter(|size| *size > 0)
            .ok_or_else(|| format!("The {expected_name} asset has no usable size."))?;
        let url = asset
            .get("browser_download_url")
            .and_then(serde_json::Value::as_str)
            .unwrap_or_default();
        if !url.starts_with("https://") {
            return Err(format!(
                "The {expected_name} asset does not have an HTTPS download link."
            ));
        }
        matched_asset = Some(ReleaseAsset {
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
    if version > current {
        Ok(UpdateCheck::NewerAvailable {
            current,
            version,
            title,
            notes,
            asset,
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

#[cfg(test)]
mod tests {
    use super::*;

    fn release_json(tag: &str, draft: bool, prerelease: bool, asset_name: &str) -> String {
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
                notes,
                ..
            } => {
                assert_eq!(version, ReleaseVersion::parse("0.2.0").unwrap());
                assert_eq!(title, "Norlith Cleaner v0.2.0");
                assert_eq!(asset.size_bytes, 123456);
                assert!(asset.download_url.starts_with("https://github.com/"));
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
}
