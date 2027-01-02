use std::collections::HashMap;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use futures::future::BoxFuture;
use reqwest::header::{HeaderMap, HeaderName, HeaderValue, COOKIE};
use reqwest::{Method, RequestBuilder, Response};
use tokio::sync::Mutex;
use url::Url;

use crate::error::{Error, Result};

pub const DEFAULT_USER_AGENT: &str = concat!("BM-Osprey/", env!("CARGO_PKG_VERSION"));

/// Looks up the cookies a browser would send to an address, empty for none.
pub type CookieLookup = Arc<dyn Fn(Url) -> BoxFuture<'static, String> + Send + Sync>;

/// Headers that prove who somebody is. They only ever go to the site they
/// were given to, see [`Client`].
pub fn is_secret(name: &str) -> bool {
    ["cookie", "authorization", "proxy-authorization"]
        .iter()
        .any(|s| name.eq_ignore_ascii_case(s))
}

/// Extra request settings, mostly for sites that check the Referer,
/// cookies or the user agent before serving media.
#[derive(Clone, Default)]
pub struct RequestOptions {
    pub headers: Vec<(String, String)>,
    pub user_agent: Option<String>,
    /// Route, DNS and identity. Applies to every request built from
    /// these options, including filter list updates and link bypassing.
    pub privacy: crate::privacy::Privacy,
    /// In Tor mode, the circuit to use. Different values get different
    /// Tor circuits (Tor isolates streams by SOCKS login).
    pub circuit: Option<String>,
    /// The address the cookies and login in `headers` are for. Without it
    /// that is the first address asked for.
    pub secrets_for: Option<String>,
    /// Finds the cookies for every other address.
    pub cookies: Option<CookieLookup>,
}

impl std::fmt::Debug for RequestOptions {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Names only: a cookie must not end up in a log.
        let headers: Vec<&str> = self.headers.iter().map(|(k, _)| k.as_str()).collect();
        f.debug_struct("RequestOptions")
            .field("headers", &headers)
            .field("user_agent", &self.user_agent)
            .field("privacy", &self.privacy)
            .finish_non_exhaustive()
    }
}

impl RequestOptions {
    /// Adds a header written as `Name: value`.
    pub fn push_header_line(&mut self, line: &str) -> Result<()> {
        let (k, v) = parse_header_line(line).ok_or_else(|| {
            Error::Unsupported(format!("header must look like 'Name: value', got '{line}'"))
        })?;
        self.headers.push((k, v));
        Ok(())
    }
}

pub fn parse_header_line(line: &str) -> Option<(String, String)> {
    let (k, v) = line.split_once(':')?;
    let k = k.trim();
    if k.is_empty() {
        return None;
    }
    Some((k.to_string(), v.trim().to_string()))
}

/// The client every request goes through.
///
/// A playlist can name pieces, keys and sound on any server, and one client
/// fetches them all. So cookies and logins are not fixed on the client, as
/// its other headers are: each request gets the ones that belong to the
/// site it goes to, or none. When a site redirects somewhere else, reqwest
/// takes them off by itself.
#[derive(Clone)]
pub struct Client {
    http: reqwest::Client,
    secrets: Option<Arc<Secrets>>,
}

struct Secrets {
    headers: Vec<(HeaderName, HeaderValue)>,
    home: OnceLock<Url>,
    lookup: Option<CookieLookup>,
    /// Cookies found so far, by folder: a stream's pieces share one.
    found: Mutex<HashMap<String, Option<HeaderValue>>>,
}

/// Folders remembered per client. A stream uses a handful.
const MAX_FOUND: usize = 200;

