//! Minimal HTTPS GET through the built-in WinHTTP library for the update
//! check and authenticated release downloads. No token, installation id or
//! profile data is sent.
//!
//! Cancellation is not needed for the short bounded check; asset downloads
//! follow redirects manually only across approved GitHub release hosts, stream
//! into a sibling temporary file and verify size and SHA-256 against the signed
//! manifest before an atomic move into the staging folder.

use std::ffi::c_void;
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::ptr;

use norlith_core::sha256::Sha256;
use norlith_core::update::{
    evaluate_latest_release, expected_manifest_name, expected_signature_name,
    validate_release_asset_url, verify_archive_download, verify_update_manifest, ReleaseVersion,
    UpdateCheck, UpdateManifest, ED25519_SIGNATURE_BYTES, LATEST_RELEASE_URL, MAX_ARCHIVE_BYTES,
    MAX_MANIFEST_BYTES,
};
use windows::core::PCWSTR;
use windows::Win32::Storage::FileSystem::{
    MoveFileExW, MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH,
};

const WINHTTP_ACCESS_TYPE_DEFAULT_PROXY: u32 = 0;
const WINHTTP_FLAG_SECURE: u32 = 0x0080_0000;
const WINHTTP_QUERY_STATUS_CODE: u32 = 19;
const WINHTTP_QUERY_FLAG_NUMBER: u32 = 0x2000_0000;
const WINHTTP_QUERY_LOCATION: u32 = 33;
const WINHTTP_OPTION_REDIRECT_POLICY: u32 = 88;
const WINHTTP_OPTION_REDIRECT_POLICY_NEVER: u32 = 0;
const HTTP_STATUS_OK: u32 = 200;
const INTERNET_DEFAULT_HTTPS_PORT: u16 = 443;
const MAX_RESPONSE_BYTES: usize = 512 * 1024;
const READ_CHUNK_BYTES: usize = 16 * 1024;
const MAX_REDIRECTS: usize = 5;
const DOWNLOAD_TIMEOUT_RECEIVE_MS: i32 = 30_000;
const ERROR_WINHTTP_HEADER_NOT_FOUND: u32 = 12_150;

/// GitHub release hosts approved for direct asset downloads and redirects.
pub const APPROVED_RELEASE_HOSTS: [&str; 4] = [
    "github.com",
    "objects.githubusercontent.com",
    "release-assets.githubusercontent.com",
    "github-releases.githubusercontent.com",
];

#[link(name = "winhttp")]
extern "system" {
    fn WinHttpOpen(
        agent: *const u16,
        access_type: u32,
        proxy: *const u16,
        proxy_bypass: *const u16,
        flags: u32,
    ) -> *mut c_void;
    fn WinHttpConnect(
        session: *mut c_void,
        server: *const u16,
        port: u16,
        reserved: u32,
    ) -> *mut c_void;
    fn WinHttpOpenRequest(
        connect: *mut c_void,
        verb: *const u16,
        object_name: *const u16,
        version: *const u16,
        referrer: *const u16,
        accept_types: *const *const u16,
        flags: u32,
    ) -> *mut c_void;
    fn WinHttpSetTimeouts(
        handle: *mut c_void,
        resolve_timeout: i32,
        connect_timeout: i32,
        send_timeout: i32,
        receive_timeout: i32,
    ) -> i32;
    fn WinHttpSendRequest(
        request: *mut c_void,
        headers: *const u16,
        headers_length: u32,
        optional: *mut c_void,
        optional_length: u32,
        total_length: u32,
        context: usize,
    ) -> i32;
    fn WinHttpReceiveResponse(request: *mut c_void, reserved: *mut c_void) -> i32;
    fn WinHttpQueryHeaders(
        request: *mut c_void,
        info_level: u32,
        name: *const u16,
        buffer: *mut c_void,
        buffer_length: *mut u32,
        index: *mut u32,
    ) -> i32;
    fn WinHttpQueryDataAvailable(request: *mut c_void, available: *mut u32) -> i32;
    fn WinHttpReadData(
        request: *mut c_void,
        buffer: *mut c_void,
        bytes_to_read: u32,
        bytes_read: *mut u32,
    ) -> i32;
    fn WinHttpSetOption(
        handle: *mut c_void,
        option: u32,
        buffer: *mut c_void,
        buffer_length: u32,
    ) -> i32;
    fn WinHttpCloseHandle(handle: *mut c_void) -> i32;
}

