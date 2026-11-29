//! Reading and writing a request's or a group's `auth:` block. Port of
//! `packages/desktop/src/renderer/model/auth.ts`.
//!
//! `AuthScheme::ALL` copies core's `SUPPORTED_AUTH_TYPES` and `inherited_auth` copies core's
//! `resolveAuth` walk, because the renderer may not import core; the tests check the first copy
//! against core's source.

#![allow(dead_code, reason = "the panes that read it land in the same round")]

use protocol::{CatalogNode, CatalogNodeKind, FieldEdit, PathStep};
use serde_json::{Map, Value};

use crate::model::format::js_trim;
use crate::model::request::{Pair, PairShape, declares, edit, read_pairs, read_pairs_at, read_text, steps};

const AUTH_PATH: &[&str] = &["auth"];
const TYPE_PATH: &[&str] = &["auth", "type"];
const CREDENTIALS_PATH: &[&str] = &["auth", "credentials"];
const KEY_KEY: &str = "key";
const VALUE_KEY: &str = "value";
const IN_KEY: &str = "in";
/// The field the authored headers live under, and the name core sends auth under.
const HEADERS_FIELD: &str = "headers";
const AUTH_HEADER: &str = "Authorization";

/// The auth types the engine can render, in the order the picker offers them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AuthScheme {
    Noauth,
    Bearer,
    Basic,
    Apikey,
}

impl AuthScheme {
    /// Core's `SUPPORTED_AUTH_TYPES`; widening that means widening this and `fields`.
    pub const ALL: [Self; 4] = [Self::Noauth, Self::Bearer, Self::Basic, Self::Apikey];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Noauth => "noauth",
            Self::Bearer => "bearer",
            Self::Basic => "basic",
            Self::Apikey => "apikey",
        }
    }

    /// The scheme an already lowercased `type` names, if core supports it.
    pub fn parse(declared: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|scheme| scheme.as_str() == declared)
    }

    /// Postman's own labels, so muscle memory lands on the right option.
    pub fn label(self) -> &'static str {
        match self {
            Self::Noauth => "No Auth",
            Self::Bearer => "Bearer Token",
            Self::Basic => "Basic Auth",
            Self::Apikey => "API Key",
        }
    }

    /// The credential keys the scheme reads, in the order the form shows them.
    pub fn fields(self) -> &'static [CredentialField] {
        match self {
            Self::Noauth => &[],
            Self::Bearer => BEARER_FIELDS,
            Self::Basic => BASIC_FIELDS,
            Self::Apikey => API_KEY_FIELDS,
        }
    }
}

/// `apikey`'s two targets. Core reads anything that is not `query` as a header.
pub const API_KEY_IN_HEADER: &str = "header";
pub const API_KEY_IN_QUERY: &str = "query";

/// What the picker offers. `Inherit` is the absence of the `auth:` key, not an empty one: an
/// empty block sends the request unauthenticated, a missing one walks the ancestors.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum AuthChoice {
    Inherit,
    Scheme(AuthScheme),
    /// A `type` core will refuse. Never a target; offered only because the file says it.
    Unsupported(String),
}

pub const INHERIT_LABEL: &str = "Inherit from parent";
/// The picker's sentinel for `Inherit`. Not a scheme, so it cannot collide with one.
pub const INHERIT_VALUE: &str = "inherit";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CredentialChoice {
    pub value: &'static str,
    pub label: &'static str,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CredentialField {
    /// The credential key core reads.
    pub key: &'static str,
    pub label: &'static str,
    /// Non-empty when the field is a fixed choice rather than free text.
    pub choices: &'static [CredentialChoice],
    /// What core does with this field, when that is not obvious from its name.
    pub hint: Option<&'static str>,
}

const BEARER_FIELDS: &[CredentialField] = &[CredentialField {
    key: "token",
    label: "Token",
    choices: &[],
    hint: Some("An empty token sends the request unauthenticated."),
}];

const BASIC_FIELDS: &[CredentialField] = &[
    CredentialField {
        key: "username",
        label: "Username",
        choices: &[],
        hint: None,
    },
    CredentialField {
        key: "password",
        label: "Password",
        choices: &[],
        hint: None,
    },
];