impl Secrets {
    async fn for_url(&self, url: &Url) -> Vec<(HeaderName, HeaderValue)> {
        let home = self.home.get_or_init(|| url.clone());
        // A cookie given to https is not sent over plain http.
        let safe = url.scheme() == home.scheme() || url.scheme() == "https";
        let (host, home_host) = (url.host_str(), home.host_str());
        let at_home = host.is_some() && host == home_host && safe;
        let mut out = if at_home {
            self.headers.clone()
        } else {
            Vec::new()
        };
        if out.iter().any(|(k, _)| k == COOKIE) {
            return out;
        }
        let Some(lookup) = &self.lookup else {
            if at_home {
                return out;
            }
            // Typed by hand, without saying which hosts a cookie is for. A
            // host below its own is the one guess worth making: that is
            // where sites often keep their media.
            let below = safe
                && match (host, home_host) {
                    (Some(h), Some(own)) => {
                        own.contains('.')
                            && home.domain().is_some()
                            && h.strip_suffix(own).is_some_and(|rest| rest.ends_with('.'))
                    }
                    _ => false,
                };
            let cookies = self.headers.iter().filter(|(k, _)| below && k == COOKIE);
            return cookies.cloned().collect();
        };
        let mut folder = url.clone();
        folder.set_query(None);
        folder.set_fragment(None);
        if let Ok(mut parts) = folder.path_segments_mut() {
            parts.pop();
        }
        let mut found = self.found.lock().await;
        if found.len() >= MAX_FOUND {
            found.clear();
        }
        let cookie = match found.get(folder.as_str()) {
            Some(known) => known.clone(),
            None => {
                let text = lookup(url.clone()).await;
                let value = HeaderValue::from_str(&text).ok().filter(|v| !v.is_empty());
                found.insert(folder.to_string(), value.clone());
                value
            }
        };
        out.extend(cookie.map(|v| (COOKIE, v)));
        out
    }
}

impl From<reqwest::Client> for Client {
    fn from(http: reqwest::Client) -> Self {
        Self {
            http,
            secrets: None,
        }
    }
}

impl Client {
    pub async fn get(&self, url: impl AsRef<str>) -> RequestBuilder {
        self.request(Method::GET, url).await
    }

    pub async fn request(&self, method: Method, url: impl AsRef<str>) -> RequestBuilder {
        let mut req = self.http.request(method, url.as_ref());
        if let (Some(secrets), Ok(url)) = (&self.secrets, Url::parse(url.as_ref())) {
            for (name, value) in secrets.for_url(&url).await {
                req = req.header(name, value);
            }
        }
        req
    }
}

pub fn build_client(opts: &RequestOptions) -> Result<Client> {
    with_secrets(builder(opts)?, opts)
}

/// A client that reports redirects instead of following them. The link
/// bypasser uses it to record every hop.
pub fn build_client_no_redirect(opts: &RequestOptions) -> Result<Client> {
    let b = builder(opts)?.redirect(reqwest::redirect::Policy::none());
    with_secrets(b, opts)
}

fn header_pair(name: &str, value: &str) -> Result<(HeaderName, HeaderValue)> {
    let n = HeaderName::from_bytes(name.as_bytes())
        .map_err(|e| Error::Unsupported(format!("bad header name '{name}': {e}")))?;
    let v = HeaderValue::from_str(value)
        .map_err(|e| Error::Unsupported(format!("bad header value for '{name}': {e}")))?;
    Ok((n, v))
}

fn with_secrets(b: reqwest::ClientBuilder, opts: &RequestOptions) -> Result<Client> {
    let mut headers = Vec::new();
    for (k, v) in opts.headers.iter().filter(|(k, _)| is_secret(k)) {
        let (name, mut value) = header_pair(k, v)?;
        value.set_sensitive(true);
        headers.retain(|(n, _)| *n != name);
        headers.push((name, value));
    }
    let home = OnceLock::new();
    if let Some(u) = opts.secrets_for.as_deref().and_then(|u| Url::parse(u).ok()) {
        let _ = home.set(u);
    }
    let some = !headers.is_empty() || opts.cookies.is_some();
    Ok(Client {
        http: b.build()?,
        secrets: some.then(|| {
            Arc::new(Secrets {
                headers,
                home,
                lookup: opts.cookies.clone(),
                found: Mutex::default(),
            })
        }),
    })
}