struct Handle(*mut c_void);

impl Handle {
    fn new(raw: *mut c_void, stage: &str) -> Result<Self, String> {
        if raw.is_null() {
            return Err(format!(
                "The update request could not {stage} (WinHTTP error {}).",
                win32_error()
            ));
        }
        Ok(Self(raw))
    }

    fn raw(&self) -> *mut c_void {
        self.0
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                let _ = WinHttpCloseHandle(self.0);
            }
        }
    }
}

fn win32_error() -> u32 {
    unsafe { windows::Win32::Foundation::GetLastError().0 }
}

fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Splits an `https://host/path` URL; plain HTTP and missing hosts are refused.
pub fn parse_https_url(url: &str) -> Result<(String, String), String> {
    let rest = url
        .strip_prefix("https://")
        .ok_or_else(|| "Only HTTPS update URLs are allowed.".to_string())?;
    let (host, path) = match rest.find('/') {
        Some(index) => (&rest[..index], &rest[index..]),
        None => (rest, "/"),
    };
    if host.is_empty() || host.contains('@') || host.contains(char::is_whitespace) {
        return Err("The update URL has no usable host.".to_string());
    }
    if !path.starts_with('/') {
        return Err("The update URL has no usable path.".to_string());
    }
    Ok((host.to_string(), path.to_string()))
}

/// Fetches the official latest-release JSON document.
pub fn fetch_latest_release_json() -> Result<String, String> {
    fetch_https_text(LATEST_RELEASE_URL, MAX_RESPONSE_BYTES)
}

/// Fetches a bounded HTTPS text document from an explicit public URL.
pub fn fetch_https_text(url: &str, max_bytes: usize) -> Result<String, String> {
    let (host, path) = parse_https_url(url)?;
    let agent = wide("NorlithCleaner");
    let session = Handle::new(
        unsafe {
            WinHttpOpen(
                agent.as_ptr(),
                WINHTTP_ACCESS_TYPE_DEFAULT_PROXY,
                ptr::null(),
                ptr::null(),
                0,
            )
        },
        "open a session",
    )?;
    unsafe {
        let _ = WinHttpSetTimeouts(session.raw(), 5_000, 5_000, 10_000, 10_000);
    }
    let host_wide = wide(&host);
    let connect = Handle::new(
        unsafe {
            WinHttpConnect(
                session.raw(),
                host_wide.as_ptr(),
                INTERNET_DEFAULT_HTTPS_PORT,
                0,
            )
        },
        "connect",
    )?;
    let verb = wide("GET");
    let path_wide = wide(&path);
    let request = Handle::new(
        unsafe {
            WinHttpOpenRequest(
                connect.raw(),
                verb.as_ptr(),
                path_wide.as_ptr(),
                ptr::null(),
                ptr::null(),
                ptr::null(),
                WINHTTP_FLAG_SECURE,
            )
        },
        "create a request",
    )?;
    let headers = wide(
        "Accept: application/vnd.github+json\r\nUser-Agent: NorlithCleaner\r\nX-GitHub-Api-Version: 2022-11-28\r\n",
    );
    let sent = unsafe {
        WinHttpSendRequest(
            request.raw(),
            headers.as_ptr(),
            u32::MAX,
            ptr::null_mut(),
            0,
            0,
            0,
        )
    };
    if sent == 0 {
        return Err(format!(
            "The update request could not be sent (WinHTTP error {}).",
            win32_error()
        ));
    }
    if unsafe { WinHttpReceiveResponse(request.raw(), ptr::null_mut()) } == 0 {
        return Err(format!(
            "The update server did not respond (WinHTTP error {}).",
            win32_error()
        ));
    }
    let mut status: u32 = 0;
    let mut status_length = std::mem::size_of::<u32>() as u32;
    let queried = unsafe {
        WinHttpQueryHeaders(
            request.raw(),
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            ptr::null(),
            (&mut status as *mut u32).cast::<c_void>(),
            &mut status_length,
            ptr::null_mut(),
        )
    };
    if queried == 0 {
        return Err(format!(
            "The update server response could not be read (WinHTTP error {}).",
            win32_error()
        ));
    }
    if status != HTTP_STATUS_OK {
        return Err(match status {
            403 | 429 => "GitHub rate-limited the update check. Try again later.".to_string(),
            404 => "No published release was found for this repository.".to_string(),
            other => format!("The update server returned HTTP {other}."),
        });
    }
    let mut body: Vec<u8> = Vec::new();
    let mut buffer = [0u8; READ_CHUNK_BYTES];
    loop {
        let mut available: u32 = 0;
        if unsafe { WinHttpQueryDataAvailable(request.raw(), &mut available) } == 0 {
            return Err(format!(
                "The update server response stopped early (WinHTTP error {}).",
                win32_error()
            ));
        }
        if available == 0 {
            break;
        }
        let to_read = (available as usize).min(READ_CHUNK_BYTES);
        let mut read: u32 = 0;
        if unsafe {
            WinHttpReadData(
                request.raw(),
                buffer.as_mut_ptr().cast::<c_void>(),
                to_read as u32,
                &mut read,
            )
        } == 0
        {
            return Err(format!(
                "The update server response could not be read (WinHTTP error {}).",
                win32_error()
            ));
        }
        if read == 0 {
            break;
        }
        if body.len() + read as usize > max_bytes {
            return Err(format!(
                "The update response is larger than the {max_bytes}-byte limit."
            ));
        }
        body.extend_from_slice(&buffer[..read as usize]);
    }
    String::from_utf8(body).map_err(|_| "The update response was not valid UTF-8.".to_string())
}

