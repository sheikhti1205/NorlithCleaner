//! Minimal HTTPS GET through the built-in WinHTTP library for the manual
//! update check. No token, installation id or profile data is sent.
//!
//! The check is request-only: it fetches the public latest-release JSON from
//! GitHub Releases and evaluates it with `norlith_core::update`. Downloads and
//! installation remain separate, authenticated steps.

use std::ffi::c_void;
use std::ptr;

use norlith_core::update::{
    evaluate_latest_release, ReleaseVersion, UpdateCheck, LATEST_RELEASE_URL,
};

const WINHTTP_ACCESS_TYPE_DEFAULT_PROXY: u32 = 0;
const WINHTTP_FLAG_SECURE: u32 = 0x0080_0000;
const WINHTTP_QUERY_STATUS_CODE: u32 = 19;
const WINHTTP_QUERY_FLAG_NUMBER: u32 = 0x2000_0000;
const HTTP_STATUS_OK: u32 = 200;
const INTERNET_DEFAULT_HTTPS_PORT: u16 = 443;
const MAX_RESPONSE_BYTES: usize = 512 * 1024;
const READ_CHUNK_BYTES: usize = 16 * 1024;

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
}
