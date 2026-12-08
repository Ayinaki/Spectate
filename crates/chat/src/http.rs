//! The request path the emote and VOD clients share. Each provider keeps its
//! URL, its body limits, its error text and its parsing; this module owns one
//! delayed retry, the cancel checks, and the bounded body readers.

use std::io::Read;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use rand::Rng;

use crate::{Error, USER_AGENT};

/// A 429 is retried once like a 5xx, in every client. One delayed retry of a
/// few hundred milliseconds covers a rate limit, and a second failure returns,
/// so the two-attempt ceiling does not change and no client can loop.
pub(crate) fn retryable(err: &ureq::Error) -> bool {
    match err {
        ureq::Error::Timeout(_) | ureq::Error::Io(_) => true,
        ureq::Error::StatusCode(status) => *status == 429 || *status >= 500,
        _ => false,
    }
}

pub(crate) fn check_cancel(cancel: Option<&Arc<AtomicBool>>) -> Result<(), Error> {
    if cancel.is_some_and(|cancel| cancel.load(Ordering::Relaxed)) {
        return Err(Error::Cancelled);
    }
    Ok(())
}

/// Wait 250 to 500ms, waking every 25ms so a cancel stops the wait.
pub(crate) fn backoff(cancel: Option<&Arc<AtomicBool>>) -> Result<(), Error> {
    check_cancel(cancel)?;
    let millis = 250 + rand::rng().random_range(0..250u64);
    let deadline = Instant::now() + Duration::from_millis(millis);
    while Instant::now() < deadline {
        check_cancel(cancel)?;
        std::thread::sleep(Duration::from_millis(25));
    }
    check_cancel(cancel)
}

/// One GET with the cancel checks and the single retry.
pub(crate) fn get<T>(
    agent: &ureq::Agent,
    cancel: Option<&Arc<AtomicBool>>,
    url: &str,
    read: impl Fn(&mut ureq::http::Response<ureq::Body>) -> Result<T, Error>,
) -> Result<T, Error> {
    retry(
        cancel,
        || agent.get(url).header("User-Agent", USER_AGENT).call(),
        read,
    )
}

/// The request loop behind `get`, shared with the replay client's POST. The
/// cancel flag is checked before the send, after the body is read, and while
/// backing off, so a request cancelled during its body never reaches parsing.
pub(crate) fn retry<T>(
    cancel: Option<&Arc<AtomicBool>>,
    mut send: impl FnMut() -> Result<ureq::http::Response<ureq::Body>, ureq::Error>,
    read: impl Fn(&mut ureq::http::Response<ureq::Body>) -> Result<T, Error>,
) -> Result<T, Error> {
    let mut retried = false;
    check_cancel(cancel)?;

    loop {
        check_cancel(cancel)?;
        match send() {
            Ok(mut response) => {
                let value = read(&mut response)?;
                check_cancel(cancel)?;
                return Ok(value);
            }
            Err(err) if !retried && retryable(&err) => {
                retried = true;
                backoff(cancel)?;
            }
            Err(err) => return Err(err.into()),
        }
    }
}

/// Read at most `limit` bytes from a body. `None` means the body was larger.
fn read_bounded(mut reader: impl Read, limit: usize) -> Result<Option<Vec<u8>>, Error> {
    let mut bytes = Vec::new();
    reader
        .by_ref()
        .take(limit as u64 + 1)
        .read_to_end(&mut bytes)?;
    Ok((bytes.len() <= limit).then_some(bytes))
}

/// A provider response body. An oversized body is an HTTP error naming the
/// provider, which is what the emote clients report.
pub(crate) fn read_limited(reader: impl Read, limit: usize, label: &str) -> Result<Vec<u8>, Error> {
    read_bounded(reader, limit)?
        .ok_or_else(|| Error::Http(format!("{label} response exceeds the {limit} byte limit")))
}

/// A 7TV download body. An oversized body is `DownloadTooLarge`, which the
/// emote card's fallback chain keys on.
pub(crate) fn read_download(reader: impl Read, limit: usize) -> Result<Vec<u8>, Error> {
    read_bounded(reader, limit)?.ok_or(Error::DownloadTooLarge(limit))
}

/// A 7TV text body: capped like a download, and it must be UTF-8.
pub(crate) fn read_text_limited(reader: impl Read, limit: usize) -> Result<String, Error> {
    String::from_utf8(read_download(reader, limit)?).map_err(|err| Error::Http(err.to_string()))
}

#[cfg(test)]
mod tests {
    use std::io::{Cursor, Read, Write};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::Duration;

    use super::{read_download, read_limited, read_text_limited, retryable};
    use crate::Error;

    #[test]
    fn a_provider_body_stops_at_the_limit() {
        let exact = read_limited(Cursor::new(vec![7u8; 16]), 16, "BTTV").unwrap();
        assert_eq!(exact.len(), 16);

        let oversized = read_limited(Cursor::new(vec![7u8; 17]), 16, "FFZ");
        assert!(matches!(oversized, Err(Error::Http(_))));
    }

    #[test]
    fn the_download_reader_stops_at_the_limit() {
        let exact = read_download(Cursor::new(vec![7u8; 16]), 16).unwrap();
        assert_eq!(exact.len(), 16);

        let oversized = read_download(Cursor::new(vec![7u8; 17]), 16);
        assert!(matches!(oversized, Err(Error::DownloadTooLarge(16))));
    }

    #[test]
    fn a_set_body_is_capped_and_must_be_utf8() {
        assert_eq!(
            read_text_limited(Cursor::new(b"{\"emotes\":[]}".to_vec()), 64).unwrap(),
            "{\"emotes\":[]}"
        );
        assert!(matches!(
            read_text_limited(Cursor::new(vec![7u8; 17]), 16),
            Err(Error::DownloadTooLarge(16))
        ));
        assert!(matches!(
            read_text_limited(Cursor::new(vec![0xff, 0xfe]), 16),
            Err(Error::Http(_))
        ));
    }

    #[test]
    fn a_rate_limit_is_retried_once() {
        assert!(retryable(&ureq::Error::StatusCode(429)));
        assert!(retryable(&ureq::Error::StatusCode(503)));
        assert!(!retryable(&ureq::Error::StatusCode(404)));
    }

    #[test]
    fn a_cancel_during_the_body_returns_cancelled() {
        let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).expect("a listener");
        let addr = listener.local_addr().expect("the bound address");
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().expect("a connection");
            let mut request = [0u8; 1024];
            let _ = stream.read(&mut request);
            stream
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok")
                .expect("a response");
        });

        let agent: ureq::Agent = ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(5)))
            .build()
            .into();
        let cancel = Arc::new(AtomicBool::new(false));
        let result = super::get(
            &agent,
            Some(&cancel),
            &format!("http://{addr}/emote"),
            |response| {
                // The body is there, but the cancel lands before it is read.
                cancel.store(true, Ordering::Relaxed);
                let mut body = String::new();
                response.body_mut().as_reader().read_to_string(&mut body)?;
                Ok(body)
            },
        );

        server.join().expect("the server thread");
        assert!(matches!(result, Err(Error::Cancelled)), "{result:?}");
    }
}
