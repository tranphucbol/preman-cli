//! `http/query.ts`, and the `URLSearchParams` operations the http code calls on a URL.

use core_scripts_rs::live::form_urlencode;
use url::Url;

use super::headers::KeyValue;

/// `url.searchParams` as a list: WHATWG form-urlencoded parsing.
pub fn search_params(url: &Url) -> Vec<(String, String)> {
    url.query_pairs()
        .map(|(k, v)| (k.into_owned(), v.into_owned()))
        .collect()
}

/// The URL's query after a `URLSearchParams` update: the whole list serialized again, and no
/// `?` at all once it is empty.
pub fn set_search_params(url: &mut Url, pairs: &[(String, String)]) {
    if pairs.is_empty() {
        url.set_query(None);
    } else {
        url.set_query(Some(&form_urlencode(
            pairs.iter().map(|(k, v)| (k.as_str(), v.as_str())),
        )));
    }
}

/// `url.searchParams.set(key, value)`: the first match takes the value, the rest go.
pub fn set_search_param(url: &mut Url, key: &str, value: &str) {
    let mut pairs = search_params(url);
    match pairs.iter().position(|(k, _)| k == key) {
        Some(first) => {
            pairs[first].1 = value.to_string();
            let mut index = 0;
            pairs.retain(|(k, _)| {
                let keep = index <= first || k != key;
                index += 1;
                keep
            });
        }
        None => pairs.push((key.to_string(), value.to_string())),
    }
    set_search_params(url, &pairs);
}

/// `mergeQuery`: appends the params the URL does not already carry and returns the keys it
/// skipped. Disabled rows are not filtered here, as in the TypeScript.
pub fn merge_query(url: &mut Url, params: &[KeyValue]) -> Vec<String> {
    let mut skipped = Vec::new();
    let mut pairs = search_params(url);
    let mut appended = false;
    for param in params {
        if pairs.iter().any(|(k, _)| *k == param.key) {
            skipped.push(param.key.clone());
            continue;
        }
        pairs.push((param.key.clone(), param.value.clone()));
        appended = true;
    }
    if appended {
        set_search_params(url, &pairs);
    }
    skipped
}