const API_KEY_FIELDS: &[CredentialField] = &[
    CredentialField {
        key: KEY_KEY,
        label: "Key",
        choices: &[],
        hint: Some("Also the header name, when this goes in a header."),
    },
    CredentialField {
        key: VALUE_KEY,
        label: "Value",
        choices: &[],
        hint: None,
    },
    CredentialField {
        key: IN_KEY,
        label: "Add to",
        choices: &[
            CredentialChoice {
                value: API_KEY_IN_HEADER,
                label: "Header",
            },
            CredentialChoice {
                value: API_KEY_IN_QUERY,
                label: "Query params",
            },
        ],
        hint: None,
    },
];

#[derive(Debug, Clone, PartialEq)]
pub struct AuthBlock {
    pub choice: AuthChoice,
    /// The `type` exactly as authored, so rendering a value cannot rewrite it.
    pub r#type: String,
    pub shape: PairShape,
    /// The credentials the current scheme names, in scheme order; an absent one is empty.
    pub named: Vec<Pair>,
    /// Every other credential the block carries. Shown, never filtered, never dropped.
    pub extra: Vec<Pair>,
}

fn normalised(declared: &str) -> String {
    js_trim(declared).to_lowercase()
}

fn choice_for(data: &Value) -> AuthChoice {
    if !declares(data, AUTH_PATH) {
        return AuthChoice::Inherit;
    }
    let declared = normalised(&read_text(data, TYPE_PATH));
    // An empty type is `noauth` because that is what core makes of it.
    if declared.is_empty() {
        return AuthChoice::Scheme(AuthScheme::Noauth);
    }
    AuthScheme::parse(&declared).map_or_else(
        || AuthChoice::Unsupported(read_text(data, TYPE_PATH)),
        AuthChoice::Scheme,
    )
}

pub fn read_auth(data: &Value) -> AuthBlock {
    let choice = choice_for(data);
    let list = read_pairs_at(data, CREDENTIALS_PATH);
    let fields = match &choice {
        AuthChoice::Scheme(scheme) => scheme.fields(),
        _ => &[],
    };
    let named = fields
        .iter()
        .map(|field| {
            list.pairs
                .iter()
                .find(|pair| pair.key == field.key)
                .cloned()
                .unwrap_or_else(|| Pair {
                    key: field.key.to_owned(),
                    value: String::new(),
                    disabled: false,
                    at: PathStep::from(field.key),
                    source: None,
                })
        })
        .collect();
    let extra = list
        .pairs
        .iter()
        .filter(|pair| !fields.iter().any(|field| field.key == pair.key))
        .cloned()
        .collect();
    AuthBlock {
        choice,
        r#type: read_text(data, TYPE_PATH),
        shape: list.shape,
        named,
        extra,
    }
}

/// One named credential's value, or `""` when the block does not carry it.
pub fn credential_value<'a>(block: &'a AuthBlock, key: &str) -> &'a str {
    block
        .named
        .iter()
        .find(|pair| pair.key == key)
        .map_or("", |pair| pair.value.as_str())
}

/// Whether choosing `Inherit` would lose anything; the pane confirms only when it would.
pub fn has_credentials(block: &AuthBlock) -> bool {
    block
        .named
        .iter()
        .chain(&block.extra)
        .any(|pair| !pair.value.is_empty())
}

/// Change what the block is. `Inherit` deletes the whole block (the caller confirms first); a
/// scheme change writes only `type`, so a mis-click cannot lose a token. Re-selecting an
/// unsupported type writes nothing, so looking at a tab never marks it dirty.
pub fn edit_auth_choice(next: &AuthChoice) -> Vec<FieldEdit> {
    match next {
        AuthChoice::Inherit => vec![edit(steps(AUTH_PATH), None)],
        AuthChoice::Scheme(scheme) => vec![edit(steps(TYPE_PATH), Some(Value::from(scheme.as_str())))],
        AuthChoice::Unsupported(_) => Vec::new(),
    }
}

