//! `api/mutate.ts`: every write the GUI makes to the workspace tree. Each edit is spliced into the
//! file's text (ADR-013), validated against the schema its own reader uses, and written
//! atomically; a refused edit leaves the file as it was.

use preman_errors::PremanError;
use preman_workspace::atomic::write_file_atomic;
use preman_workspace::environments::existing_environment_name;
use preman_workspace::path;
use preman_workspace::paths::{
    DEFINITION_FILE, ENVIRONMENT_SUFFIX, FLOW_SUFFIX, REQUEST_SUFFIX, collections_dir_for,
    definition_path_for, environment_path_for, environments_dir_for, group_path_for, next_order,
    personal_environments_dir_for, request_path_for, sanitise_segment,
};
use preman_workspace::request_file::{GRPC_KIND, HTTP_KIND, KAFKA_KIND, SQL_KIND};
use preman_workspace::schemas::{
    ENVIRONMENT, GROUP_DEFINITION, GRPC_REQUEST, HTTP_REQUEST, OTHER_REQUEST, SQL_REQUEST,
};
use preman_workspace::text::{exists, read_utf8, trim};
use preman_yaml::check::{Schema, safe_parse};
use preman_yaml::edit::{remove_keyed_value, set_keyed_values};
use preman_yaml::edit_in::{Step, delete_in, set_in};
use preman_yaml::emit::stringify;
use preman_yaml::parse::{Mode, parse_document};
use preman_yaml::{Map, Value};

use crate::fs::{io_error, is_dir, read_dir, usage};

const COLLECTION_KIND: &str = "collection";
const KAFKA_MODE_KEY: &str = "mode";
const KAFKA_PRODUCER_MODE: &str = "producer";
const KAFKA_CONSUMER_MODE: &str = "consumer";
const KAFKA_MESSAGE_KIND: &str = "kafka-message";
const DEFAULT_HTTP_METHOD: &str = "GET";
const NAME_KEY: &str = "name";
const ORDER_KEY: &str = "order";
const VARIABLES_FIELD: &str = "variables";
const COPY_SUFFIX: &str = "copy";
const FIRST_NUMBERED_COPY: u32 = 2;
const COPY_LIMIT: u32 = 100;
const ROOT_PATH: &str = "<root>";
const GONE_OUTSIDE: &str = "it may have been deleted outside the app";
const SCHEMA_KEY: &str = "schema";
const LOCATION_KEY: &str = "location";
const TEMPLATE_OPEN: &str = "{{";
const SQL_CONNECTION_KEY: &str = "connection";
const SQL_QUERY_KEY: &str = "query";

/// A request kind a new request is created as.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RequestKind {
    Http,
    Grpc,
    KafkaProducer,
    KafkaConsumer,
    Sql,
}

impl RequestKind {
    /// The `$kind` a file of this kind carries.
    pub fn tag(self) -> &'static str {
        match self {
            RequestKind::Http => HTTP_KIND,
            RequestKind::Grpc => GRPC_KIND,
            RequestKind::KafkaProducer | RequestKind::KafkaConsumer => KAFKA_KIND,
            RequestKind::Sql => SQL_KIND,
        }
    }
}

/// One field edit: `value: None` deletes the field.
#[derive(Clone, Debug, PartialEq)]
pub struct FieldEdit {
    pub path: Vec<Step>,
    pub value: Option<Value>,
}

/// The text of a file, refused when it does not parse (`readDocument`).
fn read_document(file: &str) -> Result<String, PremanError> {
    let text = read_utf8(file).map_err(|m| usage(format!("failed to read {file}"), [m]))?;
    parse_document(&text, Mode::Strict)
        .map_err(|m| usage(format!("failed to parse {file}"), [m]))?;
    Ok(text)
}

fn to_js(text: &str) -> Value {
    parse_document(text, Mode::Lenient).map_or(Value::Null, |d| d.to_js())
}

