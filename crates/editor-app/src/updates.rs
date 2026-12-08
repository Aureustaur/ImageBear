//! Optional GitHub release check.
//!
//! ImageBear edits entirely offline. This module backs the one network request the application
//! can make, and only after the user asks for it from Help > Check for Updates, or turns on
//! "Check for updates on startup" in Preferences (off by default).
//!
//! The request is a single HTTPS GET for the repository's latest release. Nothing about the
//! document, the user, or the machine is sent beyond the version in the User-Agent header.

use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::Duration;

const HOST: &str = "api.github.com";
const LATEST_RELEASE_PATH: &str = "/repos/Aureustaur/ImageBear/releases/latest";
const RELEASES_URL: &str = "https://github.com/Aureustaur/ImageBear/releases";
/// The startup setting asks GitHub at most this often, however many times the app is opened.
pub const STARTUP_CHECK_INTERVAL_SECS: u64 = 24 * 60 * 60;
const CONNECT_TIMEOUT: Duration = Duration::from_secs(8);
const IO_TIMEOUT: Duration = Duration::from_secs(15);
/// A release payload is a few kilobytes; anything past this is not a release list.
const MAX_RESPONSE: usize = 512 * 1024;

/// The outcome of one release check.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UpdateStatus {
    UpToDate {
        current: String,
        latest: String,
    },
    Available {
        current: String,
        latest: String,
        url: String,
    },
    Failed {
        message: String,
    },
}

/// A release check running on a worker thread.
pub struct UpdateCheck {
    rx: Receiver<UpdateStatus>,
}

impl UpdateCheck {
    /// Starts a check against the current build's version.
    pub fn start() -> Self {
        let (tx, rx) = mpsc::channel();
        let current = env!("CARGO_PKG_VERSION").to_string();
        std::thread::spawn(move || {
            let _ = tx.send(query(&current));
        });
        Self { rx }
    }

    /// Returns the result once the worker finishes, without blocking.
    pub fn poll(&self) -> Option<UpdateStatus> {
        match self.rx.try_recv() {
            Ok(status) => Some(status),
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => Some(UpdateStatus::Failed {
                message: "The update check stopped before it finished.".to_string(),
            }),
        }
    }
}

/// Seconds since the Unix epoch, or zero if the clock is set before it.
pub fn now_unix() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs())
}

/// Whether a startup check is due, given the last one in Unix seconds.
pub fn startup_check_due(last_check: Option<u64>, now: u64) -> bool {
    match last_check {
        Some(last) => now.saturating_sub(last) >= STARTUP_CHECK_INTERVAL_SECS,
        None => true,
    }
}

fn query(current: &str) -> UpdateStatus {
    let (tag, url) = match fetch_latest_release() {
        Ok(release) => release,
        Err(message) => return UpdateStatus::Failed { message },
    };
    let latest = tag.trim_start_matches('v').to_string();
    if is_newer(&latest, current) {
        UpdateStatus::Available {
            current: current.to_string(),
            latest,
            url,
        }
    } else {
        UpdateStatus::UpToDate {
            current: current.to_string(),
            latest,
        }
    }
}

/// Fetches the latest release's tag and page URL.
fn fetch_latest_release() -> Result<(String, String), String> {
    let connector = native_tls::TlsConnector::new()
        .map_err(|err| format!("TLS is unavailable on this system: {err}"))?;
    let address = (HOST, 443u16)
        .to_socket_addrs()
        .map_err(|err| format!("Cannot look up {HOST}: {err}"))?
        .next()
        .ok_or_else(|| format!("Cannot look up {HOST}."))?;
    let stream = TcpStream::connect_timeout(&address, CONNECT_TIMEOUT)
        .map_err(|err| format!("Cannot reach {HOST}: {err}"))?;
    // Timeouts are best-effort: a socket that refuses them still works with blocking reads.
    let _ = stream.set_read_timeout(Some(IO_TIMEOUT));
    let _ = stream.set_write_timeout(Some(IO_TIMEOUT));
    let mut tls = connector
        .connect(HOST, stream)
        .map_err(|err| format!("The secure connection failed: {err}"))?;

    let request = format!(
        "GET {LATEST_RELEASE_PATH} HTTP/1.1\r\n\
         Host: {HOST}\r\n\
         User-Agent: ImageBear/{}\r\n\
         Accept: application/vnd.github+json\r\n\
         Connection: close\r\n\r\n",
        env!("CARGO_PKG_VERSION")
    );
    tls.write_all(request.as_bytes())
        .map_err(|err| format!("Sending the request failed: {err}"))?;
    tls.flush()
        .map_err(|err| format!("Sending the request failed: {err}"))?;

    let mut raw = Vec::new();
    let mut buf = [0u8; 8 * 1024];
    loop {
        match tls.read(&mut buf) {
            Ok(0) => break,
            Ok(read) => {
                raw.extend_from_slice(&buf[..read]);
                if raw.len() > MAX_RESPONSE {
                    return Err("The release list was unexpectedly large.".to_string());
                }
            }
            Err(err) if err.kind() == std::io::ErrorKind::Interrupted => {}
            Err(err) => return Err(format!("Reading the release list failed: {err}")),
        }
    }

    let body = response_body(&raw)?;
    let release: serde_json::Value = serde_json::from_slice(&body)
        .map_err(|err| format!("The release list could not be read: {err}"))?;
    let tag = release
        .get("tag_name")
        .and_then(serde_json::Value::as_str)
        .filter(|tag| !tag.is_empty())
        .ok_or_else(|| "The latest release has no version tag.".to_string())?;
    let url = release
        .get("html_url")
        .and_then(serde_json::Value::as_str)
        .filter(|url| url.starts_with("https://"))
        .unwrap_or(RELEASES_URL);
    Ok((tag.to_string(), url.to_string()))
}