/// Performs the read-only update check for the installed package version.
pub fn check_for_update(current_version: &str) -> Result<UpdateCheck, String> {
    let current = ReleaseVersion::current(current_version)?;
    let json = fetch_latest_release_json()?;
    evaluate_latest_release(current, &json)
}

/// Whether one host name is an approved official GitHub release download host.
pub fn approved_release_host(host: &str) -> bool {
    APPROVED_RELEASE_HOSTS
        .iter()
        .any(|approved| approved.eq_ignore_ascii_case(host))
}

fn validate_approved_download_url(url: &str) -> Result<(String, String), String> {
    let (host, path) = parse_https_url(url)?;
    if !approved_release_host(&host) {
        return Err(format!(
            "The download host '{host}' is not an approved GitHub release host."
        ));
    }
    Ok((host, path))
}

/// Resolves one redirect Location against the current approved HTTPS URL and
/// requires the destination to stay on an approved HTTPS GitHub release host.
pub fn resolve_redirect_url(current_url: &str, location: &str) -> Result<String, String> {
    let location = location.trim();
    if location.is_empty() {
        return Err("The update server returned an empty redirect.".to_string());
    }
    if location.starts_with("//")
        || location.contains('\\')
        || location
            .chars()
            .any(|character| character.is_control() || character.is_whitespace())
    {
        return Err("The update server returned an unsupported redirect address.".to_string());
    }
    let candidate = if location.starts_with("https://") {
        location.to_string()
    } else if location.starts_with("http://") {
        return Err("The update server tried to redirect to an insecure address.".to_string());
    } else if location.starts_with('/') {
        let (host, _) = parse_https_url(current_url)?;
        format!("https://{host}{location}")
    } else {
        return Err("The update server returned an unsupported redirect address.".to_string());
    };
    validate_approved_download_url(&candidate)?;
    Ok(candidate)
}

/// One bounded HTTPS GET request with manual redirect validation and streamed
/// body reads.
struct HttpsRequest {
    request: Handle,
    _connect: Handle,
    _session: Handle,
}

