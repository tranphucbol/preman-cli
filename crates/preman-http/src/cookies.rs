//! `http/cookies.ts`: the in-memory cookie jar shared by one run.

use indexmap::IndexMap;
use url::Url;

use super::date::date_parse;

/// `Cookie`.
#[derive(Debug, Clone, PartialEq)]
pub struct Cookie {
    pub name: String,
    pub value: String,
    /// Host the cookie applies to, lower-cased and without a leading dot.
    pub domain: String,
    pub path: String,
    /// Absolute epoch ms, or `None` for a session cookie.
    pub expires_at: Option<f64>,
    /// True when no `Domain` attribute was sent: the cookie is for that exact host.
    pub host_only: bool,
    pub http_only: bool,
    pub secure: bool,
}

const KEY_SEPARATOR: char = '\u{0}';
const ROOT_PATH: &str = "/";
const DELETED_MAX_AGE: f64 = 0.0;
const MS_PER_SECOND: f64 = 1000.0;

/// `Date.now()`.
pub fn now_ms() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0.0, |d| d.as_millis() as f64)
}

/// RFC 6265 §5.1.4: the "directory" of the request path.
fn default_path(pathname: &str) -> String {
    if !pathname.starts_with(ROOT_PATH) {
        return ROOT_PATH.into();
    }
    match pathname.rfind(ROOT_PATH) {
        Some(0) | None => ROOT_PATH.into(),
        Some(last) => pathname[..last].to_string(),
    }
}

/// RFC 6265 §5.1.3.
fn domain_matches(host: &str, cookie: &Cookie) -> bool {
    host == cookie.domain || (!cookie.host_only && host.ends_with(&format!(".{}", cookie.domain)))
}

/// RFC 6265 §5.1.4.
fn path_matches(pathname: &str, cookie_path: &str) -> bool {
    pathname == cookie_path
        || (pathname.starts_with(cookie_path)
            && (cookie_path.ends_with(ROOT_PATH)
                || pathname[cookie_path.len()..].starts_with(ROOT_PATH)))
}

/// `Number.parseInt(value, 10)`, `None` for NaN.
fn parse_int(value: &str) -> Option<f64> {
    let text = super::headers::js_trim(value);
    let (sign, rest) = match text.as_bytes().first() {
        Some(b'-') => (-1.0, &text[1..]),
        Some(b'+') => (1.0, &text[1..]),
        _ => (1.0, text),
    };
    let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
    if digits == 0 {
        return None;
    }
    rest[..digits].parse::<f64>().ok().map(|n| sign * n)
}

struct ParsedSetCookie {
    cookie: Cookie,
    /// True when the server asked us to delete it (`Max-Age<=0` or a past `Expires`).
    expired: bool,
}

fn parse_set_cookie(header: &str, url: &Url, now: f64) -> Option<ParsedSetCookie> {
    let mut parts = header.split(';');
    let pair = parts.next().unwrap_or("");
    let eq = pair.find('=').filter(|&eq| eq > 0)?;
    let name = super::headers::js_trim(&pair[..eq]);
    if name.is_empty() {
        return None;
    }
    let mut cookie = Cookie {
        name: name.to_string(),
        value: super::headers::js_trim(&pair[eq + 1..]).to_string(),
        domain: url.host_str().unwrap_or("").to_lowercase(),
        path: default_path(url.path()),
        expires_at: None,
        host_only: true,
        http_only: false,
        secure: false,
    };

    let mut max_age = None;
    for attribute in parts {
        let (key, value) = match attribute.find('=') {
            Some(sep) => (
                &attribute[..sep],
                super::headers::js_trim(&attribute[sep + 1..]),
            ),
            None => (attribute, ""),
        };
        match super::headers::js_trim(key).to_lowercase().as_str() {
            "domain" if !value.is_empty() => {
                cookie.domain = value.strip_prefix('.').unwrap_or(value).to_lowercase();
                cookie.host_only = false;
            }
            "path" if value.starts_with(ROOT_PATH) => cookie.path = value.to_string(),
            "max-age" => {
                if let Some(parsed) = parse_int(value).filter(|n| n.is_finite()) {
                    max_age = Some(parsed);
                }
            }
            "expires" => {
                if let Some(parsed) = date_parse(value) {
                    cookie.expires_at = Some(parsed);
                }
            }
            "httponly" => cookie.http_only = true,
            "secure" => cookie.secure = true,
            _ => {}
        }
    }

    // Max-Age wins over Expires (RFC 6265 §5.2.2).
    if let Some(max_age) = max_age {
        cookie.expires_at = Some(now + max_age * MS_PER_SECOND);
    }
    let expired = max_age.is_some_and(|m| m <= DELETED_MAX_AGE)
        || cookie.expires_at.is_some_and(|at| at <= now);
    Some(ParsedSetCookie { cookie, expired })
}

