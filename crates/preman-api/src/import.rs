//! Port of `api/import.ts`: a pasted `curl` or `grpcurl` command, planned as the request file it
//! would become, then written.
//!
//! The plan is a value, validated against the schema the runner reads with, so a preview and a
//! dry run show exactly what [`apply_import_plan`] writes. The parsers are `preman-import`.

use preman_errors::PremanError;
use preman_import::curl::{ParsedBody, ParsedCurl, name_for_url, parse_curl};
use preman_import::grpcurl::{IMPORT_PATH_FLAG, ParsedGrpcurl, name_for_method, parse_grpcurl};
use preman_import::plan::DroppedFlag;
use preman_import::shell::split_words;
use preman_postman::convert::{GRPC_KEY_ORDER, HTTP_KEY_ORDER, shape};
use preman_workspace::links::shared_proto_root;
use preman_workspace::path;
use preman_workspace::paths::{REQUEST_SUFFIX, request_path_for};
use preman_workspace::schemas::{GRPC_REQUEST, HTTP_REQUEST};
use preman_workspace::text::{exists, trim};
use preman_yaml::Value;
use preman_yaml::check::{Schema, safe_parse};
use preman_yaml::edit_in::{Step, set_in};
use preman_yaml::emit::stringify;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

pub use crate::command::format::CommandFormat;
use crate::fs::usage;
use crate::mutate::{RequestKind, write_request_file};
use crate::specs::{PlanOptions, SpecPlan, apply_spec_plan, plan_specs_in};

const KIND_KEY: &str = "$kind";
const NAME_KEY: &str = "name";
const PATH_SEPARATOR: char = '/';
const EXE_SUFFIX: &str = ".exe";
const ROOT_PATH: &str = "<root>";
const BODY_CONTENT_KEY: &str = "content";
const LEGACY_FORM_KEYS: [&str; 2] = ["urlencoded", "formdata"];
/// The only `schema.source` preman reads; the other one addresses Postman's servers (ADR 033).
const FILE_SOURCE: &str = "file";
const SCHEMA_KEY: &str = "schema";
const LOCATION_KEY: &str = "location";
/// `schema.location` is committed, so it is posix.
const LOCATION_SEPARATOR: &str = "/";
/// Shell words that end one command and begin another.
const COMMAND_SEPARATORS: [&str; 5] = [";", "&&", "||", "|", "&"];
const NOTHING_TO_IMPORT: &str = "there is nothing to import";
const PASTE_ADVICE: &str = "paste a curl or grpcurl command";

pub(crate) fn kind_tag<S: Serializer>(kind: &RequestKind, s: S) -> Result<S::Ok, S::Error> {
    s.serialize_str(kind.tag())
}

/// The window sends a plan back to be applied, so the tag reads back as the kind it was written from.
fn kind_from_tag<'de, D: Deserializer<'de>>(d: D) -> Result<RequestKind, D::Error> {
    let tag = String::deserialize(d)?;
    [RequestKind::Http, RequestKind::Grpc]
        .into_iter()
        .find(|kind| kind.tag() == tag)
        .ok_or_else(|| serde::de::Error::custom(format!("unknown request kind \"{tag}\"")))
}

/// `ImportPlan`: everything importing a paste would do, without doing any of it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ImportPlan {
    pub format: CommandFormat,
    #[serde(serialize_with = "kind_tag", deserialize_with = "kind_from_tag")]
    pub kind: RequestKind,
    /// The proposed request name; the front ends let it be overridden.
    pub name: String,
    /// The request as the runner's schema reads it.
    pub request: serde_json::Value,
    /// The exact YAML [`apply_import_plan`] writes, less the `order` the destination decides.
    pub contents: String,
    pub dropped: Vec<DroppedFlag>,
    /// Advice to read before importing; never a reason to refuse.
    pub warnings: Vec<String>,
    /// The `.proto` declarations a `grpcurl -proto` also needs; `None` for everything else.
    pub specs: Option<SpecPlan>,
}