fn builder(opts: &RequestOptions) -> Result<reqwest::ClientBuilder> {
    let mut headers = HeaderMap::new();
    for (k, v) in opts.headers.iter().filter(|(k, _)| !is_secret(k)) {
        let (name, value) = header_pair(k, v)?;
        headers.insert(name, value);
    }
    let privacy = &opts.privacy;
    let ua = match (&opts.user_agent, privacy.generic_identity) {
        (Some(ua), _) => ua.clone(),
        (None, true) => crate::privacy::GENERIC_USER_AGENT.to_string(),
        (None, false) => DEFAULT_USER_AGENT.to_string(),
    };
    if privacy.generic_identity {
        let defaults = [
            (
                "accept",
                "text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8",
            ),
            ("accept-language", crate::privacy::GENERIC_ACCEPT_LANGUAGE),
        ];
        for (k, v) in defaults {
            if !headers.contains_key(k) {
                headers.insert(HeaderName::from_static(k), HeaderValue::from_static(v));
            }
        }
    }

    // Tor and proxies are slower to connect. Give them more time.
    let connect_timeout = if privacy.route == crate::privacy::Route::Direct {
        15
    } else {
        45
    };

    let mut b = reqwest::Client::builder()
        .default_headers(headers)
        .user_agent(ua)
        .connect_timeout(Duration::from_secs(connect_timeout))
        .read_timeout(Duration::from_secs(90));

    // Setting a proxy also switches off any system proxy, so the chosen
    // route is the only route. An unreachable proxy makes requests fail.
    // They never fall back to a direct connection.
    if let Some(mut proxy) = privacy.proxy_url()? {
        // A circuit name goes in as the SOCKS login, unless the proxy
        // already has a login of its own.
        if let Some(c) = &opts.circuit {
            let has_login = proxy
                .split("://")
                .nth(1)
                .is_some_and(|rest| rest.contains('@'));
            if proxy.starts_with("socks5h://") && !has_login {
                proxy = proxy.replacen("socks5h://", &format!("socks5h://{c}:osprey@"), 1);
            }
        }
        b = b.proxy(reqwest::Proxy::all(&proxy)?);
    } else if privacy.dns != crate::privacy::DnsMode::System {
        let resolver = privacy.resolver().ok_or_else(|| {
            Error::Unsupported("could not start the encrypted DNS resolver".into())
        })?;
        b = b.dns_resolver(resolver);
    }
    Ok(b)
}

/// A small set of HTTP clients used together for one download. Normally
/// one. In Tor mode with several circuits, each client uses its own Tor
/// circuit, so parallel connections do not share one slow path.
#[derive(Clone)]
pub struct Clients(Arc<Vec<Client>>);

impl Clients {
    /// The client for connection or segment number `i`.
    pub fn pick(&self, i: usize) -> &Client {
        &self.0[i % self.0.len()]
    }
    pub fn first(&self) -> &Client {
        &self.0[0]
    }
    pub fn len(&self) -> usize {
        self.0.len()
    }
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl From<&Client> for Clients {
    fn from(c: &Client) -> Self {
        Self(Arc::new(vec![c.clone()]))
    }
}

impl From<Client> for Clients {
    fn from(c: Client) -> Self {
        Self(Arc::new(vec![c]))
    }
}

impl From<&Clients> for Clients {
    fn from(c: &Clients) -> Self {
        c.clone()
    }
}

/// Builds the clients for one download. Several when `privacy.circuits`
/// is above 1 and the route is Tor, or a SOCKS proxy that leads to Tor
/// (like the browser's gateway in Tor mode). Callers only set circuits
/// for Tor, since an ordinary proxy may refuse unknown logins.
pub fn build_clients(opts: &RequestOptions) -> Result<Clients> {
    let socks = match &opts.privacy.route {
        crate::privacy::Route::Tor(_) => true,
        crate::privacy::Route::Proxy(p) => {
            crate::privacy::normalise_proxy(p).is_ok_and(|p| p.starts_with("socks5h://"))
        }
        crate::privacy::Route::Direct => false,
    };
    let n = if socks {
        opts.privacy.circuits.clamp(1, 8) as usize
    } else {
        1
    };
    if n == 1 {
        return Ok(build_client(opts)?.into());
    }
    // A fresh tag per download, so separate downloads cannot be linked by circuit.
    let tag = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos() % 1_000_000_007)
        .unwrap_or(0);
    let mut v = Vec::with_capacity(n);
    for i in 0..n {
        let mut o = opts.clone();
        o.circuit = Some(format!("osprey-{tag}-{i}"));
        v.push(build_client(&o)?);
    }
    Ok(Clients(Arc::new(v)))
}

