//! Microsoft Edge's read-aloud service, spoken directly.
//!
//! This replaces the `msedge-tts` crate rather than wrapping it. That crate
//! verifies TLS through `rustls-platform-verifier`, which on Android needs a
//! JNI handshake plus a Kotlin component on the classpath - and the dependency
//! graph ended up with two incompatible versions of it, one behind the
//! websocket and one behind the voice list, so no single Android library could
//! satisfy both. Bundled webpki roots sidestep the platform store entirely and
//! behave identically on all four targets.
//!
//! Owning the connection also means owning the proxy. The endpoint refuses a
//! direct websocket upgrade on some networks while answering ordinary HTTPS
//! from the same host, so being able to route the socket is what makes the
//! zero-configuration provider usable there at all.

use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::Arc;

use futures_util::{SinkExt, StreamExt};
use serde::Serialize;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::http::header;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::Connector;

use crate::sec_ms_gec_v2;

const HOST: &str = "speech.platform.bing.com";
pub(crate) const TRUSTED_CLIENT_TOKEN: &str = "6A5AA1D4EAFF4E9FB37E23D68491D6F4";
const VOICE_LIST_URL: &str = "https://speech.platform.bing.com/consumer/speech/synthesize/readaloud/voices/list?trustedclienttoken=6A5AA1D4EAFF4E9FB37E23D68491D6F4";
const WSS_PATH: &str = "/consumer/speech/synthesize/readaloud/edge/v1";
const USER_AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/143.0.0.0 Safari/537.36 Edg/143.0.0.0";
const ORIGIN: &str = "chrome-extension://jdiccldimpdaibmpdkjnbmckianbfold";
/// Ships alongside the Sec-MS-GEC token; the service rejects a stale pairing.
/// The `2-` prefix is the v2 signature (see `sec_ms_gec_v2`); Microsoft
/// started rejecting the old `1-` prefix with HTTP 403 in October 2026.
const SEC_MS_GEC_VERSION: &str = "2-143.0.3650.75";

/// The default output format: mp3 is what the frontend player expects.
pub const AUDIO_FORMAT: &str = "audio-24khz-48kbitrate-mono-mp3";