impl HttpsRequest {
    fn open(url: &str) -> Result<Self, String> {
        let (host, path) = parse_https_url(url)?;
        let agent = wide("NorlithCleaner");
        let session = Handle::new(
            unsafe {
                WinHttpOpen(
                    agent.as_ptr(),
                    WINHTTP_ACCESS_TYPE_DEFAULT_PROXY,
                    ptr::null(),
                    ptr::null(),
                    0,
                )
            },
            "open a session",
        )?;
        unsafe {
            let _ = WinHttpSetTimeouts(
                session.raw(),
                5_000,
                5_000,
                10_000,
                DOWNLOAD_TIMEOUT_RECEIVE_MS,
            );
        }
        let host_wide = wide(&host);
        let connect = Handle::new(
            unsafe {
                WinHttpConnect(
                    session.raw(),
                    host_wide.as_ptr(),
                    INTERNET_DEFAULT_HTTPS_PORT,
                    0,
                )
            },
            "connect",
        )?;
        let verb = wide("GET");
        let path_wide = wide(&path);
        let request = Handle::new(
            unsafe {
                WinHttpOpenRequest(
                    connect.raw(),
                    verb.as_ptr(),
                    path_wide.as_ptr(),
                    ptr::null(),
                    ptr::null(),
                    ptr::null(),
                    WINHTTP_FLAG_SECURE,
                )
            },
            "create a request",
        )?;
        let policy = WINHTTP_OPTION_REDIRECT_POLICY_NEVER;
        let set = unsafe {
            WinHttpSetOption(
                request.raw(),
                WINHTTP_OPTION_REDIRECT_POLICY,
                (&policy as *const u32).cast_mut().cast::<c_void>(),
                std::mem::size_of::<u32>() as u32,
            )
        };
        if set == 0 {
            return Err(format!(
                "The download request could not restrict redirects (WinHTTP error {}).",
                win32_error()
            ));
        }
        let headers = wide("Accept: application/octet-stream\r\nUser-Agent: NorlithCleaner\r\n");
        let sent = unsafe {
            WinHttpSendRequest(
                request.raw(),
                headers.as_ptr(),
                u32::MAX,
                ptr::null_mut(),
                0,
                0,
                0,
            )
        };
        if sent == 0 {
            return Err(format!(
                "The download request could not be sent (WinHTTP error {}).",
                win32_error()
            ));
        }
        if unsafe { WinHttpReceiveResponse(request.raw(), ptr::null_mut()) } == 0 {
            return Err(format!(
                "The download server did not respond (WinHTTP error {}).",
                win32_error()
            ));
        }
        Ok(Self {
            request,
            _connect: connect,
            _session: session,
        })
    }

    fn status(&self) -> Result<u32, String> {
        let mut status: u32 = 0;
        let mut length = std::mem::size_of::<u32>() as u32;
        let queried = unsafe {
            WinHttpQueryHeaders(
                self.request.raw(),
                WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
                ptr::null(),
                (&mut status as *mut u32).cast::<c_void>(),
                &mut length,
                ptr::null_mut(),
            )
        };
        if queried == 0 {
            return Err(format!(
                "The download server response could not be read (WinHTTP error {}).",
                win32_error()
            ));
        }
        Ok(status)
    }

    fn location(&self) -> Result<Option<String>, String> {
        let mut buffer = [0u16; 4096];
        let mut length = (buffer.len() * 2) as u32;
        let queried = unsafe {
            WinHttpQueryHeaders(
                self.request.raw(),
                WINHTTP_QUERY_LOCATION,
                ptr::null(),
                buffer.as_mut_ptr().cast::<c_void>(),
                &mut length,
                ptr::null_mut(),
            )
        };
        if queried == 0 {
            let error = win32_error();
            if error == ERROR_WINHTTP_HEADER_NOT_FOUND {
                return Ok(None);
            }
            return Err(format!(
                "The download redirect location could not be read (WinHTTP error {error})."
            ));
        }
        let mut chars = (length as usize / 2).min(buffer.len());
        while chars > 0 && buffer[chars - 1] == 0 {
            chars -= 1;
        }
        if chars == 0 {
            return Ok(None);
        }
        let location = String::from_utf16(&buffer[..chars])
            .map_err(|_| "The download redirect location is not valid text.".to_string())?;
        Ok(Some(location))
    }
}

impl Read for HttpsRequest {
    fn read(&mut self, output: &mut [u8]) -> std::io::Result<usize> {
        if output.is_empty() {
            return Ok(0);
        }
        let mut available: u32 = 0;
        if unsafe { WinHttpQueryDataAvailable(self.request.raw(), &mut available) } == 0 {
            return Err(std::io::Error::new(
                std::io::ErrorKind::Other,
                format!("WinHTTP error {}", win32_error()),
            ));
        }
        if available == 0 {
            return Ok(0);
        }
        let to_read = (available as usize).min(output.len()) as u32;
        let mut read: u32 = 0;
        if unsafe {
            WinHttpReadData(
                self.request.raw(),
                output.as_mut_ptr().cast::<c_void>(),
                to_read,
                &mut read,
            )
        } == 0
        {
            return Err(std::io::Error::new(
                std::io::ErrorKind::Other,
                format!("WinHTTP error {}", win32_error()),
            ));
        }
        Ok(read as usize)
    }
}