/// `PlanImportArgs`.
#[derive(Clone, Debug, Default)]
pub struct PlanImportArgs {
    /// The workspace, for the `.proto` declarations a `grpcurl -proto` would also need.
    pub root: String,
    pub text: String,
    /// Overrides the sniff; `None` reads the format off the first word.
    pub format: Option<CommandFormat>,
    /// The destination, when chosen already; used only to propose a free name.
    pub parent_dir: Option<String>,
}

/// `planImport`, reading the shared proto root from the environment.
pub fn plan_import(args: &PlanImportArgs) -> Result<ImportPlan, PremanError> {
    plan_import_in(args, &shared_proto_root())
}

/// `planImport` against an explicit shared proto root.
pub fn plan_import_in(args: &PlanImportArgs, shared_root: &str) -> Result<ImportPlan, PremanError> {
    if trim(&args.text).is_empty() {
        return Err(usage(NOTHING_TO_IMPORT, [PASTE_ADVICE]));
    }
    let mut warnings = Vec::new();
    let words = command_in(&split_words(&args.text)?, &mut warnings)?;
    if sniff_format(&words, args.format)? == CommandFormat::Grpcurl {
        return plan_grpcurl(args, &words, warnings, shared_root);
    }

    let parsed = parse_curl(&words)?;
    let name = free_name(args.parent_dir.as_deref(), &name_for_url(&parsed.url))?;
    let document = curl_document(&parsed, &name);
    warnings.extend(parsed.warnings);
    Ok(ImportPlan {
        format: CommandFormat::Curl,
        kind: RequestKind::Http,
        request: validated(&document, &HTTP_REQUEST)?,
        contents: stringify(&document),
        name,
        dropped: parsed.dropped,
        warnings,
        specs: None,
    })
}

/// `applyImportPlan`: declare the plan's specs, then write its request file. `name` overrides
/// the plan's proposal. Returns the file written.
pub fn apply_import_plan(
    root: &str,
    parent_dir: &str,
    plan: &ImportPlan,
    name: Option<&str>,
) -> Result<String, PremanError> {
    if let Some(specs) = &plan.specs {
        apply_spec_plan(root, specs)?;
    }
    let name = name.unwrap_or(&plan.name);
    let contents = located_from(&renamed(plan, name), plan, parent_dir)?;
    write_request_file(parent_dir, name, &contents, plan.kind, None)
}

/// A proto declared relative to the workspace (record 087) is named relative to the request's
/// own folder, which the plan only guessed at: the folder it is written to decides. Only that
/// value is spliced (record 069).
fn located_from(
    contents: &str,
    plan: &ImportPlan,
    parent_dir: &str,
) -> Result<String, PremanError> {
    let Some(entry) = plan
        .specs
        .as_ref()
        .and_then(|specs| specs.entries.first())
        .filter(|entry| entry.in_workspace)
    else {
        return Ok(contents.to_owned());
    };
    set_in(
        contents,
        &[Step::Key(SCHEMA_KEY.into()), Step::Key(LOCATION_KEY.into())],
        &Value::Str(request_location(parent_dir, &entry.source)),
    )
    .map_err(PremanError::new)
}

/// `schema.location` for `proto` read from a request in `dir`: posix, since it is committed.
fn request_location(dir: &str, proto: &str) -> String {
    path::relative(&path::resolve1(dir), proto)
        .split(path::SEP)
        .collect::<Vec<_>>()
        .join(LOCATION_SEPARATOR)
}

/// `curl`, `/usr/bin/curl` and `curl.exe` are the same program.
fn program_of(word: &str) -> String {
    let last = word.rsplit(PATH_SEPARATOR).next().unwrap_or(word);
    let lower = last.to_lowercase();
    match lower.strip_suffix(EXE_SUFFIX) {
        Some(stem) => stem.to_owned(),
        None => lower,
    }
}