fn validate_against(file: &str, text: &str, schema: &Schema) -> Result<(), PremanError> {
    let value = match to_js(text) {
        Value::Null => Value::Map(Map::new()),
        v => v,
    };
    safe_parse(schema, &value).map(|_| ()).map_err(|issues| {
        let mut details: Vec<String> = issues.iter().map(|i| i.line(ROOT_PATH)).collect();
        details.push("the original file was left untouched".into());
        usage(
            format!("the edit would make {} unreadable", path::basename(file)),
            details,
        )
    })
}

fn validate_request(file: &str, text: &str) -> Result<(), PremanError> {
    let schema = match to_js(text).get("$kind").and_then(Value::as_str) {
        Some(GRPC_KIND) => &GRPC_REQUEST,
        Some(HTTP_KIND) => &HTTP_REQUEST,
        _ => &OTHER_REQUEST,
    };
    validate_against(file, text, schema)
}

fn validate_definition(file: &str, text: &str) -> Result<(), PremanError> {
    validate_against(file, text, &GROUP_DEFINITION)
}

fn validate_environment(file: &str, text: &str) -> Result<(), PremanError> {
    validate_against(file, text, &ENVIRONMENT)
}

/// A failure of the `yaml` package itself, which the TypeScript lets through as a plain `Error`.
fn yaml_error(message: String) -> PremanError {
    PremanError::new(message)
}

fn set_field(text: &str, key: &str, value: Value) -> Result<String, PremanError> {
    set_in(text, &[Step::Key(key.into())], &value).map_err(yaml_error)
}

fn apply_edits(mut text: String, edits: &[FieldEdit]) -> Result<String, PremanError> {
    for edit in edits {
        if edit.path.is_empty() {
            return Err(usage(
                "an edit must name a field",
                ["the empty path addresses the document"],
            ));
        }
        text = match &edit.value {
            Some(value) => set_in(&text, &edit.path, value),
            None => delete_in(&text, &edit.path),
        }
        .map_err(yaml_error)?;
    }
    Ok(text)
}

/// `editRequestFile`.
pub fn edit_request_file(file: &str, edits: &[FieldEdit]) -> Result<(), PremanError> {
    let text = apply_edits(read_document(file)?, edits)?;
    validate_request(file, &text)?;
    write_file_atomic(file, &text)
}

/// `seedDefinition`: what an edit to a group with no definition file starts from.
fn seed_definition() -> String {
    let mut map = Map::new();
    map.insert("$kind", Value::Str(COLLECTION_KIND.into()));
    stringify(&Value::Map(map))
}

fn definition_text(file: &str) -> Result<String, PremanError> {
    if exists(file) {
        read_document(file)
    } else {
        Ok(seed_definition())
    }
}

/// `editDefinitionFile`: the first edit of a group with no definition file creates it.
pub fn edit_definition_file(file: &str, edits: &[FieldEdit]) -> Result<(), PremanError> {
    let text = apply_edits(definition_text(file)?, edits)?;
    validate_definition(file, &text)?;
    write_file_atomic(file, &text)
}

/// `setDefinitionVariable`.
pub fn set_definition_variable(file: &str, key: &str, value: &str) -> Result<(), PremanError> {
    let text = definition_text(file)?;
    let text = set_keyed_values(&text, VARIABLES_FIELD, &[(key.into(), value.into())])
        .map_err(yaml_error)?;
    validate_definition(file, &text)?;
    write_file_atomic(file, &text)
}

/// The inverse of [`set_definition_variable`]. A definition without the key is not rewritten.
pub fn remove_definition_variable(file: &str, key: &str) -> Result<(), PremanError> {
    let before = definition_text(file)?;
    let text = remove_keyed_value(&before, VARIABLES_FIELD, key).map_err(yaml_error)?;
    if text == before {
        return Ok(());
    }
    validate_definition(file, &text)?;
    write_file_atomic(file, &text)
}

fn is_request_file(target: &str) -> bool {
    target.ends_with(REQUEST_SUFFIX)
}

fn is_environment_file(target: &str) -> bool {
    target.ends_with(ENVIRONMENT_SUFFIX)
}

