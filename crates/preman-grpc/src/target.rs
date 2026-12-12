//! `grpc/target.ts`: where a call goes, and whether it goes over TLS.

use preman_errors::PremanError;
use preman_http::headers::js_trim;
use preman_workspace::path;
use preman_yaml::Value as Yaml;
use preman_yaml::parse::{Mode, parse};

const DEFAULT_GRPC_PORT: f64 = 9090.0;
const LOCAL_CONFIG_REL: &str = "config/application-local.yml";
const TLS_HOST_SUFFIXES: [&str; 1] = [".zalopay.vn"];
const TLS_SCHEMES: [&str; 2] = ["grpcs", "https"];
const TLS_PORT: &str = "443";
const NO_PORT_DETAIL: &str = "pass an explicit host:port via --url";

/// `GrpcTarget`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GrpcTarget {
    /// `host:port` authority the call dials.
    pub authority: String,
    pub tls: bool,
    /// Human-readable provenance, printed before the call.
    pub source: String,
}

/// `ParsedAuthority`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedAuthority {
    pub authority: String,
    pub host: String,
    pub port: Option<String>,
    pub scheme: Option<String>,
}

/// `ResolveTargetOptions`.
#[derive(Debug, Clone, Default)]
pub struct ResolveTargetOptions {
    /// Already-interpolated `url` from the request; may be empty.
    pub url: String,
    pub workspace_root: String,
    /// `--url`, highest precedence.
    pub override_url: Option<String>,
    /// `--tls` / `--plaintext`; `None` means "use the heuristic".
    pub tls_override: Option<bool>,
    pub default_port: Option<f64>,
}

/// The `<scheme>://` prefix `/^([a-z][a-z0-9+.-]*):\/\//i` matches, as its length and scheme.
fn scheme_prefix(text: &str) -> Option<(usize, String)> {
    let bytes = text.as_bytes();
    if !bytes.first()?.is_ascii_alphabetic() {
        return None;
    }
    let end = bytes
        .iter()
        .position(|b| !(b.is_ascii_alphanumeric() || b"+.-".contains(b)))?;
    text[end..]
        .starts_with("://")
        .then(|| (end + 3, text[..end].to_ascii_lowercase()))
}

/// `parseAuthority`: strip any URL scheme and trailing path, leaving a bare gRPC authority.
pub fn parse_authority(raw: &str) -> ParsedAuthority {
    let mut rest = js_trim(raw);
    let mut scheme = None;
    if let Some((length, name)) = scheme_prefix(rest) {
        scheme = Some(name);
        rest = &rest[length..];
    }
    let rest = rest.split(['/', '?', '#']).next().unwrap_or_default();

    let (host, port) = match rest.starts_with('[').then(|| rest.find(']')).flatten() {
        Some(bracket) => {
            let tail = &rest[bracket + 1..];
            (&rest[..=bracket], tail.strip_prefix(':'))
        }
        None => match rest.rfind(':') {
            Some(colon) => (&rest[..colon], Some(&rest[colon + 1..])),
            None => (rest, None),
        },
    };
    ParsedAuthority {
        authority: rest.to_owned(),
        host: host.to_owned(),
        port: port.map(str::to_owned),
        scheme,
    }
}

/// `shouldUseTls`: on for `:443`, for known TLS-terminated hosts, or a `grpcs`/`https` scheme.
pub fn should_use_tls(host: &str, port: Option<&str>, scheme: Option<&str>) -> bool {
    if scheme.is_some_and(|s| TLS_SCHEMES.contains(&s)) || port == Some(TLS_PORT) {
        return true;
    }
    let lower = host.to_lowercase();
    TLS_HOST_SUFFIXES
        .iter()
        .any(|suffix| lower.ends_with(suffix))
}

/// `Number.parseInt(text, 10)`.
fn parse_int(text: &str) -> f64 {
    let text = text.trim_start_matches(preman_protobuf::jsval::is_js_space);
    let (sign, digits) = match text.strip_prefix('-') {
        Some(rest) => (-1.0, rest),
        None => (1.0, text.strip_prefix('+').unwrap_or(text)),
    };
    let end = digits
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(digits.len());
    if end == 0 {
        return f64::NAN;
    }
    digits[..end].parse::<f64>().map_or(f64::NAN, |n| sign * n)
}

/// `readLocalGrpcPort`: `grpc.port` out of `config/application-local.yml`, if present.
pub fn read_local_grpc_port(workspace_root: &str) -> Option<f64> {
    let config = path::join(&[workspace_root, LOCAL_CONFIG_REL]);
    let text = std::fs::read_to_string(config).ok()?;
    let doc = parse(&text, Mode::Strict).ok()?;
    let port = match doc.get("grpc") {
        Some(grpc @ Yaml::Map(_)) => grpc.get("port"),
        _ => None,
    };
    let parsed = match port {
        Some(Yaml::Num(n)) => *n,
        Some(Yaml::Str(s)) => parse_int(s),
        _ => f64::NAN,
    };
    (parsed.is_finite() && parsed.fract() == 0.0 && parsed > 0.0).then_some(parsed)
}