/// `commandIn`: the one command in the paste; two is a refusal naming the count.
fn command_in(words: &[String], warnings: &mut Vec<String>) -> Result<Vec<String>, PremanError> {
    let mut segments: Vec<Vec<String>> = vec![Vec::new()];
    for word in words {
        if COMMAND_SEPARATORS.contains(&word.as_str()) {
            segments.push(Vec::new());
        } else if let Some(current) = segments.last_mut() {
            current.push(word.clone());
        }
    }
    segments.retain(|segment| !segment.is_empty());
    if segments.is_empty() {
        return Err(usage(NOTHING_TO_IMPORT, [PASTE_ADVICE]));
    }

    let commands: Vec<usize> = (0..segments.len())
        .filter(|&i| CommandFormat::of_program(&program_of(&segments[i][0])).is_some())
        .collect();
    if commands.len() > 1 {
        return Err(usage(
            format!("the paste holds {} commands", commands.len()),
            commands
                .iter()
                .map(|&i| format!("  {}", segments[i].join(" ")))
                .chain(["import them one at a time".to_owned()]),
        ));
    }

    let chosen = commands.first().copied().unwrap_or(0);
    for (i, segment) in segments.iter().enumerate() {
        if i != chosen {
            warnings.push(format!(
                "\"{}\" is not part of the request and was ignored",
                segment.join(" ")
            ));
        }
    }
    Ok(segments.swap_remove(chosen))
}

fn sniff_format(
    words: &[String],
    declared: Option<CommandFormat>,
) -> Result<CommandFormat, PremanError> {
    if let Some(declared) = declared {
        return Ok(declared);
    }
    let first = words.first();
    if let Some(format) = first.and_then(|w| CommandFormat::of_program(&program_of(w))) {
        return Ok(format);
    }
    Err(usage(
        "the paste starts with neither curl nor grpcurl",
        [
            format!("first word: {}", first.map_or("(none)", String::as_str)),
            "say which it is with --format curl or --format grpcurl".to_owned(),
        ],
    ))
}

/// `freeName`: a name no sibling in `parent_dir` has taken.
fn free_name(parent_dir: Option<&str>, name: &str) -> Result<String, PremanError> {
    match parent_dir {
        Some(dir) if exists(dir) => {
            let base = path::basename(&request_path_for(dir, name)?);
            Ok(base
                .strip_suffix(REQUEST_SUFFIX)
                .unwrap_or(&base)
                .to_owned())
        }
        _ => Ok(name.to_owned()),
    }
}

fn json(value: impl Serialize) -> Value {
    Value::from_json(&serde_json::to_value(value).unwrap_or_default())
}

fn entry(key: &str, value: Option<Value>) -> (String, Option<Value>) {
    (key.to_owned(), value)
}

fn non_empty<T: Serialize>(items: &[T]) -> Option<Value> {
    (!items.is_empty()).then(|| json(items))
}

/// The parser names a form's fields after the TypeScript's own `urlencoded` and `formdata` keys;
/// a request file holds them under `content`, the one key the Postman format reads (record 103).
fn curl_body(body: &ParsedBody) -> Value {
    match json(body) {
        Value::Map(map) => Value::Map(
            map.iter()
                .map(|(key, value)| {
                    let key = if LEGACY_FORM_KEYS.contains(&key.as_str()) {
                        BODY_CONTENT_KEY
                    } else {
                        key
                    };
                    (key.to_owned(), value.clone())
                })
                .collect(),
        ),
        other => other,
    }
}

fn curl_document(parsed: &ParsedCurl, name: &str) -> Value {
    // The body and auth serialize as the document holds them: `undefined` keys left out.
    Value::Map(shape(
        &[
            entry(KIND_KEY, Some(Value::Str(RequestKind::Http.tag().into()))),
            entry(NAME_KEY, Some(Value::Str(name.into()))),
            entry("method", Some(Value::Str(parsed.method.clone()))),
            entry("url", Some(Value::Str(parsed.url.clone()))),
            entry("headers", non_empty(&parsed.headers)),
            entry("queryParams", non_empty(&parsed.query_params)),
            entry("body", parsed.body.as_ref().map(curl_body)),
            entry("auth", parsed.auth.as_ref().map(json)),
        ],
        &HTTP_KEY_ORDER,
        &[],
    ))
}