/// `replaceFileText`: the bytes written are the bytes given, validated as an edit is.
pub fn replace_file_text(file: &str, text: &str) -> Result<(), PremanError> {
    let name = path::basename(file);
    if name.ends_with(FLOW_SUFFIX) {
        return replace_flow_text(file, &name, text);
    }
    parse_document(text, Mode::Strict)
        .map_err(|m| usage(format!("the text is not valid YAML for {name}"), [m]))?;
    if is_request_file(file) {
        validate_request(file, text)?;
    } else if is_environment_file(file) {
        validate_environment(file, text)?;
    } else if name == DEFINITION_FILE {
        validate_definition(file, text)?;
    } else {
        return Err(usage(
            format!("{name} is not a request, environment or definition file"),
            ["only files the engine reads can be written"],
        ));
    }
    write_file_atomic(file, text)
}

/// A flow's whole text, refused unless it is a JSON object with a `flow` object, so the canvas
/// can always read back what the text tab saved.
fn replace_flow_text(file: &str, name: &str, text: &str) -> Result<(), PremanError> {
    let doc: serde_json::Value = serde_json::from_str(text).map_err(|e| {
        usage(
            format!("the text is not valid JSON for {name}"),
            [e.to_string()],
        )
    })?;
    if !doc.get("flow").is_some_and(serde_json::Value::is_object) {
        return Err(usage(
            format!("{name} is not a flow"),
            ["a flow file is a JSON object with a \"flow\" object"],
        ));
    }
    write_file_atomic(file, text)
}

fn skeleton_for(kind: RequestKind, name: &str, order: f64) -> String {
    let mut map = Map::new();
    map.insert("$kind", Value::Str(kind.tag().into()));
    map.insert(NAME_KEY, Value::Str(name.into()));
    match kind {
        RequestKind::Grpc => {
            map.insert("methodPath", Value::Str(String::new()));
            map.insert("url", Value::Str(String::new()));
        }
        RequestKind::Http => {
            map.insert("url", Value::Str(String::new()));
            map.insert("method", Value::Str(DEFAULT_HTTP_METHOD.into()));
        }
        RequestKind::KafkaProducer => {
            map.insert("url", Value::Seq(Vec::new()));
            map.insert(KAFKA_MODE_KEY, Value::Str(KAFKA_PRODUCER_MODE.into()));
            let mut message = Map::new();
            message.insert("$kind", Value::Str(KAFKA_MESSAGE_KIND.into()));
            message.insert("topic", Value::Str(String::new()));
            map.insert("messages", Value::Seq(vec![Value::Map(message)]));
        }
        RequestKind::KafkaConsumer => {
            map.insert("url", Value::Seq(Vec::new()));
            map.insert(KAFKA_MODE_KEY, Value::Str(KAFKA_CONSUMER_MODE.into()));
            map.insert("topics", Value::Seq(Vec::new()));
        }
        RequestKind::Sql => {
            map.insert(SQL_CONNECTION_KEY, Value::Str(String::new()));
            map.insert(SQL_QUERY_KEY, Value::Str(String::new()));
        }
    }
    map.insert(ORDER_KEY, Value::Num(order));
    stringify(&Value::Map(map))
}

/// `siblingOrders`: the declared `order` of everything already in `dir`.
fn sibling_orders(dir: &str) -> Result<Vec<Option<f64>>, PremanError> {
    if !exists(dir) {
        return Ok(Vec::new());
    }
    let mut orders = Vec::new();
    for (name, kind) in read_dir(dir)? {
        if name.starts_with('.') {
            continue;
        }
        let full = path::join(&[dir, &name]);
        let file = if kind.is_dir() {
            definition_path_for(&full)
        } else {
            full
        };
        if kind.is_file() && !name.ends_with(REQUEST_SUFFIX) {
            continue;
        }
        if !exists(&file) {
            orders.push(None);
            continue;
        }
        orders.push(match to_js(&read_document(&file)?).get(ORDER_KEY) {
            Some(Value::Num(n)) => Some(*n),
            _ => None,
        });
    }
    Ok(orders)
}