/// One voice from the Edge catalog, trimmed to what the picker shows.
#[derive(Debug, Clone, serde::Deserialize)]
pub struct Voice {
    #[serde(rename = "ShortName")]
    pub short_name: Option<String>,
    #[serde(rename = "Locale")]
    pub locale: Option<String>,
    #[serde(rename = "Gender")]
    pub gender: Option<String>,
    #[serde(rename = "FriendlyName")]
    pub friendly_name: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct SpeechConfig {
    pub voice: String,
    pub audio_format: String,
}

impl SpeechConfig {
    pub fn new(voice: &str) -> Self {
        Self {
            voice: voice.to_string(),
            audio_format: AUDIO_FORMAT.to_string(),
        }
    }
}

/// Fetch the voice catalog. Plain HTTPS, so this keeps working on networks
/// where the synthesis websocket cannot connect.
pub async fn list_voices(client: &reqwest::Client) -> Result<Vec<Voice>, String> {
    let response = client
        .get(VOICE_LIST_URL)
        .header(header::USER_AGENT, USER_AGENT)
        .header(header::ORIGIN, ORIGIN)
        .send()
        .await
        .map_err(|err| format!("Failed to load Edge voices: {err}"))?;

    if !response.status().is_success() {
        return Err(format!(
            "Failed to load Edge voices: HTTP {}",
            response.status()
        ));
    }

    response
        .json::<Vec<Voice>>()
        .await
        .map_err(|err| format!("Failed to parse the Edge voice list: {err}"))
}

/// Seconds to add to this machine's clock to get Microsoft's. The token is
/// derived from the time, so a clock that is off by more than the service
/// tolerates would otherwise be refused with 403 forever.
static CLOCK_OFFSET: AtomicI64 = AtomicI64::new(0);

fn local_unix_seconds() -> i64 {
    chrono::Utc::now().timestamp()
}

/// The token Microsoft's read-aloud endpoint requires outside a few regions.
/// See [`sec_ms_gec_v2`] for the format the service now demands.
fn sec_ms_gec() -> String {
    let now = local_unix_seconds() + CLOCK_OFFSET.load(Ordering::Relaxed);
    sec_ms_gec_v2::token_at(now.max(0) as u64)
}

/// Adopt the server's time from a refusal's `Date` header. Returns whether
/// that yields a different token, and so whether asking again can help.
fn correct_clock(offset: &AtomicI64, local_now: i64, date: Option<&str>) -> bool {
    let Some(server_now) = date.and_then(|date| chrono::DateTime::parse_from_rfc2822(date).ok())
    else {
        return false;
    };
    let server_now = server_now.timestamp();
    let previous = local_now + offset.swap(server_now - local_now, Ordering::Relaxed);
    let window = sec_ms_gec_v2::WINDOW_SECONDS as i64;
    previous.div_euclid(window) != server_now.div_euclid(window)
}

fn timestamp() -> String {
    chrono::Local::now().to_rfc2822()
}

fn config_message(config: &SpeechConfig) -> Message {
    let body = format!(
        r#"{{"context":{{"synthesis":{{"audio":{{"metadataoptions":{{"sentenceBoundaryEnabled":"false","wordBoundaryEnabled":"true"}},"outputFormat":"{}"}}}}}}}}"#,
        config.audio_format
    );
    Message::Text(
        format!(
            "X-Timestamp:{}\r\nContent-Type:application/json; charset=utf-8\r\nPath:speech.config\r\n\r\n{}",
            timestamp(),
            body
        )
        .into(),
    )
}

/// SSML is XML, so anything the user looked up has to be escaped before it is
/// pasted into the document - a headword containing `&` would otherwise make
/// the service reject the whole request.
fn escape_xml(text: &str) -> String {
    let mut escaped = String::with_capacity(text.len());
    for character in text.chars() {
        match character {
            '&' => escaped.push_str("&amp;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            '"' => escaped.push_str("&quot;"),
            '\'' => escaped.push_str("&apos;"),
            _ => escaped.push(character),
        }
    }
    escaped
}

fn ssml_message(text: &str, config: &SpeechConfig) -> Message {
    let ssml = format!(
        "<speak version='1.0' xmlns='http://www.w3.org/2001/10/synthesis' xml:lang='en-US'>\
<voice name='{}'><prosody pitch='+0Hz' rate='+0%' volume='+0%'>{}</prosody></voice></speak>",
        escape_xml(&config.voice),
        escape_xml(text)
    );
    Message::Text(
        format!(
            "X-RequestId:{}\r\nContent-Type:application/ssml+xml\r\nX-Timestamp:{}\r\nPath:ssml\r\n\r\n{}",
            uuid::Uuid::new_v4().simple(),
            timestamp(),
            ssml
        )
        .into(),
    )
}

/// Any transport the websocket can ride on: a direct socket, a CONNECT tunnel
/// or a SOCKS5 connection all end up here.
trait Transport: AsyncRead + AsyncWrite + Unpin + Send {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send> Transport for T {}

/// Open the TCP path to the endpoint, going through a proxy when one is given.
async fn open_transport(proxy: Option<&str>, ca: &str) -> Result<Box<dyn Transport>, String> {
    let Some(proxy) = proxy else {
        let stream = TcpStream::connect((HOST, 443))
            .await
            .map_err(|err| format!("Failed to reach {HOST}: {err}"))?;
        stream.set_nodelay(true).ok();
        return Ok(Box::new(stream));
    };

    let url = url_parts(proxy)?;

    match url.scheme.as_str() {
        "socks5" | "socks5h" | "socks" => {
            let stream = if let Some(credentials) = &url.credentials {
                let (username, password) = credentials.split_once(':').unwrap_or((credentials, ""));
                tokio_socks::tcp::Socks5Stream::connect_with_password(
                    url.authority.as_str(),
                    (HOST, 443u16),
                    username,
                    password,
                )
                .await
            } else {
                tokio_socks::tcp::Socks5Stream::connect(url.authority.as_str(), (HOST, 443u16))
                    .await
            }
            .map_err(|err| {
                format!(
                    "SOCKS5 proxy {} refused the connection: {err}",
                    url.authority
                )
            })?;
            Ok(Box::new(stream))
        }
        "http" | "https" => {
            let stream = TcpStream::connect(url.authority.as_str())
                .await
                .map_err(|err| format!("Failed to reach proxy {}: {err}", url.authority))?;
            stream.set_nodelay(true).ok();
            let mut stream: Box<dyn Transport> = if url.scheme == "https" {
                let authority: tokio_tungstenite::tungstenite::http::uri::Authority = url
                    .authority
                    .parse()
                    .map_err(|_| "Invalid HTTPS proxy address".to_string())?;
                let host = authority.host().trim_matches(['[', ']']).to_string();
                let server_name = rustls::pki_types::ServerName::try_from(host)
                    .map_err(|_| "Invalid HTTPS proxy hostname".to_string())?;
                let connector =
                    tokio_rustls::TlsConnector::from(Arc::new(crate::net::tls_config(ca)?));
                Box::new(
                    connector
                        .connect(server_name, stream)
                        .await
                        .map_err(|e| format!("HTTPS proxy TLS failed: {e}"))?,
                )
            } else {
                Box::new(stream)
            };
            http_connect(&mut stream, url.credentials.as_deref()).await?;
            Ok(stream)
        }
        other => Err(format!(
            "Unsupported proxy scheme '{other}'. Use http, https or socks5."
        )),
    }
}

struct ProxyUrl {
    scheme: String,
    authority: String,
    credentials: Option<String>,
}

/// Split `<scheme>://<user>:<pass>@<host>:<port>`. A bare `host:port` is
/// treated as HTTP, which is what every other tool does with a proxy string
/// that omits the scheme.
fn url_parts(proxy: &str) -> Result<ProxyUrl, String> {
    let proxy = proxy.trim();
    let (scheme, rest) = match proxy.split_once("://") {
        Some((scheme, rest)) => (scheme.to_ascii_lowercase(), rest),
        None => ("http".to_string(), proxy),
    };

    let rest = rest.trim_end_matches('/');
    let (credentials, authority) = match rest.rsplit_once('@') {
        Some((credentials, authority)) => (Some(credentials.to_string()), authority),
        None => (None, rest),
    };

    if authority.is_empty() || !authority.contains(':') {
        return Err(format!(
            "Proxy address '{proxy}' needs a host and a port, for example http://127.0.0.1:7890."
        ));
    }

    Ok(ProxyUrl {
        scheme,
        authority: authority.to_string(),
        credentials,
    })
}

/// Establish a CONNECT tunnel to the endpoint through an HTTP proxy.
async fn http_connect<S>(stream: &mut S, credentials: Option<&str>) -> Result<(), String>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    use base64::{engine::general_purpose, Engine as _};

    let authorization = credentials
        .map(|credentials| {
            format!(
                "Proxy-Authorization: Basic {}\r\n",
                general_purpose::STANDARD.encode(credentials)
            )
        })
        .unwrap_or_default();

    let request = format!("CONNECT {HOST}:443 HTTP/1.1\r\nHost: {HOST}:443\r\n{authorization}\r\n");
    stream
        .write_all(request.as_bytes())
        .await
        .map_err(|err| format!("Failed to send CONNECT to the proxy: {err}"))?;

    // Read only until the end of the headers: whatever follows already belongs
    // to the tunnelled TLS session and must not be consumed here.
    let mut response = Vec::with_capacity(256);
    let mut byte = [0u8; 1];
    while !response.ends_with(b"\r\n\r\n") {
        let read = stream
            .read(&mut byte)
            .await
            .map_err(|err| format!("Proxy closed the connection: {err}"))?;
        if read == 0 {
            return Err("Proxy closed the connection during CONNECT.".to_string());
        }
        response.push(byte[0]);
        if response.len() > 8192 {
            return Err("Proxy sent an oversized CONNECT response.".to_string());
        }
    }

    let head = String::from_utf8_lossy(&response);
    let status = head.lines().next().unwrap_or_default();
    if !status.contains(" 200") {
        return Err(format!("Proxy refused the CONNECT tunnel: {status}"));
    }

    Ok(())
}

fn tls_connector(ca: &str) -> Result<Connector, String> {
    Ok(Connector::Rustls(Arc::new(crate::net::tls_config(ca)?)))
}

#[derive(Debug)]
struct EdgeError {
    message: String,
    retryable: bool,
}

impl From<String> for EdgeError {
    fn from(message: String) -> Self {
        Self {
            message,
            retryable: false,
        }
    }
}

impl EdgeError {
    fn from_socket(error: tokio_tungstenite::tungstenite::Error) -> Self {
        use tokio_tungstenite::tungstenite::{error::ProtocolError, Error};
        let retryable = match &error {
            Error::Io(err) => matches!(
                err.kind(),
                std::io::ErrorKind::ConnectionReset
                    | std::io::ErrorKind::ConnectionAborted
                    | std::io::ErrorKind::BrokenPipe
                    | std::io::ErrorKind::UnexpectedEof
                    | std::io::ErrorKind::TimedOut
            ),
            Error::Protocol(ProtocolError::ResetWithoutClosingHandshake)
            | Error::ConnectionClosed
            | Error::AlreadyClosed => true,
            Error::Http(response) if response.status().as_u16() == 403 => {
                let date = response.headers().get(header::DATE);
                correct_clock(
                    &CLOCK_OFFSET,
                    local_unix_seconds(),
                    date.and_then(|date| date.to_str().ok()),
                )
            }
            Error::Http(response) => {
                response.status().is_server_error() || response.status().as_u16() == 429
            }
            _ => false,
        };
        Self {
            message: format!("Edge TTS connection failed: {error}"),
            retryable,
        }
    }
}

async fn retry_synthesis<F, Fut>(mut run: F) -> Result<Vec<u8>, String>
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = Result<Vec<u8>, EdgeError>>,
{
    for attempt in 0..3 {
        match run().await {
            Ok(audio) => return Ok(audio),
            Err(error) if !error.retryable || attempt == 2 => return Err(error.message),
            Err(_) => tokio::time::sleep(std::time::Duration::from_millis(300 << attempt)).await,
        }
    }
    unreachable!()
}

/// Retry transient websocket resets with a fresh connection and request ID.
/// No audio is published or cached until a complete turn has arrived.
pub async fn synthesize(
    config: &SpeechConfig,
    text: &str,
    proxy: Option<&str>,
    ca: &str,
) -> Result<Vec<u8>, String> {
    retry_synthesis(|| synthesize_once(config, text, proxy, ca)).await
}

/// Synthesize `text` and return the encoded audio.
async fn synthesize_once(
    config: &SpeechConfig,
    text: &str,
    proxy: Option<&str>,
    ca: &str,
) -> Result<Vec<u8>, EdgeError> {
    let url = format!(
        "wss://{HOST}{WSS_PATH}?TrustedClientToken={TRUSTED_CLIENT_TOKEN}&ConnectionId={}&Sec-MS-GEC={}&Sec-MS-GEC-Version={SEC_MS_GEC_VERSION}",
        uuid::Uuid::new_v4().simple(),
        sec_ms_gec(),
    );

    let mut request = url
        .into_client_request()
        .map_err(|err| format!("Failed to build the Edge TTS request: {err}"))?;
    {
        let headers = request.headers_mut();
        headers.insert(header::PRAGMA, "no-cache".parse().unwrap());
        headers.insert(header::CACHE_CONTROL, "no-cache".parse().unwrap());
        headers.insert(header::USER_AGENT, USER_AGENT.parse().unwrap());
        headers.insert(header::ORIGIN, ORIGIN.parse().unwrap());
        headers.insert(
            header::COOKIE,
            format!(
                "muid={};",
                uuid::Uuid::new_v4().simple().to_string().to_uppercase()
            )
            .parse()
            .unwrap(),
        );
    }

    let transport = open_transport(proxy, ca).await?;
    let (mut socket, _) = tokio_tungstenite::client_async_tls_with_config(
        request,
        transport,
        None,
        Some(tls_connector(ca)?),
    )
    .await
    .map_err(|err| EdgeError::from_socket(err))?;

    socket
        .send(config_message(config))
        .await
        .map_err(|err| EdgeError::from_socket(err))?;
    socket
        .send(ssml_message(text, config))
        .await
        .map_err(|err| EdgeError::from_socket(err))?;

    let mut audio = Vec::new();
    // Binary frames only carry audio once the service has acknowledged the
    // turn; anything before that is protocol chatter with no payload.
    let mut streaming = false;
    let mut completed = false;

    while let Some(message) = socket.next().await {
        let message = message.map_err(|err| EdgeError::from_socket(err))?;

        match message {
            Message::Text(text) => {
                if text.contains("turn.start") || text.contains("Path:response") {
                    streaming = true;
                } else if text.contains("turn.end") {
                    completed = true;
                    break;
                }
            }
            Message::Binary(bytes) => {
                if !streaming || bytes.len() < 2 {
                    continue;
                }
                // Each frame is a big-endian header length, the header itself,
                // then the audio.
                let header_len = u16::from_be_bytes([bytes[0], bytes[1]]) as usize;
                let start = header_len + 2;
                if start <= bytes.len() {
                    audio.extend_from_slice(&bytes[start..]);
                }
            }
            Message::Close(_) => break,
            _ => {}
        }
    }

    let _ = socket.close(None).await;

    if !completed || audio.is_empty() {
        return Err(EdgeError {
            message: "Edge TTS ended before returning complete audio.".into(),
            retryable: true,
        });
    }

    Ok(audio)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn retries_a_reset_but_not_a_certificate_failure() {
        let mut calls = 0;
        let audio = retry_synthesis(|| {
            calls += 1;
            let attempt = calls;
            async move {
                if attempt < 3 {
                    Err(EdgeError {
                        message: "reset".into(),
                        retryable: true,
                    })
                } else {
                    Ok(vec![1, 2, 3])
                }
            }
        })
        .await
        .unwrap();
        assert_eq!(calls, 3);
        assert_eq!(audio, vec![1, 2, 3]);
        let mut calls = 0;
        let error = retry_synthesis(|| {
            calls += 1;
            async {
                Err(EdgeError {
                    message: "certificate".into(),
                    retryable: false,
                })
            }
        })
        .await
        .unwrap_err();
        assert_eq!(calls, 1);
        assert_eq!(error, "certificate");
    }

    #[tokio::test]
    #[ignore = "live Microsoft service; run explicitly with a proxy configured"]
    async fn live_edge_synthesizes_consecutive_words() {
        let _ = rustls::crypto::ring::default_provider().install_default();
        let proxy = crate::net::resolve_proxy(crate::net::ProxyMode::Auto, None);
        for word in ["dictionary", "connection", "apple"] {
            let audio = tokio::time::timeout(
                std::time::Duration::from_secs(20),
                synthesize(
                    &SpeechConfig::new("en-US-AndrewNeural"),
                    word,
                    proxy.as_deref(),
                    "",
                ),
            )
            .await
            .unwrap()
            .unwrap();
            assert!(audio.len() > 1000, "missing audio for {word}");
        }
    }

    #[test]
    fn parses_a_bare_host_and_port_as_http() {
        let url = url_parts("127.0.0.1:7890").unwrap();
        assert_eq!(url.scheme, "http");
        assert_eq!(url.authority, "127.0.0.1:7890");
        assert!(url.credentials.is_none());
    }

    #[test]
    fn parses_scheme_and_credentials() {
        let url = url_parts("socks5://alice:secret@proxy.local:1080").unwrap();
        assert_eq!(url.scheme, "socks5");
        assert_eq!(url.authority, "proxy.local:1080");
        assert_eq!(url.credentials.as_deref(), Some("alice:secret"));
    }

    #[test]
    fn a_password_containing_an_at_sign_keeps_the_last_separator() {
        let url = url_parts("http://user:p@ss@host:8000").unwrap();
        assert_eq!(url.authority, "host:8000");
        assert_eq!(url.credentials.as_deref(), Some("user:p@ss"));
    }

    #[test]
    fn rejects_an_address_without_a_port() {
        assert!(url_parts("http://127.0.0.1").is_err());
    }

    #[test]
    fn escapes_xml_significant_characters() {
        assert_eq!(escape_xml("a & b < c"), "a &amp; b &lt; c");
    }

    #[test]
    fn the_token_is_a_stable_v2_cs64_sha256_pair() {
        let token = sec_ms_gec();
        let (checksum, digest) = token.split_once('-').expect("v2 token has a checksum");
        assert_eq!(checksum.len(), 16);
        assert_eq!(digest.len(), 64);
        assert!(token.chars().all(|c| c.is_ascii_hexdigit() || c == '-'));
        // Snapped to a five minute window, so two calls agree.
        assert_eq!(token, sec_ms_gec());
    }

    #[test]
    fn a_refusal_corrects_a_wrong_clock_once() {
        let date = Some("Fri, 11 Dec 2026 13:10:23 GMT");
        let server = 1_796_994_623;
        let offset = AtomicI64::new(0);

        // An hour slow: adopt the server's time and try again.
        assert!(correct_clock(&offset, server - 3600, date));
        assert_eq!(offset.load(Ordering::Relaxed), 3600);
        // Refused again with the right time: the clock was not the reason.
        assert!(!correct_clock(&offset, server - 3600, date));
        // A clock that was right all along is no reason to retry either.
        assert!(!correct_clock(&AtomicI64::new(0), server - 5, date));
        assert!(!correct_clock(&offset, server, None));
        assert!(!correct_clock(&offset, server, Some("yesterday")));
    }

    #[tokio::test]
    #[ignore = "live Microsoft service; run explicitly with a proxy configured"]
    async fn live_edge_recovers_from_a_wrong_clock() {
        let _ = rustls::crypto::ring::default_provider().install_default();
        let proxy = crate::net::resolve_proxy(crate::net::ProxyMode::Auto, None);
        CLOCK_OFFSET.store(-86_400, Ordering::Relaxed);
        let config = SpeechConfig::new("en-US-AndrewNeural");
        let audio = synthesize(&config, "clock", proxy.as_deref(), "")
            .await
            .unwrap();
        assert!(audio.len() > 1000);
        assert!(CLOCK_OFFSET.load(Ordering::Relaxed).abs() < 3600);
    }
}