/// A `grpcs://` or `https://` url without a port means TLS's own port, as it does for a browser.
/// Only the scheme pins it: a bare host stays an error, so preman never guesses a port.
fn default_tls_port(mut parsed: ParsedAuthority) -> ParsedAuthority {
    let pinned = parsed
        .scheme
        .as_deref()
        .is_some_and(|s| TLS_SCHEMES.contains(&s));
    if pinned && !parsed.host.is_empty() && parsed.port.as_deref().is_none_or(str::is_empty) {
        parsed.authority = format!("{}:{TLS_PORT}", parsed.host);
        parsed.port = Some(TLS_PORT.to_owned());
    }
    parsed
}

fn apply_tls(
    parsed: ParsedAuthority,
    source: &str,
    tls_override: Option<bool>,
) -> Result<GrpcTarget, PremanError> {
    if parsed.authority.is_empty() {
        return Err(PremanError::new(format!(
            "could not determine a gRPC target from {source}"
        )));
    }
    let parsed = default_tls_port(parsed);
    if parsed.port.as_deref().is_none_or(str::is_empty) {
        return Err(PremanError::new(format!(
            "gRPC target \"{}\" from {source} has no port",
            parsed.authority
        ))
        .with_details([NO_PORT_DETAIL.to_owned()]));
    }
    let tls = tls_override.unwrap_or_else(|| {
        should_use_tls(
            &parsed.host,
            parsed.port.as_deref(),
            parsed.scheme.as_deref(),
        )
    });
    Ok(GrpcTarget {
        authority: parsed.authority,
        tls,
        source: source.to_owned(),
    })
}

/// `resolveTarget`: `--url` > the request's own `url` > `grpc.port` from
/// `config/application-local.yml` on localhost.
pub fn resolve_target(options: &ResolveTargetOptions) -> Result<GrpcTarget, PremanError> {
    if let Some(url) = options
        .override_url
        .as_deref()
        .filter(|o| !js_trim(o).is_empty())
    {
        return apply_tls(parse_authority(url), "--url", options.tls_override);
    }
    if !js_trim(&options.url).is_empty() {
        return apply_tls(
            parse_authority(&options.url),
            "request url",
            options.tls_override,
        );
    }
    let configured = read_local_grpc_port(&options.workspace_root);
    let port = configured
        .or(options.default_port)
        .unwrap_or(DEFAULT_GRPC_PORT);
    let source = match configured {
        Some(_) => format!("{LOCAL_CONFIG_REL} grpc.port"),
        None => "default port".to_owned(),
    };
    let authority = format!("localhost:{}", preman_yaml::value::number_to_string(port));
    apply_tls(parse_authority(&authority), &source, options.tls_override)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn resolve(url: &str, tls_override: Option<bool>) -> Result<GrpcTarget, PremanError> {
        resolve_target(&ResolveTargetOptions {
            url: url.to_owned(),
            tls_override,
            ..ResolveTargetOptions::default()
        })
    }

    #[test]
    fn given_tls_scheme_without_port_when_resolved_then_dials_443_over_tls() {
        for url in [
            "grpcs://api.example.com",
            "https://api.example.com/x",
            "grpcs://api.example.com:",
        ] {
            let target = resolve(url, None).expect(url);
            assert_eq!(target.authority, "api.example.com:443", "{url}");
            assert!(target.tls, "{url}");
        }
        assert_eq!(
            resolve("grpcs://[::1]", None).unwrap().authority,
            "[::1]:443"
        );
    }

    #[test]
    fn given_tls_scheme_with_port_when_resolved_then_port_is_kept() {
        let target = resolve("grpcs://api.example.com:8443", None).unwrap();
        assert_eq!(target.authority, "api.example.com:8443");
        assert!(target.tls);
    }

    #[test]
    fn given_no_tls_scheme_without_port_when_resolved_then_no_port_error() {
        let known_tls_host = format!("api{}", TLS_HOST_SUFFIXES[0]);
        for url in ["api.example.com", "grpc://api.example.com", &known_tls_host] {
            assert!(resolve(url, None).is_err(), "{url}");
            assert!(resolve(url, Some(true)).is_err(), "{url}");
        }
    }

    #[test]
    fn given_tls_scheme_without_port_and_plaintext_when_resolved_then_plaintext_on_443() {
        let target = resolve("grpcs://api.example.com", Some(false)).unwrap();
        assert_eq!(target.authority, "api.example.com:443");
        assert!(!target.tls);
    }
}