fn order_or_next(order: Option<f64>, dir: &str) -> Result<f64, PremanError> {
    match order {
        Some(order) => Ok(order),
        None => Ok(next_order(&sibling_orders(dir)?)),
    }
}

/// `createRequestFile`: a minimal valid request, returning the path actually used.
pub fn create_request_file(
    parent_dir: &str,
    name: &str,
    kind: RequestKind,
    order: Option<f64>,
) -> Result<String, PremanError> {
    if !exists(parent_dir) {
        return Err(usage(
            format!("{parent_dir} does not exist"),
            ["create the folder or collection first"],
        ));
    }
    let order = order_or_next(order, parent_dir)?;
    let file = request_path_for(parent_dir, name)?;
    write_file_atomic(&file, &skeleton_for(kind, &sanitise_segment(name)?, order))?;
    Ok(file)
}

/// `writeRequestFile`: a request's whole YAML (an import's), placed after its siblings and
/// validated against its kind's schema, returning the path actually used.
pub fn write_request_file(
    parent_dir: &str,
    name: &str,
    contents: &str,
    kind: RequestKind,
    order: Option<f64>,
) -> Result<String, PremanError> {
    if !exists(parent_dir) {
        return Err(usage(
            format!("{parent_dir} does not exist"),
            ["create the folder or collection first"],
        ));
    }
    parse_document(contents, Mode::Strict)
        .map_err(|m| usage("the imported request is not valid YAML", [m]))?;
    let text = set_field(
        contents,
        ORDER_KEY,
        Value::Num(order_or_next(order, parent_dir)?),
    )?;
    let file = request_path_for(parent_dir, name)?;
    let schema = match kind {
        RequestKind::Grpc => &GRPC_REQUEST,
        RequestKind::Http => &HTTP_REQUEST,
        RequestKind::KafkaProducer | RequestKind::KafkaConsumer => &OTHER_REQUEST,
        RequestKind::Sql => &SQL_REQUEST,
    };
    validate_against(&file, &text, schema)?;
    write_file_atomic(&file, &text)?;
    Ok(file)
}

/// `writeDefinition`: always `$kind: collection`, folders too.
fn write_definition(dir: &str, name: &str, order: f64) -> Result<(), PremanError> {
    let mut map = Map::new();
    map.insert("$kind", Value::Str(COLLECTION_KIND.into()));
    map.insert(NAME_KEY, Value::Str(name.into()));
    map.insert(ORDER_KEY, Value::Num(order));
    write_file_atomic(&definition_path_for(dir), &stringify(&Value::Map(map)))
}

fn mkdir_p(dir: &str) -> Result<(), PremanError> {
    std::fs::create_dir_all(dir).map_err(|e| io_error(&e, "mkdir", dir))
}

fn free_copy_name(dir: &str, base: &str) -> Result<String, PremanError> {
    let mut name = format!("{base} {COPY_SUFFIX}");
    let mut n = FIRST_NUMBERED_COPY;
    while exists(&path::join(&[dir, &format!("{name}{REQUEST_SUFFIX}")])) {
        if n > COPY_LIMIT {
            return Err(usage(
                format!("cannot find a free name for a copy of \"{base}\" in {dir}"),
                [format!("tried up to \"{base} {COPY_SUFFIX} {COPY_LIMIT}\"")],
            ));
        }
        name = format!("{base} {COPY_SUFFIX} {n}");
        n += 1;
    }
    Ok(name)
}

fn without_suffix(file: &str, suffix: &str) -> String {
    let base = path::basename(file);
    base.strip_suffix(suffix).unwrap_or(&base).to_string()
}

fn display_name_of(file: &str, text: &str) -> String {
    match to_js(text).get(NAME_KEY) {
        Some(Value::Str(s)) if !trim(s).is_empty() => s.clone(),
        _ => without_suffix(file, REQUEST_SUFFIX),
    }
}