fn open_approved_request(url: &str) -> Result<HttpsRequest, String> {
    let mut current = url.to_string();
    validate_approved_download_url(&current)?;
    for _ in 0..=MAX_REDIRECTS {
        let response = HttpsRequest::open(&current)?;
        let status = response.status()?;
        if status == HTTP_STATUS_OK {
            return Ok(response);
        }
        if matches!(status, 301 | 302 | 303 | 307 | 308) {
            let location = response
                .location()?
                .ok_or_else(|| "The download server redirected without a location.".to_string())?;
            current = resolve_redirect_url(&current, &location)?;
            continue;
        }
        return Err(match status {
            403 | 429 => {
                "GitHub rate-limited or refused the update download. Try again later.".to_string()
            }
            404 => "The requested update file was not found.".to_string(),
            other => format!("The update server returned HTTP {other}."),
        });
    }
    Err("The update download redirected too many times.".to_string())
}

/// Fetches one bounded HTTPS file from an approved GitHub release host.
/// Redirects are followed only across approved HTTPS hosts.
pub fn fetch_approved_bytes(url: &str, max_bytes: usize) -> Result<Vec<u8>, String> {
    let mut response = open_approved_request(url)?;
    let mut body = Vec::new();
    let mut buffer = [0u8; READ_CHUNK_BYTES];
    loop {
        let read = response
            .read(&mut buffer)
            .map_err(|error| format!("The update download could not be read: {error}"))?;
        if read == 0 {
            break;
        }
        if body.len() + read > max_bytes {
            return Err(format!(
                "The update file is larger than the {max_bytes}-byte limit."
            ));
        }
        body.extend_from_slice(&buffer[..read]);
    }
    Ok(body)
}

/// Downloads and authenticates the detached manifest/signature for a newer
/// release, returning the verified manifest.
pub fn fetch_update_manifest(
    current: ReleaseVersion,
    manifest_url: &str,
    signature_url: &str,
    public_key: &[u8; 32],
) -> Result<UpdateManifest, String> {
    let manifest_bytes = fetch_approved_bytes(manifest_url, MAX_MANIFEST_BYTES)?;
    let signature = fetch_approved_bytes(signature_url, ED25519_SIGNATURE_BYTES)?;
    let manifest = verify_update_manifest(current, &manifest_bytes, &signature, public_key)?;
    validate_release_asset_url(manifest_url, &expected_manifest_name(manifest.version))?;
    validate_release_asset_url(signature_url, &expected_signature_name(manifest.version))?;
    Ok(manifest)
}

/// Size and SHA-256 of a downloaded and verified release archive.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DownloadedArchive {
    pub size_bytes: u64,
    pub sha256: String,
}

fn unique_token() -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::{SystemTime, UNIX_EPOCH};

    static COUNTER: AtomicU64 = AtomicU64::new(0);

    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos() as u64)
        .unwrap_or(0);
    let count = COUNTER.fetch_add(1, Ordering::SeqCst);
    let pid = std::process::id() as u64;
    format!("{nanos:016x}{pid:08x}{count:08x}")
}

fn stage_archive_reader<R: Read>(
    reader: &mut R,
    destination: &Path,
    manifest: &UpdateManifest,
) -> Result<DownloadedArchive, String> {
    let mut file = fs::File::create(destination)
        .map_err(|error| format!("The update archive could not be staged: {error}"))?;
    let mut hasher = Sha256::new();
    let mut total: u64 = 0;
    let mut buffer = [0u8; READ_CHUNK_BYTES];
    loop {
        let read = reader
            .read(&mut buffer)
            .map_err(|error| format!("The update archive could not be read: {error}"))?;
        if read == 0 {
            break;
        }
        total = total
            .checked_add(read as u64)
            .ok_or_else(|| "The update archive size overflowed.".to_string())?;
        if total > manifest.archive.size_bytes || total > MAX_ARCHIVE_BYTES {
            return Err(format!(
                "The downloaded archive is larger than the manifest's {} bytes.",
                manifest.archive.size_bytes
            ));
        }
        file.write_all(&buffer[..read])
            .map_err(|error| format!("The update archive could not be staged: {error}"))?;
        hasher.update(&buffer[..read]);
    }
    file.sync_all()
        .map_err(|error| format!("The update archive could not be flushed: {error}"))?;
    let digest: String = hasher
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    verify_archive_download(manifest, total, &digest)?;
    Ok(DownloadedArchive {
        size_bytes: total,
        sha256: digest,
    })
}