/// Where a partial answer starts and how big the whole file is, from its
/// `Content-Range: bytes START-END/SIZE`.
pub(crate) fn content_range(resp: &Response) -> Option<(u64, Option<u64>)> {
    let value = resp.headers().get(reqwest::header::CONTENT_RANGE)?;
    let rest = value.to_str().ok()?.trim().strip_prefix("bytes")?.trim();
    let (span, size) = rest.split_once('/')?;
    let start = span.split('-').next()?.trim().parse().ok()?;
    Some((start, size.trim().parse().ok()))
}

/// The most a playlist, a page, a script or a filter list may weigh. A
/// long one is a few megabytes.
const MAX_TEXT: usize = 32 * 1024 * 1024;

/// Reads an answer as text, in the encoding it says it has. One that is too
/// big for a text, or never ends, must not fill the memory.
pub(crate) async fn text(mut resp: Response) -> Result<String> {
    let mut body = Vec::new();
    while let Some(chunk) = resp.chunk().await? {
        body.extend_from_slice(&chunk);
        if body.len() > MAX_TEXT {
            return Err(Error::Parse(format!(
                "{} sent more than {} MB where a text was expected",
                resp.url(),
                MAX_TEXT >> 20
            )));
        }
    }
    let named = resp.headers().get(reqwest::header::CONTENT_TYPE);
    Ok(decode(&body, named.and_then(|v| v.to_str().ok())))
}

/// Text in the encoding its content type names, or else the page itself
/// does near its start, as older pages do. Everything else is UTF-8.
fn decode(body: &[u8], content_type: Option<&str>) -> String {
    use encoding_rs::{Encoding, UTF_16BE, UTF_16LE, UTF_8};
    let named = |text: &str| {
        let at = text.to_ascii_lowercase().find("charset")? + "charset".len();
        let name = text.get(at..)?.trim_start().strip_prefix('=')?;
        let name = name.trim_start_matches([' ', '"', '\'']);
        let end = name.find(|c: char| !c.is_ascii_alphanumeric() && !"-_.:".contains(c));
        Encoding::for_label(&name.as_bytes()[..end.unwrap_or(name.len())])
    };
    let start = String::from_utf8_lossy(&body[..body.len().min(1024)]);
    let encoding = content_type.and_then(named).or_else(|| {
        // It could be read, so it is not UTF-16 whatever it says.
        named(&start).filter(|e| *e != UTF_16LE && *e != UTF_16BE)
    });
    encoding.unwrap_or(UTF_8).decode(body).0.into_owned()
}

/// Turns a non 2xx response into a readable error.
pub fn ensure_success(resp: Response) -> Result<Response> {
    let status = resp.status();
    if status.is_success() {
        Ok(resp)
    } else {
        Err(Error::Status {
            status: status.as_u16(),
            url: resp.url().to_string(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pages_are_read_in_the_encoding_they_name() {
        let hello = b"\xcf\xf0\xe8\xe2\xe5\xf2";
        let russian = "\u{41f}\u{440}\u{438}\u{432}\u{435}\u{442}";
        let header = Some("text/html; Charset=\"windows-1251\"");
        assert_eq!(decode(hello, header), russian);
        let page = [b"<meta charset='windows-1251'><p>".as_slice(), hello].concat();
        assert!(decode(&page, Some("text/html")).ends_with(russian));
        // The server's word counts more than the page's.
        let page = "<meta charset=latin1>\u{d15}".as_bytes();
        assert!(decode(page, Some("text/html; charset=utf-8")).ends_with('\u{d15}'));
        for odd in [
            "charset",
            "charset=",
            "charset=no-such",
            "<meta charset=utf-16>",
        ] {
            assert_eq!(decode(odd.as_bytes(), Some("text/html")), odd);
        }
        let list = "#EXTM3U\n\u{d15}";
        assert_eq!(decode(list.as_bytes(), None), list);
    }
}