/// `duplicateRequestFile`: a copy named `Foo copy` beside the source, comments and all.
pub fn duplicate_request_file(target: &str, order: Option<f64>) -> Result<String, PremanError> {
    if !exists(target) {
        return Err(usage(format!("{target} does not exist"), [GONE_OUTSIDE]));
    }
    if !is_request_file(target) {
        return Err(usage(
            format!("{} is not a request", path::basename(target)),
            [
                "duplicating a collection or folder is not supported",
                "copy the requests inside it one at a time",
            ],
        ));
    }
    let text = read_document(target)?;
    let dir = path::dirname(target);
    let name = free_copy_name(&dir, &sanitise_segment(&display_name_of(target, &text))?)?;
    let file = path::join(&[&dir, &format!("{name}{REQUEST_SUFFIX}")]);
    let text = set_field(&text, NAME_KEY, Value::Str(name))?;
    let text = set_field(&text, ORDER_KEY, Value::Num(order_or_next(order, &dir)?))?;
    validate_request(target, &text)?;
    write_file_atomic(&file, &text)?;
    Ok(file)
}

/// `createFolder`.
pub fn create_folder(
    parent_dir: &str,
    name: &str,
    order: Option<f64>,
) -> Result<String, PremanError> {
    if !exists(parent_dir) {
        return Err(usage(
            format!("{parent_dir} does not exist"),
            ["create the parent collection or folder first"],
        ));
    }
    let order = order_or_next(order, parent_dir)?;
    let dir = group_path_for(parent_dir, name)?;
    mkdir_p(&dir)?;
    write_definition(&dir, &sanitise_segment(name)?, order)?;
    Ok(dir)
}

/// `createCollection`.
pub fn create_collection(
    root: &str,
    name: &str,
    order: Option<f64>,
) -> Result<String, PremanError> {
    let collections = collections_dir_for(root);
    mkdir_p(&collections)?;
    let order = order_or_next(order, &collections)?;
    let dir = group_path_for(&collections, name)?;
    mkdir_p(&dir)?;
    write_definition(&dir, &sanitise_segment(name)?, order)?;
    Ok(dir)
}

/// `claimEnvironmentName`: refuses a name a shared or personal environment already answers to.
fn claim_environment_name(
    root: &str,
    name: &str,
    personal: bool,
) -> Result<(String, String), PremanError> {
    let shared_dir = environments_dir_for(root);
    let personal_dir = personal_environments_dir_for(root);
    let clean = sanitise_segment(name)?;
    let taken = match existing_environment_name(&shared_dir, &clean)? {
        Some(taken) => Some(taken),
        None => existing_environment_name(&personal_dir, &clean)?,
    };
    if let Some(taken) = taken {
        return Err(usage(
            format!("an environment named \"{taken}\" already exists"),
            ["pick a name no other environment uses"],
        ));
    }
    let dir = if personal { personal_dir } else { shared_dir };
    mkdir_p(&dir)?;
    let file = environment_path_for(&dir, &clean)?;
    Ok((clean, file))
}

/// `createEnvironmentFile`.
pub fn create_environment_file(
    root: &str,
    name: &str,
    personal: bool,
) -> Result<String, PremanError> {
    let (clean, file) = claim_environment_name(root, name, personal)?;
    let mut map = Map::new();
    map.insert(NAME_KEY, Value::Str(clean));
    map.insert("values", Value::Seq(Vec::new()));
    write_file_atomic(&file, &stringify(&Value::Map(map)))?;
    Ok(file)
}

/// `duplicateEnvironmentFile`: the source's values and comments under a new name.
pub fn duplicate_environment_file(
    root: &str,
    source: &str,
    name: &str,
    personal: bool,
) -> Result<String, PremanError> {
    if !exists(source) {
        return Err(usage(format!("{source} does not exist"), [GONE_OUTSIDE]));
    }
    let text = read_document(source)?;
    let (clean, file) = claim_environment_name(root, name, personal)?;
    let text = set_field(&text, NAME_KEY, Value::Str(clean))?;
    validate_environment(&file, &text)?;
    write_file_atomic(&file, &text)?;
    Ok(file)
}

fn rename_path(from: &str, to: &str) -> Result<(), PremanError> {
    std::fs::rename(from, to).map_err(|e| io_error(&e, "rename", from))
}