fn replace_staged_file(temporary: &Path, destination: &Path) -> Result<(), String> {
    let temporary_wide = wide(&temporary.to_string_lossy());
    let destination_wide = wide(&destination.to_string_lossy());
    let moved = unsafe {
        MoveFileExW(
            PCWSTR::from_raw(temporary_wide.as_ptr()),
            PCWSTR::from_raw(destination_wide.as_ptr()),
            MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
        )
    };
    if moved.is_err() {
        let error = win32_error();
        return Err(format!(
            "Windows could not move the verified update archive to {}: {}",
            destination.display(),
            std::io::Error::from_raw_os_error(error as i32)
        ));
    }
    Ok(())
}

/// Downloads the release archive from its official GitHub URL into
/// `destination`, verifies length and SHA-256 against the signed manifest,
/// and replaces the destination atomically only after verification succeeds.
pub fn download_archive_to_path(
    url: &str,
    destination: &Path,
    manifest: &UpdateManifest,
) -> Result<DownloadedArchive, String> {
    validate_release_asset_url(url, &manifest.archive.name)?;
    let parent = destination
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .ok_or_else(|| "An update staging folder is required.".to_string())?;
    fs::create_dir_all(parent)
        .map_err(|error| format!("The update staging folder could not be created: {error}"))?;
    let temporary = parent.join(format!(".norlith-update-{}.tmp", unique_token()));
    let mut response = open_approved_request(url)?;
    let staged = stage_archive_reader(&mut response, &temporary, manifest);
    let downloaded = match staged {
        Ok(downloaded) => downloaded,
        Err(error) => {
            let _ = fs::remove_file(&temporary);
            return Err(error);
        }
    };
    if let Err(error) = replace_staged_file(&temporary, destination) {
        let _ = fs::remove_file(&temporary);
        return Err(error);
    }
    Ok(downloaded)
}