/// Carry an array entry's unmodelled keys through a rewrite; only `key` and `value` are ours.
fn as_credential(pair: &Pair) -> Value {
    let mut carried: Map<String, Value> = pair
        .source
        .iter()
        .flatten()
        .filter(|(name, _)| *name != KEY_KEY && *name != VALUE_KEY)
        .map(|(name, value)| (name.clone(), value.clone()))
        .collect();
    carried.insert(KEY_KEY.to_owned(), Value::from(pair.key.as_str()));
    carried.insert(VALUE_KEY.to_owned(), Value::from(pair.value.as_str()));
    Value::Object(carried)
}

fn index_of(pair: &Pair) -> Option<usize> {
    match pair.at {
        PathStep::Index(index) => Some(index),
        PathStep::Key(_) => None,
    }
}

/// The block's array entries in file order, as the rewrite of an array-shaped block lays them out.
fn array_entries(block: &AuthBlock, keep: impl Fn(&Pair) -> bool) -> Vec<&Pair> {
    let mut entries: Vec<&Pair> = block
        .extra
        .iter()
        .chain(block.named.iter().filter(|pair| index_of(pair).is_some()))
        .filter(|pair| keep(pair))
        .collect();
    entries.sort_by_key(|pair| index_of(pair));
    entries
}

fn credential_path(rest: &[PathStep]) -> Vec<PathStep> {
    steps(CREDENTIALS_PATH)
        .into_iter()
        .chain(rest.iter().cloned())
        .collect()
}

/// Set one credential in whichever shape the block already has. A block the file lacks is
/// created as a map (one line, clean diff); an array is rewritten as an array, because a
/// map-shaped edit against array credentials would discard every other credential.
pub fn edit_credential(block: &AuthBlock, key: &str, value: &str) -> Vec<FieldEdit> {
    match block.shape {
        PairShape::Map => return vec![edit(credential_path(&[PathStep::from(key)]), Some(Value::from(value)))],
        PairShape::Absent => {
            let mut created = Map::new();
            created.insert(key.to_owned(), Value::from(value));
            return vec![edit(steps(CREDENTIALS_PATH), Some(Value::Object(created)))];
        }
        PairShape::Array => {}
    }
    let existing = block
        .named
        .iter()
        .chain(&block.extra)
        .find(|pair| pair.key == key)
        .and_then(index_of);
    if let Some(index) = existing {
        return vec![edit(
            credential_path(&[PathStep::Index(index), PathStep::from(VALUE_KEY)]),
            Some(Value::from(value)),
        )];
    }
    let mut entries: Vec<Value> = array_entries(block, |_| true).into_iter().map(as_credential).collect();
    let mut added = Map::new();
    added.insert(KEY_KEY.to_owned(), Value::from(key));
    added.insert(VALUE_KEY.to_owned(), Value::from(value));
    entries.push(Value::Object(added));
    vec![edit(steps(CREDENTIALS_PATH), Some(Value::Array(entries)))]
}