/// `validated`: refuse a document the runner's own reader would refuse.
fn validated(document: &Value, schema: &Schema) -> Result<serde_json::Value, PremanError> {
    match safe_parse(schema, document) {
        Ok(parsed) => Ok(parsed.to_json(&preman_protobuf::jsval::js_number)),
        Err(issues) => Err(usage(
            "the command does not describe a request preman can hold",
            issues.iter().map(|i| i.line(ROOT_PATH)).chain([
                "this is a gap in the importer; the command itself may be fine".to_owned(),
            ]),
        )),
    }
}

/// The plan's YAML with the caller's name in it, so the file and its `name` field agree.
fn renamed(plan: &ImportPlan, name: &str) -> String {
    if name == plan.name {
        return plan.contents.clone();
    }
    let text = &plan.contents;
    let Some((start, end)) = name_line(text) else {
        return text.clone();
    };
    let line = format!(
        "{NAME_KEY}: {}\n",
        stringify(&Value::Str(name.into())).trim_end()
    );
    format!("{}{line}{}", &text[..start], &text[end..])
}

/// `/^name:.*\n/m`: the first line that starts `name:` and runs to a `\n` with no other line
/// terminator in between.
fn name_line(text: &str) -> Option<(usize, usize)> {
    let is_break = |c: char| matches!(c, '\n' | '\r' | '\u{2028}' | '\u{2029}');
    let starts = std::iter::once(0).chain(
        text.char_indices()
            .filter(|&(_, c)| is_break(c))
            .map(|(i, c)| i + c.len_utf8()),
    );
    starts.into_iter().find_map(|start| {
        let rest = text[start..].strip_prefix(NAME_KEY)?.strip_prefix(':')?;
        let stop = rest.find(is_break)?;
        rest[stop..]
            .starts_with('\n')
            .then(|| (start, text.len() - rest.len() + stop + 1))
    })
}

/// What a `-proto` is worth: a declaration to make, and the location the request will name.
struct GrpcSchema {
    plan: Option<SpecPlan>,
    location: Option<String>,
    /// Every `-import-path` found a `-proto`, so none of them is dropped.
    import_paths_used: bool,
}

/// `schemaFor`: the three ways a `grpcurl` names its schema, and what each one costs.
fn schema_for(
    root: &str,
    parent_dir: Option<&str>,
    parsed: &ParsedGrpcurl,
    warnings: &mut Vec<String>,
    shared_root: &str,
) -> Result<GrpcSchema, PremanError> {
    if parsed.protos.is_empty() {
        // The runner's own words when a request has neither a location nor a descriptor (record
        // 086): the TypeScript predicted a message that only the Protos pane says.
        warnings.push(format!(
            "no .proto was named, so sending this will fail with \"no usable schema for {}\"",
            parsed.method_path
        ));
        warnings.push(
            "declare one in the Protos pane, or with `preman protos link <name> <checkout>`"
                .to_owned(),
        );
        return Ok(GrpcSchema {
            plan: None,
            location: None,
            import_paths_used: false,
        });
    }

    let mut present = Vec::new();
    let mut used = Vec::new();
    for proto in &parsed.protos {
        if let Some((located, import_path)) = locate_proto(root, proto, &parsed.import_paths) {
            present.push(located);
            used.extend(import_path.filter(|dir| !used.contains(dir)));
        } else {
            warnings.push(format!(
                "{proto} is not on this machine, so it is named but not declared"
            ));
            warnings.push(
                "point a link at its checkout with `preman protos link <name> <checkout>`"
                    .to_owned(),
            );
        }
    }
    if present.is_empty() {
        return Ok(GrpcSchema {
            plan: None,
            location: parsed.protos.first().cloned(),
            import_paths_used: false,
        });
    }
    let import_paths_used =
        !parsed.import_paths.is_empty() && parsed.import_paths.iter().all(|dir| used.contains(dir));

    let plan = plan_specs_in(root, &present, &PlanOptions::default(), shared_root)?;
    for entry in &plan.entries {
        if let Some(error) = &entry.load_error {
            warnings.push(format!("{} does not load: {error}", entry.declared));
        }
    }
    for name in &plan.conflicts {
        warnings.push(format!("the link \"{name}\" already points somewhere else"));
    }
    // The declaration is relative to resources.yaml; the request names the file from its own
    // folder, the root until the import says which.
    let location = plan.entries.first().map_or_else(
        || present[0].clone(),
        |e| {
            if e.in_workspace {
                request_location(parent_dir.unwrap_or(root), &e.source)
            } else {
                e.declared.clone()
            }
        },
    );
    Ok(GrpcSchema {
        plan: Some(plan),
        location: Some(location),
        import_paths_used,
    })
}