/// Returns the protected per-machine update folder under ProgramData.
pub fn update_root_from_programdata(program_data: &str) -> Option<PathBuf> {
    let trimmed = program_data.trim();
    if trimmed.is_empty() {
        return None;
    }
    Some(Path::new(trimmed).join("NorlithCleaner").join("updates"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn https_urls_are_split_and_non_https_is_refused() {
        assert_eq!(
            parse_https_url("https://api.github.com/repos/a/b/releases/latest").unwrap(),
            (
                "api.github.com".to_string(),
                "/repos/a/b/releases/latest".to_string()
            )
        );
        assert_eq!(
            parse_https_url("https://example.test").unwrap(),
            ("example.test".to_string(), "/".to_string())
        );
        assert!(parse_https_url("http://api.github.com/x").is_err());
        assert!(parse_https_url("https:///missing-host").is_err());
        assert!(parse_https_url("https://user@example.test/x").is_err());
    }

    #[test]
    #[ignore = "contacts api.github.com; run explicitly for a live check"]
    fn live_latest_release_check_returns_a_result() {
        // The product repository has no published stable release yet, so its
        // endpoint reports that honestly; a known public repository proves the
        // HTTPS/JSON path works end to end.
        let missing = fetch_latest_release_json();
        println!("product feed: {missing:?}");
        assert!(missing.is_err() || missing.unwrap().contains("tag_name"));
        let json = fetch_https_text(
            "https://api.github.com/repos/rust-lang/rust/releases/latest",
            MAX_RESPONSE_BYTES,
        )
        .expect("live public latest-release fetch should work");
        assert!(json.contains("tag_name"));
        assert!(json.contains("\"assets\""));
        let check = evaluate_latest_release(ReleaseVersion::current("0.0.0").unwrap(), &json);
        println!("live parse: {check:?}");
    }

    #[test]
    fn approved_hosts_and_redirects_stay_on_official_github_https() {
        assert!(approved_release_host("github.com"));
        assert!(approved_release_host("GitHub.com"));
        assert!(approved_release_host("objects.githubusercontent.com"));
        assert!(approved_release_host(
            "release-assets.githubusercontent.com"
        ));
        assert!(!approved_release_host("example.test"));
        assert!(!approved_release_host("github.com.example.test"));

        assert_eq!(
            resolve_redirect_url(
                "https://github.com/sheikhti1205/NorlithCleaner/releases/download/v0.2.0/NorlithCleaner-0.2.0-win-x64.zip",
                "/sheikhti1205/NorlithCleaner/releases/download/v0.2.0/NorlithCleaner-0.2.0-win-x64.zip?token=1"
            )
            .unwrap(),
            "https://github.com/sheikhti1205/NorlithCleaner/releases/download/v0.2.0/NorlithCleaner-0.2.0-win-x64.zip?token=1"
        );
        assert_eq!(
            resolve_redirect_url(
                "https://github.com/a/b",
                "https://objects.githubusercontent.com/release-asset"
            )
            .unwrap(),
            "https://objects.githubusercontent.com/release-asset"
        );
        assert!(
            resolve_redirect_url("https://github.com/a/b", "http://github.com/a/b")
                .unwrap_err()
                .contains("insecure")
        );
        assert!(
            resolve_redirect_url("https://github.com/a/b", "https://example.test/a")
                .unwrap_err()
                .contains("approved")
        );
        assert!(resolve_redirect_url("https://github.com/a/b", "//example.test/a").is_err());
        assert!(resolve_redirect_url("https://github.com/a/b", "").is_err());
    }

    fn test_manifest(content: &[u8]) -> UpdateManifest {
        let digest = norlith_core::sha256::sha256_hex(content);
        let file_digest = norlith_core::sha256::sha256_hex(b"file");
        let text = format!(
            r#"{{
                "product":"norlith-cleaner",
                "channel":"stable",
                "version":"0.2.0",
                "architecture":"x64",
                "archive":{{"name":"NorlithCleaner-0.2.0-win-x64.zip","size":{},"sha256":"{digest}"}},
                "files":[
                    {{"name":"NorlithCleaner.exe","size":4,"sha256":"{file_digest}"}},
                    {{"name":"LICENSE","size":4,"sha256":"{file_digest}"}},
                    {{"name":"NOTICE","size":4,"sha256":"{file_digest}"}}
                ]
            }}"#,
            content.len()
        );
        norlith_core::update::parse_update_manifest(text.as_bytes()).unwrap()
    }

    #[test]
    fn staged_archive_reader_verifies_manifest_and_rejects_wrong_bytes() {
        let content = b"verified update archive bytes";
        let manifest = test_manifest(content);
        let root = std::env::temp_dir().join(format!("norlith-update-stage-{}", unique_token()));
        fs::create_dir_all(&root).unwrap();
        let destination = root.join("archive.zip");

        let mut cursor = std::io::Cursor::new(content.to_vec());
        let downloaded = stage_archive_reader(&mut cursor, &destination, &manifest).unwrap();
        assert_eq!(downloaded.size_bytes, content.len() as u64);
        assert_eq!(downloaded.sha256, norlith_core::sha256::sha256_hex(content));
        assert_eq!(fs::read(&destination).unwrap(), content);

        let wrong_destination = root.join("wrong.zip");
        let mut wrong = std::io::Cursor::new(b"tampered update archive bytes".to_vec());
        assert!(
            stage_archive_reader(&mut wrong, &wrong_destination, &manifest)
                .unwrap_err()
                .contains("SHA-256")
        );
        let mut oversized = std::io::Cursor::new(vec![0u8; content.len() + 1]);
        assert!(
            stage_archive_reader(&mut oversized, &wrong_destination, &manifest)
                .unwrap_err()
                .contains("larger")
        );
        let _ = fs::remove_dir_all(&root);

        let rejected = download_archive_to_path(
            "https://example.test/NorlithCleaner-0.2.0-win-x64.zip",
            &destination,
            &manifest,
        );
        assert!(rejected.unwrap_err().contains("official HTTPS"));
        assert!(fetch_update_manifest(
            ReleaseVersion::parse("0.1.0").unwrap(),
            "https://example.test/NorlithCleaner-0.2.0-win-x64.manifest.json",
            "https://example.test/NorlithCleaner-0.2.0-win-x64.zip.sig",
            &[0u8; 32],
        )
        .unwrap_err()
        .contains("approved"));
    }

    #[test]
    fn update_root_uses_programdata_and_rejects_empty_locations() {
        assert_eq!(
            update_root_from_programdata(r"C:\ProgramData"),
            Some(PathBuf::from(r"C:\ProgramData\NorlithCleaner\updates"))
        );
        assert_eq!(update_root_from_programdata("   "), None);
    }
}