/// Splits an HTTP/1.1 response into its body, enforcing a 200 and decoding chunked bodies.
fn response_body(raw: &[u8]) -> Result<Vec<u8>, String> {
    let split = raw
        .windows(4)
        .position(|window| window == b"\r\n\r\n")
        .ok_or_else(|| "The release list response was incomplete.".to_string())?;
    let head = &raw[..split];
    let body = &raw[split + 4..];

    let head = std::str::from_utf8(head)
        .map_err(|_| "The release list response was malformed.".to_string())?;
    let status = head
        .lines()
        .next()
        .and_then(|line| line.split_whitespace().nth(1))
        .and_then(|code| code.parse::<u16>().ok())
        .ok_or_else(|| "The release list response had no status.".to_string())?;
    match status {
        200 => {}
        403 | 429 => {
            return Err("GitHub refused the check; try again later.".to_string());
        }
        _ => return Err(format!("GitHub answered with HTTP {status}.")),
    }

    let chunked = head.lines().skip(1).any(|line| {
        let mut parts = line.splitn(2, ':');
        let name = parts.next().unwrap_or_default().trim();
        name.eq_ignore_ascii_case("transfer-encoding")
            && parts
                .next()
                .is_some_and(|value| value.to_ascii_lowercase().contains("chunked"))
    });
    if chunked {
        dechunk(body)
    } else {
        Ok(body.to_vec())
    }
}

/// Collects the payload of a chunked body, stopping at the terminating zero-length chunk.
fn dechunk(body: &[u8]) -> Result<Vec<u8>, String> {
    let mut payload = Vec::new();
    let mut cursor = 0usize;
    loop {
        if cursor >= body.len() {
            return Err("The release list response was cut short.".to_string());
        }
        let line_end = body[cursor..]
            .windows(2)
            .position(|window| window == b"\r\n")
            .ok_or_else(|| "The release list response was cut short.".to_string())?
            + cursor;
        let size_line = std::str::from_utf8(&body[cursor..line_end])
            .map_err(|_| "The release list response was malformed.".to_string())?;
        let size = usize::from_str_radix(size_line.split(';').next().unwrap_or("").trim(), 16)
            .map_err(|_| "The release list response was malformed.".to_string())?;
        if size == 0 {
            break;
        }
        let start = line_end + 2;
        let stop = start
            .checked_add(size)
            .filter(|stop| *stop <= body.len())
            .ok_or_else(|| "The release list response was cut short.".to_string())?;
        payload.extend_from_slice(&body[start..stop]);
        cursor = stop + 2;
    }
    Ok(payload)
}

/// Whether `candidate` is a later release than `current`, ignoring pre-release suffixes.
fn is_newer(candidate: &str, current: &str) -> bool {
    match (version_parts(candidate), version_parts(current)) {
        (Some(candidate), Some(current)) => candidate > current,
        _ => false,
    }
}

fn version_parts(version: &str) -> Option<(u64, u64, u64)> {
    let core = version
        .trim()
        .trim_start_matches('v')
        .split(['-', '+'])
        .next()?;
    let mut parts = core.split('.').map(|part| part.parse::<u64>());
    let major = parts.next()?.ok()?;
    let minor = parts.next().unwrap_or(Ok(0)).ok()?;
    let patch = parts.next().unwrap_or(Ok(0)).ok()?;
    Some((major, minor, patch))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compares_release_tags() {
        assert!(is_newer("2.0.7", "2.0.6"));
        assert!(is_newer("v2.1.0", "2.0.9"));
        assert!(is_newer("3.0", "2.9.9"));
        assert!(!is_newer("2.0.6", "2.0.6"));
        assert!(!is_newer("2.0.5", "2.0.6"));
        assert!(!is_newer("nightly", "2.0.6"));
    }

    #[test]
    fn a_startup_check_is_due_once_a_day() {
        const DAY: u64 = STARTUP_CHECK_INTERVAL_SECS;
        assert!(startup_check_due(None, 1_000));
        assert!(!startup_check_due(Some(1_000), 1_000));
        assert!(!startup_check_due(Some(1_000), 1_000 + DAY - 1));
        assert!(startup_check_due(Some(1_000), 1_000 + DAY));
        // A clock that moved backwards holds the check back instead of repeating it.
        assert!(!startup_check_due(Some(2_000), 1_000));
    }

    #[test]
    fn reads_a_plain_response() {
        let raw = b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok";
        assert_eq!(response_body(raw).unwrap(), b"ok");
    }

    #[test]
    fn decodes_a_chunked_response() {
        let raw =
            b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n4\r\n{\"a\"\r\n3\r\n:1}\r\n0\r\n\r\n";
        assert_eq!(response_body(raw).unwrap(), b"{\"a\":1}");
    }

    #[test]
    fn reports_backend_errors() {
        let raw = b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\n\r\n";
        assert!(response_body(raw).unwrap_err().contains("refused"));
    }

    /// Opt-in: `cargo test -p editor-app live_check -- --ignored` makes the real request.
    #[test]
    #[ignore = "needs network access"]
    fn live_check() {
        let status = query(env!("CARGO_PKG_VERSION"));
        assert!(!matches!(status, UpdateStatus::Failed { .. }), "{status:?}");
    }
}