/// Where a `-proto` is on this machine, and the `-import-path` it was found under. A relative
/// path is tried at the workspace root first, the one directory both front ends agree on, then
/// under each import path in order, as grpcurl reads it; a relative import path is anchored at
/// the root too. An absolute path is untouched.
fn locate_proto(
    root: &str,
    proto: &str,
    import_paths: &[String],
) -> Option<(String, Option<String>)> {
    if path::is_absolute(proto) {
        return exists(proto).then(|| (proto.to_owned(), None));
    }
    let at_root = path::resolve(&[root, proto]);
    if exists(&at_root) {
        return Some((at_root, None));
    }
    import_paths.iter().find_map(|dir| {
        let located = path::resolve(&[root, dir, proto]);
        exists(&located).then(|| (located, Some(dir.clone())))
    })
}

fn grpc_document(parsed: &ParsedGrpcurl, name: &str, location: Option<&str>) -> Value {
    let schema = location
        .map(|location| json(serde_json::json!({ "source": FILE_SOURCE, "location": location })));
    let message = parsed
        .message
        .as_ref()
        .map(|content| json(serde_json::json!({ "content": content })));
    Value::Map(shape(
        &[
            entry(KIND_KEY, Some(Value::Str(RequestKind::Grpc.tag().into()))),
            entry(NAME_KEY, Some(Value::Str(name.into()))),
            entry("url", Some(Value::Str(parsed.url.clone()))),
            entry("methodPath", Some(Value::Str(parsed.method_path.clone()))),
            entry("schema", schema),
            entry("message", message),
            entry("metadata", non_empty(&parsed.metadata)),
        ],
        &GRPC_KEY_ORDER,
        &[],
    ))
}

fn plan_grpcurl(
    args: &PlanImportArgs,
    words: &[String],
    mut warnings: Vec<String>,
    shared_root: &str,
) -> Result<ImportPlan, PremanError> {
    let mut parsed = parse_grpcurl(words)?;
    warnings.extend(parsed.warnings.iter().cloned());
    let schema = schema_for(
        &args.root,
        args.parent_dir.as_deref(),
        &parsed,
        &mut warnings,
        shared_root,
    )?;
    if schema.import_paths_used {
        parsed
            .dropped
            .retain(|d| d.flag.trim_start_matches('-') != IMPORT_PATH_FLAG);
    }
    let name = free_name(
        args.parent_dir.as_deref(),
        &name_for_method(&parsed.method_path),
    )?;
    let document = grpc_document(&parsed, &name, schema.location.as_deref());
    Ok(ImportPlan {
        format: CommandFormat::Grpcurl,
        kind: RequestKind::Grpc,
        request: validated(&document, &GRPC_REQUEST)?,
        contents: stringify(&document),
        name,
        dropped: parsed.dropped,
        warnings,
        specs: schema.plan,
    })
}