pub fn edit_credential_removed(block: &AuthBlock, pair: &Pair) -> Vec<FieldEdit> {
    match block.shape {
        PairShape::Map => vec![edit(credential_path(&[PathStep::from(pair.key.as_str())]), None)],
        PairShape::Absent => Vec::new(),
        PairShape::Array => {
            let entries = array_entries(block, |candidate| candidate.at != pair.at)
                .into_iter()
                .map(as_credential)
                .collect();
            vec![edit(steps(CREDENTIALS_PATH), Some(Value::Array(entries)))]
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuthOrigin {
    pub node_id: String,
    pub name: String,
    pub kind: CatalogNodeKind,
    /// The declared type, lowercased, as `CatalogNode::auth` carries it.
    pub r#type: String,
    /// `"{kind} {name}"`, the string core's `originOf` produces for the same node.
    pub label: String,
}

fn kind_name(kind: CatalogNodeKind) -> &'static str {
    match kind {
        CatalogNodeKind::Collection => "collection",
        CatalogNodeKind::Folder => "folder",
        CatalogNodeKind::Request => "request",
    }
}

/// The nearest ancestor that declares an `auth:` block, read off the catalog the sidebar holds.
/// `ancestors` runs root first; the walk is nearest-first, as `resolveAuth` walks.
pub fn inherited_auth(ancestors: &[CatalogNode]) -> Option<AuthOrigin> {
    ancestors.iter().rev().find_map(|node| {
        node.auth.as_ref().map(|declared| AuthOrigin {
            node_id: node.id.clone(),
            name: node.name.clone(),
            kind: node.kind,
            r#type: declared.clone(),
            label: format!("{} {}", kind_name(node.kind), node.name),
        })
    })
}

/// How a resolved scheme is read out loud, wherever one is shown rather than chosen.
pub fn scheme_label(declared: &str) -> String {
    AuthScheme::parse(&normalised(declared)).map_or_else(|| declared.to_owned(), |scheme| scheme.label().to_owned())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuthOverride {
    /// The header the auth block will send, spelt the way core spells it.
    pub name: String,
    /// The authored values it replaces, in authored order. Never empty.
    pub displaced: Vec<String>,
    /// The scheme doing the replacing, lowercased.
    pub r#type: String,
    /// The ancestor the block came from, or `None` when the document declares its own.
    pub origin: Option<AuthOrigin>,
}

/// The authored header this document's auth block is about to replace, as `applyAuth` will. `None`
/// when there is nothing to warn about, including an `apikey` bound for the query, and an inherited
/// `apikey` whose header name the catalog does not carry (ADR 049).
pub fn auth_override(data: &Value, ancestors: &[CatalogNode]) -> Option<AuthOverride> {
    let block = read_auth(data);
    let origin = match block.choice {
        AuthChoice::Inherit => Some(inherited_auth(ancestors)?),
        _ => None,
    };
    let declared = origin
        .as_ref()
        .map_or_else(|| normalised(&block.r#type), |origin| origin.r#type.clone());
    let scheme = AuthScheme::parse(&declared).filter(|scheme| *scheme != AuthScheme::Noauth)?;
    let name = auth_header_name(scheme, origin.is_none().then_some(&block))?;

    let wanted = name.to_lowercase();
    let displaced: Vec<String> = read_pairs(data, HEADERS_FIELD)
        .pairs
        .into_iter()
        .filter(|pair| !pair.disabled && js_trim(&pair.key).to_lowercase() == wanted)
        .map(|pair| pair.value)
        .collect();
    if displaced.is_empty() {
        return None;
    }
    Some(AuthOverride {
        name,
        displaced,
        r#type: declared,
        origin,
    })
}

/// Which header a scheme lands in, or `None` when it lands in none this pane can name. `block` is
/// `None` for an inherited one, whose credentials are not on hand.
fn auth_header_name(scheme: AuthScheme, block: Option<&AuthBlock>) -> Option<String> {
    if scheme != AuthScheme::Apikey {
        return Some(AUTH_HEADER.to_owned());
    }
    let block = block?;
    // An absent `in` is a header, matching what core makes of anything that is not `query`.
    if normalised(credential_value(block, IN_KEY)) == API_KEY_IN_QUERY {
        return None;
    }
    let key = js_trim(credential_value(block, KEY_KEY));
    (!key.is_empty()).then(|| key.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::request::project;
    use serde_json::json;

    /// Core's source, so the scheme list is checked against the original rather than a third copy.
    const CORE_CREDENTIALS: &str = include_str!("../../../../../packages/core/src/auth/credentials.ts");
    const CORE_DECLARATION: &str = "export const SUPPORTED_AUTH_TYPES = [";

    fn auth_of(data: &Value) -> Option<&Value> {
        data.get("auth")
    }

    fn credentials_of(data: &Value) -> Option<&Value> {
        auth_of(data).and_then(|auth| auth.get("credentials"))
    }

    fn node(id: &str, kind: CatalogNodeKind, name: &str, auth: Option<&str>) -> CatalogNode {
        CatalogNode {
            id: id.to_owned(),
            kind,
            name: name.to_owned(),
            file: "/x".to_owned(),
            parent_id: None,
            depth: 0,
            order: 0.0,
            protocol: None,
            label: None,
            auth: auth.map(str::to_owned),
        }
    }

    fn keys(pairs: &[Pair]) -> Vec<&str> {
        pairs.iter().map(|pair| pair.key.as_str()).collect()
    }

    fn bearer() -> Value {
        json!({ "type": "bearer", "credentials": { "token": "tok-1" } })
    }

    #[test]
    fn given_the_renderer_scheme_list_when_compared_to_core_then_they_are_identical() {
        let start = CORE_CREDENTIALS.find(CORE_DECLARATION).expect("core declares the list") + CORE_DECLARATION.len();
        let end = start + CORE_CREDENTIALS[start..].find(']').expect("the list closes");
        let core: Vec<&str> = CORE_CREDENTIALS[start..end]
            .split(',')
            .map(|entry| entry.trim().trim_matches('"'))
            .filter(|entry| !entry.is_empty())
            .collect();
        let mine: Vec<&str> = AuthScheme::ALL.iter().map(|scheme| scheme.as_str()).collect();
        assert_eq!(mine, core);
    }

    #[test]
    fn given_no_auth_key_when_read_then_the_choice_is_inherit() {
        assert_eq!(
            read_auth(&json!({ "$kind": "http-request" })).choice,
            AuthChoice::Inherit
        );
    }

    #[test]
    fn given_an_empty_type_when_read_then_the_choice_is_noauth() {
        assert_eq!(
            read_auth(&json!({ "auth": { "type": "" } })).choice,
            AuthChoice::Scheme(AuthScheme::Noauth)
        );
    }

    #[test]
    fn given_no_type_but_a_block_when_read_then_the_choice_is_noauth_rather_than_inherit() {
        let block = read_auth(&json!({ "auth": { "credentials": { "token": "t" } } }));
        assert_eq!(block.choice, AuthChoice::Scheme(AuthScheme::Noauth));
    }

    #[test]
    fn given_an_uppercase_bearer_when_read_then_the_scheme_is_bearer() {
        assert_eq!(
            read_auth(&json!({ "auth": { "type": " Bearer " } })).choice,
            AuthChoice::Scheme(AuthScheme::Bearer)
        );
    }

    #[test]
    fn given_an_oauth2_type_when_read_then_the_choice_is_unsupported_and_keeps_the_authored_string() {
        assert_eq!(
            read_auth(&json!({ "auth": { "type": "OAuth2" } })).choice,
            AuthChoice::Unsupported("OAuth2".to_owned())
        );
    }

    #[test]
    fn given_map_shaped_credentials_when_read_then_the_named_fields_carry_their_values() {
        let block = read_auth(&json!({ "auth": { "type": "bearer", "credentials": { "token": "{{jwt}}" } } }));
        assert_eq!(block.shape, PairShape::Map);
        assert_eq!(credential_value(&block, "token"), "{{jwt}}");
        assert!(block.extra.is_empty());
    }

    #[test]
    fn given_array_shaped_credentials_when_read_then_the_named_fields_carry_their_values() {
        let block = read_auth(&json!({
            "auth": { "type": "bearer", "credentials": [{ "key": "token", "value": "{{jwt}}" }] }
        }));
        assert_eq!(block.shape, PairShape::Array);
        assert_eq!(credential_value(&block, "token"), "{{jwt}}");
    }

    #[test]
    fn given_a_basic_block_when_read_then_both_named_fields_are_present_even_when_the_file_has_neither() {
        let block = read_auth(&json!({ "auth": { "type": "basic" } }));
        assert_eq!(keys(&block.named), ["username", "password"]);
        assert_eq!(credential_value(&block, "username"), "");
    }

    #[test]
    fn given_apikey_with_no_in_when_read_then_the_field_reads_as_empty_and_the_form_defaults_it() {
        let block =
            read_auth(&json!({ "auth": { "type": "apikey", "credentials": { "key": "X-Api-Key", "value": "v" } } }));
        assert_eq!(keys(&block.named), ["key", "value", "in"]);
        assert_eq!(credential_value(&block, "in"), "");
    }

    #[test]
    fn given_an_oauth2_block_when_read_then_its_credentials_are_extra_and_not_dropped() {
        let block = read_auth(&json!({ "auth": { "type": "oauth2", "credentials": { "accessToken": "abc" } } }));
        assert_eq!(keys(&block.extra), ["accessToken"]);
    }

    #[test]
    fn given_a_bearer_block_with_an_unread_key_when_read_then_it_is_extra_rather_than_hidden() {
        let block =
            read_auth(&json!({ "auth": { "type": "bearer", "credentials": { "token": "t", "accessToken": "a" } } }));
        assert_eq!(keys(&block.extra), ["accessToken"]);
    }

    #[test]
    fn given_a_block_with_only_a_type_when_asked_then_there_is_nothing_to_lose() {
        assert!(!has_credentials(&read_auth(&json!({ "auth": { "type": "bearer" } }))));
    }

    #[test]
    fn given_a_block_with_a_token_when_asked_then_there_is_something_to_lose() {
        assert!(has_credentials(&read_auth(
            &json!({ "auth": { "type": "bearer", "credentials": { "token": "t" } } })
        )));
    }

    #[test]
    fn given_inherit_when_chosen_then_the_whole_block_is_deleted() {
        let data = json!({ "auth": { "type": "bearer", "credentials": { "token": "t" } } });
        let next = project(&data, &edit_auth_choice(&AuthChoice::Inherit));
        assert_eq!(auth_of(&next), None);
    }

    #[test]
    fn given_a_bearer_block_when_the_scheme_becomes_basic_then_the_token_is_still_in_the_file() {
        let data = json!({ "auth": { "type": "bearer", "credentials": { "token": "t" } } });
        let next = project(&data, &edit_auth_choice(&AuthChoice::Scheme(AuthScheme::Basic)));
        assert_eq!(auth_of(&next).and_then(|auth| auth.get("type")), Some(&json!("basic")));
        assert_eq!(credentials_of(&next), Some(&json!({ "token": "t" })));
        assert_eq!(keys(&read_auth(&next).extra), ["token"]);
    }

    #[test]
    fn given_the_unsupported_type_already_in_the_file_when_re_selected_then_nothing_is_written() {
        assert_eq!(
            edit_auth_choice(&AuthChoice::Unsupported("oauth2".to_owned())),
            Vec::new()
        );
    }

    #[test]
    fn given_map_shaped_credentials_when_one_is_edited_then_the_block_is_still_a_map() {
        let data = json!({ "auth": { "type": "bearer", "credentials": { "token": "old", "scope": "read" } } });
        let next = project(&data, &edit_credential(&read_auth(&data), "token", "new"));
        assert_eq!(credentials_of(&next), Some(&json!({ "token": "new", "scope": "read" })));
    }

    #[test]
    fn given_array_shaped_credentials_when_one_is_edited_then_the_others_survive() {
        let data = json!({
            "auth": {
                "type": "apikey",
                "credentials": [
                    { "key": "key", "value": "X-Api-Key" },
                    { "key": "value", "value": "old" },
                    { "key": "in", "value": "header" }
                ]
            }
        });
        let next = project(&data, &edit_credential(&read_auth(&data), "value", "new"));
        assert_eq!(
            credentials_of(&next),
            Some(&json!([
                { "key": "key", "value": "X-Api-Key" },
                { "key": "value", "value": "new" },
                { "key": "in", "value": "header" }
            ]))
        );
    }

    #[test]
    fn given_array_shaped_credentials_when_a_new_key_is_added_then_the_block_is_still_an_array() {
        let data = json!({ "auth": { "type": "basic", "credentials": [{ "key": "username", "value": "u" }] } });
        let next = project(&data, &edit_credential(&read_auth(&data), "password", "p"));
        assert_eq!(
            credentials_of(&next),
            Some(&json!([{ "key": "username", "value": "u" }, { "key": "password", "value": "p" }]))
        );
    }

    #[test]
    fn given_an_array_entry_with_extra_keys_when_another_is_added_then_the_extra_keys_survive() {
        let data = json!({
            "auth": { "type": "basic", "credentials": [{ "key": "username", "value": "u", "type": "string" }] }
        });
        let next = project(&data, &edit_credential(&read_auth(&data), "password", "p"));
        assert_eq!(
            credentials_of(&next),
            Some(&json!([
                { "type": "string", "key": "username", "value": "u" },
                { "key": "password", "value": "p" }
            ]))
        );
    }

    #[test]
    fn given_no_credentials_block_when_one_is_written_then_it_is_a_map() {
        let data = json!({ "auth": { "type": "bearer" } });
        let next = project(&data, &edit_credential(&read_auth(&data), "token", "{{jwt}}"));
        assert_eq!(credentials_of(&next), Some(&json!({ "token": "{{jwt}}" })));
    }

    #[test]
    fn given_map_shaped_credentials_when_one_is_removed_then_only_that_key_goes() {
        let data = json!({ "auth": { "type": "bearer", "credentials": { "token": "t", "scope": "read" } } });
        let block = read_auth(&data);
        let next = project(&data, &edit_credential_removed(&block, &block.extra[0]));
        assert_eq!(credentials_of(&next), Some(&json!({ "token": "t" })));
    }

    #[test]
    fn given_array_shaped_credentials_when_one_is_removed_then_the_rest_are_still_an_array() {
        let data = json!({
            "auth": {
                "type": "bearer",
                "credentials": [{ "key": "token", "value": "t" }, { "key": "scope", "value": "read" }]
            }
        });
        let block = read_auth(&data);
        let next = project(&data, &edit_credential_removed(&block, &block.extra[0]));
        assert_eq!(credentials_of(&next), Some(&json!([{ "key": "token", "value": "t" }])));
    }

    #[test]
    fn given_a_supported_type_when_labelled_then_it_reads_as_postman_names_it() {
        assert_eq!(scheme_label("BEARER"), "Bearer Token");
    }

    #[test]
    fn given_an_unsupported_type_when_labelled_then_the_authored_string_is_shown_as_is() {
        assert_eq!(scheme_label("oauth2"), "oauth2");
    }

    #[test]
    fn given_a_chain_with_a_collection_auth_when_resolved_then_the_origin_is_the_collection() {
        let origin = inherited_auth(&[node("c", CatalogNodeKind::Collection, "payment", Some("bearer"))]);
        assert_eq!(
            origin,
            Some(AuthOrigin {
                node_id: "c".to_owned(),
                name: "payment".to_owned(),
                kind: CatalogNodeKind::Collection,
                r#type: "bearer".to_owned(),
                label: "collection payment".to_owned(),
            })
        );
    }

    #[test]
    fn given_a_chain_where_a_folder_overrides_the_collection_when_resolved_then_the_origin_is_the_folder() {
        let origin = inherited_auth(&[
            node("c", CatalogNodeKind::Collection, "payment", Some("bearer")),
            node("f", CatalogNodeKind::Folder, "admin", Some("apikey")),
        ])
        .expect("an origin");
        assert_eq!(origin.label, "folder admin");
        assert_eq!(origin.r#type, "apikey");
    }

    #[test]
    fn given_a_folder_with_no_block_between_two_that_have_one_when_resolved_then_the_nearest_declaration_wins() {
        let origin = inherited_auth(&[
            node("c", CatalogNodeKind::Collection, "payment", Some("bearer")),
            node("f", CatalogNodeKind::Folder, "admin", None),
        ]);
        assert_eq!(origin.map(|origin| origin.node_id).as_deref(), Some("c"));
    }

    #[test]
    fn given_a_chain_with_no_auth_when_resolved_then_there_is_no_origin() {
        assert_eq!(
            inherited_auth(&[node("c", CatalogNodeKind::Collection, "payment", None)]),
            None
        );
    }

    #[test]
    fn given_no_authored_header_when_asked_then_nothing_is_overridden() {
        let data = json!({ "auth": bearer(), "headers": [{ "key": "Accept", "value": "*/*" }] });
        assert_eq!(auth_override(&data, &[]), None);
    }

    #[test]
    fn given_an_authorization_header_and_a_bearer_block_when_asked_then_the_header_is_named() {
        let data = json!({ "auth": bearer(), "headers": [{ "key": "Authorization", "value": "Bearer mine" }] });
        assert_eq!(
            auth_override(&data, &[]),
            Some(AuthOverride {
                name: "Authorization".to_owned(),
                displaced: vec!["Bearer mine".to_owned()],
                r#type: "bearer".to_owned(),
                origin: None,
            })
        );
    }

    #[test]
    fn given_a_lowercase_authored_name_when_asked_then_it_still_matches() {
        let data = json!({ "auth": bearer(), "headers": [{ "key": "authorization", "value": "Bearer mine" }] });
        assert_eq!(
            auth_override(&data, &[]).map(|found| found.displaced),
            Some(vec!["Bearer mine".to_owned()])
        );
    }

    #[test]
    fn given_two_authored_matches_when_asked_then_both_are_listed_in_authored_order() {
        let data = json!({
            "auth": bearer(),
            "headers": [{ "key": "Authorization", "value": "one" }, { "key": "Authorization", "value": "two" }]
        });
        assert_eq!(
            auth_override(&data, &[]).map(|found| found.displaced),
            Some(vec!["one".to_owned(), "two".to_owned()])
        );
    }

    #[test]
    fn given_a_disabled_authored_header_when_asked_then_nothing_is_overridden() {
        let data = json!({
            "auth": bearer(),
            "headers": [{ "key": "Authorization", "value": "Bearer mine", "disabled": true }]
        });
        assert_eq!(auth_override(&data, &[]), None);
    }

    #[test]
    fn given_noauth_when_asked_then_nothing_is_overridden() {
        let data =
            json!({ "auth": { "type": "noauth" }, "headers": [{ "key": "Authorization", "value": "Bearer mine" }] });
        assert_eq!(auth_override(&data, &[]), None);
    }

    #[test]
    fn given_an_unsupported_type_when_asked_then_nothing_is_overridden() {
        let data =
            json!({ "auth": { "type": "oauth2" }, "headers": [{ "key": "Authorization", "value": "Bearer mine" }] });
        assert_eq!(auth_override(&data, &[]), None);
    }

    #[test]
    fn given_an_apikey_header_when_asked_then_its_own_key_is_named() {
        let data = json!({
            "auth": { "type": "apikey", "credentials": { "key": "X-Api-Key", "value": "k" } },
            "headers": [{ "key": "x-api-key", "value": "mine" }]
        });
        assert_eq!(
            auth_override(&data, &[]),
            Some(AuthOverride {
                name: "X-Api-Key".to_owned(),
                displaced: vec!["mine".to_owned()],
                r#type: "apikey".to_owned(),
                origin: None,
            })
        );
    }

    #[test]
    fn given_an_apikey_in_query_when_asked_then_the_headers_pane_says_nothing() {
        let data = json!({
            "auth": { "type": "apikey", "credentials": { "key": "token", "value": "k", "in": "query" } },
            "headers": [{ "key": "token", "value": "mine" }]
        });
        assert_eq!(auth_override(&data, &[]), None);
    }

    #[test]
    fn given_an_inherited_bearer_when_asked_then_the_origin_is_named() {
        let ancestors = [node("c", CatalogNodeKind::Collection, "payment", Some("bearer"))];
        let data = json!({ "headers": [{ "key": "Authorization", "value": "Bearer mine" }] });
        let found = auth_override(&data, &ancestors).expect("an override");
        assert_eq!(found.r#type, "bearer");
        assert_eq!(
            found.origin.map(|origin| origin.label).as_deref(),
            Some("collection payment")
        );
    }

    #[test]
    fn given_an_inherited_apikey_when_asked_then_nothing_is_claimed() {
        let ancestors = [node("x", CatalogNodeKind::Folder, "x", Some("apikey"))];
        let data = json!({ "headers": [{ "key": "X-Api-Key", "value": "mine" }] });
        assert_eq!(auth_override(&data, &ancestors), None);
    }

    #[test]
    fn given_no_parent_declares_auth_when_asked_then_nothing_is_overridden() {
        let data = json!({ "headers": [{ "key": "Authorization", "value": "Bearer mine" }] });
        assert_eq!(
            auth_override(&data, &[node("x", CatalogNodeKind::Folder, "x", None)]),
            None
        );
    }
}
