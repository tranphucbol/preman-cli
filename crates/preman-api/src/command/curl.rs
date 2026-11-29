//! `command/curl.ts`: a built HTTP request as `curl` words.

use core_http_rs::port::request::BuiltHttpRequest;

use super::plan::{CommandCerts, CommandWords};

pub const CURL_COMMAND: &str = "curl";
const GET_METHOD: &str = "GET";
const METHOD_FLAG: &str = "-X";
const HEADER_FLAG: &str = "-H";
const FOLLOW_REDIRECTS_FLAG: &str = "-L";
const DATA_RAW_FLAG: &str = "--data-raw";
const DATA_BINARY_FLAG: &str = "--data-binary";
const FORM_FLAG: &str = "-F";
const CACERT_FLAG: &str = "--cacert";
const CERT_FLAG: &str = "--cert";
const KEY_FLAG: &str = "--key";
const INSECURE_FLAG: &str = "-k";
const FILE_PREFIX: &str = "@";
const HEADER_SEPARATOR: &str = ": ";
const FORM_SEPARATOR: &str = "=";
const MULTIPART_CONTENT_TYPE: &str = "multipart/form-data; boundary=";
const CONTENT_TYPE: &str = "content-type";

pub const MULTIPART_BOUNDARY_WARNING: &str =
    "curl generates its own multipart boundary, so the bytes will differ from preman's";

/// `CurlBody`: how the body goes on the command line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CurlBody {
    None,
    Raw(String),
    File(String),
    Form(Vec<CurlFormEntry>),
}

/// `CurlFormEntry`: `value` is the path when `file` is set.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CurlFormEntry {
    pub name: String,
    pub value: String,
    pub file: bool,
}

fn body_words(body: &CurlBody, words: &mut Vec<String>) {
    match body {
        CurlBody::None => {}
        CurlBody::Raw(text) => words.extend([DATA_RAW_FLAG.to_owned(), text.clone()]),
        CurlBody::File(path) => {
            words.extend([DATA_BINARY_FLAG.to_owned(), format!("{FILE_PREFIX}{path}")]);
        }
        CurlBody::Form(entries) => {
            for entry in entries {
                let prefix = if entry.file { FILE_PREFIX } else { "" };
                words.push(FORM_FLAG.to_owned());
                words.push(format!(
                    "{}{FORM_SEPARATOR}{prefix}{}",
                    entry.name, entry.value
                ));
            }
        }
    }
}

fn cert_words(certs: &CommandCerts, words: &mut Vec<String>) {
    for (flag, path) in [
        (CACERT_FLAG, &certs.extra_ca_certs),
        (CERT_FLAG, &certs.client_cert),
        (KEY_FLAG, &certs.client_key),
    ] {
        if let Some(path) = path {
            words.extend([flag.to_owned(), path.clone()]);
        }
    }
    if certs.insecure {
        words.push(INSECURE_FLAG.to_owned());
    }
}

/// `renderCurl`.
pub fn render_curl(
    built: &BuiltHttpRequest,
    body: &CurlBody,
    certs: &CommandCerts,
) -> CommandWords {
    let mut warnings = Vec::new();
    let mut words = vec![CURL_COMMAND.to_owned()];
    if built.method != GET_METHOD {
        words.extend([METHOD_FLAG.to_owned(), built.method.clone()]);
    }
    let multipart = matches!(body, CurlBody::Form(_));
    for header in &built.headers {
        // curl picks its own boundary, so preman's generated header would name one that is not
        // in the body curl assembles: a request that fails for a reason the command does not show.
        if multipart
            && header.key.to_lowercase() == CONTENT_TYPE
            && header.value.starts_with(MULTIPART_CONTENT_TYPE)
        {
            continue;
        }
        words.push(HEADER_FLAG.to_owned());
        words.push(format!("{}{HEADER_SEPARATOR}{}", header.key, header.value));
    }
    words.push(FOLLOW_REDIRECTS_FLAG.to_owned());
    body_words(body, &mut words);
    if multipart {
        warnings.push(MULTIPART_BOUNDARY_WARNING.to_owned());
    }
    cert_words(certs, &mut words);
    words.push(built.url.to_string());
    CommandWords {
        words,
        unexpressed: Vec::new(),
        warnings,
    }
}