/// `renameNode`: the filename and the `name` field change together, returning the new path.
pub fn rename_node(target: &str, name: &str) -> Result<String, PremanError> {
    if !exists(target) {
        return Err(usage(format!("{target} does not exist"), [GONE_OUTSIDE]));
    }
    let clean = sanitise_segment(name)?;
    let parent = path::dirname(target);
    let base = path::basename(target);
    if is_request_file(target) || is_environment_file(target) {
        let request = is_request_file(target);
        let suffix = if request {
            REQUEST_SUFFIX
        } else {
            ENVIRONMENT_SUFFIX
        };
        let next = if base == format!("{clean}{suffix}") {
            target.to_string()
        } else if request {
            request_path_for(&parent, &clean)?
        } else {
            environment_path_for(&parent, &clean)?
        };
        let text = set_field(&read_document(target)?, NAME_KEY, Value::Str(clean))?;
        if request {
            validate_request(target, &text)?;
        } else {
            validate_environment(target, &text)?;
        }
        // Write through the old path first: a failure then leaves one intact file, not two.
        write_file_atomic(target, &text)?;
        if next != target {
            rename_path(target, &next)?;
        }
        return Ok(next);
    }
    let next = if base == clean {
        target.to_string()
    } else {
        group_path_for(&parent, &clean)?
    };
    if next != target {
        rename_path(target, &next)?;
    }
    let definition = definition_path_for(&next);
    if exists(&definition) {
        let text = set_field(&read_document(&definition)?, NAME_KEY, Value::Str(clean))?;
        validate_definition(&definition, &text)?;
        write_file_atomic(&definition, &text)?;
    } else {
        write_definition(&next, &clean, next_order(&sibling_orders(&parent)?))?;
    }
    Ok(next)
}

/// `isWithin`: `child` is `parent` or lives underneath it.
fn is_within(parent: &str, child: &str) -> bool {
    let rel = path::relative(&path::resolve(&[parent]), &path::resolve(&[child]));
    rel.is_empty() || !rel.starts_with("..")
}

/// `moveNode`: a request or group into `target_dir`, refusing anything that would eat itself.
pub fn move_node(
    target: &str,
    target_dir: &str,
    order: Option<f64>,
) -> Result<String, PremanError> {
    if !exists(target) {
        return Err(usage(format!("{target} does not exist"), [GONE_OUTSIDE]));
    }
    if !exists(target_dir) {
        return Err(usage(
            format!("{target_dir} does not exist"),
            ["create the destination first"],
        ));
    }
    let request = is_request_file(target);
    if !request && is_within(target, target_dir) {
        let same = path::resolve(&[target]) == path::resolve(&[target_dir]);
        return Err(usage(
            format!("cannot move {} into itself", path::basename(target)),
            [format!(
                "{target_dir} is {}",
                if same {
                    "the same directory"
                } else {
                    "inside the moved directory"
                }
            )],
        ));
    }
    let order = order_or_next(order, target_dir)?;
    let name = if request {
        without_suffix(target, REQUEST_SUFFIX)
    } else {
        path::basename(target)
    };
    let next = if request {
        request_path_for(target_dir, &name)?
    } else {
        group_path_for(target_dir, &name)?
    };
    if path::resolve(&[&next]) == path::resolve(&[target]) {
        return Ok(target.to_string());
    }
    rename_path(target, &next)?;
    let file = if request {
        next.clone()
    } else {
        definition_path_for(&next)
    };
    if !exists(&file) {
        write_definition(&next, &name, order)?;
        return Ok(next);
    }
    let text = set_field(&read_document(&file)?, ORDER_KEY, Value::Num(order))?;
    if request {
        let text = rebase_schema_location(&text, &path::dirname(target), target_dir, None)?;
        validate_request(&file, &text)?;
        write_file_atomic(&file, &text)?;
        return Ok(next);
    }
    validate_definition(&file, &text)?;
    write_file_atomic(&file, &text)?;
    rebase_requests_under(target, target, &next)?;
    Ok(next)
}