/// `CookieJar`. `Secure` and `SameSite` are recorded but not enforced, and `HttpOnly`
/// cookies stay visible to scripts.
#[derive(Debug, Clone, Default)]
pub struct CookieJar {
    cookies: IndexMap<String, (Cookie, u64)>,
    sequence: u64,
}

impl CookieJar {
    pub fn new() -> Self {
        Self::default()
    }

    fn key_of(cookie: &Cookie) -> String {
        format!(
            "{}{KEY_SEPARATOR}{}{KEY_SEPARATOR}{}",
            cookie.name, cookie.domain, cookie.path
        )
    }

    /// `storeFrom`: every `Set-Cookie` of one response, in order.
    pub fn store_from(&mut self, url: &Url, set_cookie_headers: &[String]) {
        self.store_from_at(url, set_cookie_headers, now_ms());
    }

    pub fn store_from_at(&mut self, url: &Url, set_cookie_headers: &[String], now: f64) {
        for header in set_cookie_headers {
            let Some(parsed) = parse_set_cookie(header, url, now) else {
                continue;
            };
            let key = Self::key_of(&parsed.cookie);
            if parsed.expired {
                // The deletion only removes the (name, domain, path) it names.
                self.cookies.shift_remove(&key);
                continue;
            }
            self.cookies.insert(key, (parsed.cookie, self.sequence));
            self.sequence += 1;
        }
    }

    /// The `Cookie` header value for `url`, or `None` when nothing matches.
    pub fn header_for(&self, url: &Url) -> Option<String> {
        let host = url.host_str().unwrap_or("").to_lowercase();
        let matches: Vec<String> = self
            .sorted(now_ms())
            .into_iter()
            .filter(|c| domain_matches(&host, c) && path_matches(url.path(), &c.path))
            .map(|c| format!("{}={}", c.name, c.value))
            .collect();
        (!matches.is_empty()).then(|| matches.join("; "))
    }

    /// A cookie's value by name, ignoring the URL: the longest path wins.
    pub fn get(&self, name: &str) -> Option<String> {
        self.sorted(now_ms())
            .into_iter()
            .find(|c| c.name == name)
            .map(|c| c.value.clone())
    }

    pub fn has(&self, name: &str) -> bool {
        self.get(name).is_some()
    }

    /// `toObject`: the highest-precedence cookie of each name is written last.
    pub fn to_object(&self) -> IndexMap<String, String> {
        let mut out = IndexMap::new();
        for cookie in self.sorted(now_ms()).into_iter().rev() {
            out.insert(cookie.name.clone(), cookie.value.clone());
        }
        super::headers::js_order(out)
    }

    pub fn all(&self) -> Vec<Cookie> {
        self.sorted(now_ms()).into_iter().cloned().collect()
    }

    /// The live cookies, RFC 6265 §5.4: longer paths first, then insertion order.
    fn sorted(&self, now: f64) -> Vec<&Cookie> {
        let mut live: Vec<&(Cookie, u64)> = self
            .cookies
            .values()
            .filter(|(c, _)| c.expires_at.is_none_or(|at| at > now))
            .collect();
        let width = |c: &Cookie| c.path.encode_utf16().count();
        live.sort_by(|(a, sa), (b, sb)| width(b).cmp(&width(a)).then(sa.cmp(sb)));
        live.into_iter().map(|(c, _)| c).collect()
    }
}