/// A relative `schema.location` is read from the request file's own folder (ADR 038/042), so a
/// request that changes folder names the same `.proto` from its new one. Only that value is
/// spliced (069); an absolute or templated location means the same thing from anywhere, and a
/// `.proto` inside `moved_group` moved with the request, so its path still holds.
fn rebase_schema_location(
    text: &str,
    from_dir: &str,
    to_dir: &str,
    moved_group: Option<&str>,
) -> Result<String, PremanError> {
    let location = match to_js(text)
        .get(SCHEMA_KEY)
        .and_then(|schema| schema.get(LOCATION_KEY))
    {
        Some(Value::Str(location)) => location.clone(),
        _ => return Ok(text.to_string()),
    };
    if trim(&location).is_empty()
        || path::is_absolute(&location)
        || location.contains(TEMPLATE_OPEN)
    {
        return Ok(text.to_string());
    }
    let proto = path::resolve(&[from_dir, &location]);
    if moved_group.is_some_and(|group| is_within(group, &proto)) {
        return Ok(text.to_string());
    }
    let rebased = path::relative(&path::resolve(&[to_dir]), &proto);
    // Same file from here already (the folder did not change): keep the author's spelling.
    if path::resolve(&[to_dir, &rebased]) == path::resolve(&[to_dir, &location]) {
        return Ok(text.to_string());
    }
    set_in(
        text,
        &[Step::Key(SCHEMA_KEY.into()), Step::Key(LOCATION_KEY.into())],
        &Value::Str(rebased),
    )
    .map_err(yaml_error)
}

/// A moved group takes every request under it a folder deeper or shallower. A request that does
/// not parse or would not validate is left as it is: it could not run before the move either.
fn rebase_requests_under(group: &str, from_dir: &str, to_dir: &str) -> Result<(), PremanError> {
    for (name, kind) in read_dir(to_dir)? {
        let moved = path::join(&[to_dir, &name]);
        let was = path::join(&[from_dir, &name]);
        if kind.is_dir() {
            rebase_requests_under(group, &was, &moved)?;
            continue;
        }
        if !is_request_file(&moved) {
            continue;
        }
        let Ok(text) = read_document(&moved) else {
            continue;
        };
        let rebased = rebase_schema_location(&text, from_dir, to_dir, Some(group))?;
        if rebased != text && validate_request(&moved, &rebased).is_ok() {
            write_file_atomic(&moved, &rebased)?;
        }
    }
    Ok(())
}

/// `deleteNode`: a file, or a group directory and everything under it. Nothing asks first.
pub fn delete_node(target: &str) -> Result<(), PremanError> {
    if !exists(target) {
        return Err(usage(
            format!("{target} does not exist"),
            ["it may have been deleted already"],
        ));
    }
    if is_request_file(target) || is_environment_file(target) {
        std::fs::remove_file(target).map_err(|e| io_error(&e, "unlink", target))
    } else if is_dir(target) {
        std::fs::remove_dir_all(target).map_err(|e| io_error(&e, "rm", target))
    } else {
        std::fs::remove_file(target).map_err(|e| io_error(&e, "rm", target))
    }
}

/// `reorderSiblings`: rewrite the `order` of named siblings, keyed by absolute path.
pub fn reorder_siblings(order_by_file: &[(String, f64)]) -> Result<(), PremanError> {
    for (target, order) in order_by_file {
        let request = is_request_file(target);
        let file = if request {
            target.clone()
        } else {
            definition_path_for(target)
        };
        if !exists(&file) {
            if request {
                return Err(usage(
                    format!("{target} does not exist"),
                    ["reorder was abandoned part-way"],
                ));
            }
            write_definition(target, &path::basename(target), *order)?;
            continue;
        }
        let text = set_field(&read_document(&file)?, ORDER_KEY, Value::Num(*order))?;
        if request {
            validate_request(&file, &text)?;
        } else {
            validate_definition(&file, &text)?;
        }
        write_file_atomic(&file, &text)?;
    }
    Ok(())
}
