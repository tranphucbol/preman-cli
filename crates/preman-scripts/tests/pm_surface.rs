//! The script editor's completions are a hand-written tree in the island (record 014). This test
//! records what the sandbox really exposes, so the tree is held to it: a member added to `pm.ts`,
//! or a QuickJS upgrade that adds a built-in, fails here until `PREMAN_BLESS=1` rewrites
//! `pm-surface.json`, and then fails the island's `pmSurface.test.ts` until the tree has it.

use std::collections::BTreeMap;
use std::sync::OnceLock;

use indexmap::IndexMap;
use preman_scripts::live::{LiveBody, LiveRequest, Url};
use preman_scripts::modules::SANDBOX_PACKAGES;
use preman_scripts::send::HeaderValue;
use preman_scripts::{Sandbox, ScriptResponse, ScriptRun};
use preman_vars::store::VariableStore;
use serde_json::{Value, json};

/// Rewrites the recording instead of comparing against it.
const BLESS: &str = "PREMAN_BLESS";
const SURFACE: &str = "tests/pm-surface.json";

const HTTP: &str = "http";
const GRPC: &str = "grpc";
const BEFORE: &str = "before";
const AFTER: &str = "after";

/// Walks what a script sees and logs it as one JSON line. Only plain objects and functions are
/// walked: an array, a `Date` or a chai assertion is a value, never a namespace to complete into.
const WALK: &str = r#"
// The libraries and chai live in the module realm, whose built-ins are other objects than the
// script's, so a built-in prototype is known by its constructor's name.
const BUILTIN_CONSTRUCTORS = new Set([
  "Object", "Function", "Array", "Date", "Promise", "String", "Number", "Boolean", "RegExp", "Map",
  "Set", "Error",
]);
const builtin = (proto) =>
  proto === null || BUILTIN_CONSTRUCTORS.has(Object.getOwnPropertyDescriptor(proto, "constructor")?.value?.name);
// A leading underscore is private by convention (`CryptoJS.enc.Base64._map`, `__proto__`).
const PRIVATE = "_";
const SKIPPED = new Set(["length", "name", "prototype", "caller", "arguments", "constructor"]);
// A chai chain and the user's own response data are values: their members are not the API.
const LEAF_PATHS = new Set(["pm.expect", "pm.message.data"]);
const LEAF_KEYS = new Set(["to"]);
const BUILTINS = ["JSON", "Math", "Object", "Array", "String", "Number", "Date", "Promise", "console"];

const walkable = (value) => {
  if (typeof value === "function") return true;
  if (typeof value !== "object" || value === null || Array.isArray(value)) return false;
  const proto = Object.getPrototypeOf(value);
  return proto === null || !builtin(proto) || Object.getPrototypeOf(proto) === null;
};
// A function's own members only (`pm.test.skip`); an object's own and its class's.
const keysOf = (value) => {
  const keys = new Set();
  for (
    let at = value;
    at === value || (typeof value !== "function" && !builtin(at));
    at = Object.getPrototypeOf(at)
  ) {
    for (const key of Object.getOwnPropertyNames(at)) {
      if (!SKIPPED.has(key) && !key.startsWith(PRIVATE)) keys.add(key);
    }
  }
  return [...keys].sort();
};
const read = (value, key) => {
  try {
    return value[key];
  } catch {
    return undefined;
  }
};
const kindOf = (value, leaf) =>
  typeof value === "function" ? "method" : !leaf && walkable(value) ? "namespace" : "property";
const walk = (out, value, path, depth) => {
  for (const key of keysOf(value)) {
    const child = read(value, key);
    const at = `${path}.${key}`;
    const leaf = LEAF_PATHS.has(at) || LEAF_KEYS.has(key);
    out[at] = kindOf(child, leaf);
    if (depth > 1 && !leaf && walkable(child)) walk(out, child, at, depth - 1);
  }
};
const root = (out, name, depth) => {
  const value = globalThis[name];
  out[name] = kindOf(value, false);
  if (depth > 0 && walkable(value)) walk(out, value, name, depth);
};

const surface = {};
root(surface, "pm", 6);
root(surface, "postman", 1);
root(surface, "require", 0);

const libraries = {};
root(libraries, "_", 1);
root(libraries, "CryptoJS", 2);
// Encoders are reached two steps down, as `CryptoJS.enc.Utf8.parse`.
walk(libraries, CryptoJS.enc, "CryptoJS.enc", 2);

const builtins = {};
for (const name of BUILTINS) {
  root(builtins, name, 1);
  const proto = globalThis[name].prototype;
  if (proto !== undefined) {
    builtins[`${name}.prototype`] = "namespace";
    walk(builtins, proto, `${name}.prototype`, 1);
  }
}
// What `require` really loads, so the list the editor offers is proven and not only copied.
const requirable = PACKAGES.filter((name) => {
  try {
    return require(name) !== undefined;
  } catch {
    return false;
  }
});
console.log(JSON.stringify({ surface, libraries, builtins, requirable }));
"#;

/// One script context: the protocol and the phase the editor knows a script runs in.
struct Context {
    protocol: &'static str,
    phase: &'static str,
}

impl Context {
    const ALL: [Context; 4] = [
        Context {
            protocol: HTTP,
            phase: BEFORE,
        },
        Context {
            protocol: HTTP,
            phase: AFTER,
        },
        Context {
            protocol: GRPC,
            phase: BEFORE,
        },
        Context {
            protocol: GRPC,
            phase: AFTER,
        },
    ];

    fn label(&self) -> String {
        format!("{}.{}", self.protocol, self.phase)
    }

    fn request(&self) -> LiveRequest {
        let body = LiveBody::new(None, "{}", Vec::new());
        if self.protocol == GRPC {
            let url = Url::parse("localhost:50051", Vec::new()).unwrap();
            LiveRequest::grpc(url, "test.echo.EchoService.Echo", Vec::new(), body)
        } else {
            let url = Url::parse("http://localhost/profile", Vec::new()).unwrap();
            LiveRequest::http(url, "GET", Vec::new(), body)
        }
    }

    fn response(&self) -> Option<ScriptResponse> {
        if self.phase == BEFORE {
            return None;
        }
        let headers = IndexMap::from([(
            "content-type".to_owned(),
            HeaderValue::One("application/json".into()),
        )]);
        Some(if self.protocol == GRPC {
            ScriptResponse::Grpc {
                code: 0,
                code_name: "OK".into(),
                message: String::new(),
                duration_ms: 1,
                response: Some(json!({ "text": "hello" })),
                messages: None,
                metadata: headers.clone(),
                trailers: headers,
            }
        } else {
            ScriptResponse::Http {
                code: 200,
                code_name: "OK".into(),
                message: String::new(),
                duration_ms: 1,
                body: "{}".into(),
                headers,
            }
        })
    }

    fn event(&self) -> &'static str {
        match (self.protocol, self.phase) {
            (GRPC, BEFORE) => "beforeInvoke",
            (_, BEFORE) => "prerequest",
            _ => "test",
        }
    }

    /// What the walk logged in this context.
    fn walk(&self) -> Value {
        let mut sandbox = Sandbox::new().unwrap();
        let mut store = VariableStore::new();
        let mut request = self.request();
        let response = self.response();
        let script = format!("const PACKAGES = {};\n{WALK}", json!(SANDBOX_PACKAGES));
        let mut run = ScriptRun::new(&script, &mut store, &mut request, "Surface", self.event());
        run.response = response.as_ref();
        let outcome = sandbox.run(run).unwrap();
        serde_json::from_str(&outcome.logs[0].text).unwrap()
    }
}

/// What the four walks found: each `pm` path with its kind and the contexts it exists in, and the
/// libraries, built-ins and loadable packages, which are the same in every context. Walked once
/// per test binary: the three tests share it.
fn recorded() -> &'static Value {
    static RECORD: OnceLock<Value> = OnceLock::new();
    RECORD.get_or_init(record)
}

fn record() -> Value {
    let mut surface: BTreeMap<String, (String, Vec<String>)> = BTreeMap::new();
    let mut shared = None;
    for context in Context::ALL {
        let walked = context.walk();
        for (path, kind) in walked["surface"].as_object().unwrap() {
            let kind = kind.as_str().unwrap();
            let entry = surface
                .entry(path.clone())
                .or_insert_with(|| (kind.to_owned(), Vec::new()));
            // The island's tree holds one kind per path; a path that changes kind by context
            // would need it to hold more.
            assert_eq!(
                entry.0,
                kind,
                "{path} is another kind in {}",
                context.label()
            );
            entry.1.push(context.label());
        }
        let same = (
            walked["libraries"].clone(),
            walked["builtins"].clone(),
            walked["requirable"].clone(),
        );
        if let Some(first) = &shared {
            assert_eq!(
                first,
                &same,
                "the libraries, built-ins or packages differ in {}",
                context.label()
            );
        } else {
            shared = Some(same);
        }
    }
    let (libraries, builtins, requirable) = shared.unwrap();
    let surface: serde_json::Map<String, Value> = surface
        .into_iter()
        .map(|(path, (kind, mut contexts))| {
            contexts.sort();
            (path, json!({ "kind": kind, "in": contexts }))
        })
        .collect();
    json!({
        "surface": surface,
        "libraries": sorted(&libraries),
        "builtins": sorted(&builtins),
        "requirable": requirable,
    })
}

fn sorted(section: &Value) -> Value {
    let ordered: BTreeMap<&String, &Value> = section.as_object().unwrap().iter().collect();
    json!(ordered)
}

/// One entry per line, so a blessed change reads as a short diff.
fn render(record: &Value) -> String {
    let mut out = String::from("{\n");
    let sections = record.as_object().unwrap();
    for (index, (name, section)) in sections.iter().enumerate() {
        out.push_str(&format!("  {}: ", json!(name)));
        match section {
            Value::Object(entries) => {
                out.push_str("{\n");
                let last = entries.len().saturating_sub(1);
                for (at, (key, value)) in entries.iter().enumerate() {
                    let comma = if at == last { "" } else { "," };
                    out.push_str(&format!("    {}: {value}{comma}\n", json!(key)));
                }
                out.push_str("  }");
            }
            other => out.push_str(&other.to_string()),
        }
        out.push_str(if index + 1 == sections.len() {
            "\n"
        } else {
            ",\n"
        });
    }
    out.push_str("}\n");
    out
}

/// The committed recording, rewritten first under `PREMAN_BLESS`. Once per test binary, so the
/// three tests never read a file another is writing.
fn committed() -> &'static Value {
    static COMMITTED: OnceLock<Value> = OnceLock::new();
    COMMITTED.get_or_init(|| {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(SURFACE);
        if std::env::var_os(BLESS).is_some() {
            std::fs::write(&path, render(recorded())).expect("write the surface");
        }
        serde_json::from_str(&std::fs::read_to_string(&path).expect("the committed surface"))
            .expect("the surface is JSON")
    })
}

fn assert_section(name: &str) {
    assert_eq!(
        recorded()[name],
        committed()[name],
        "the sandbox's {name} changed; run with {BLESS}=1 only when that is the point, then teach \
         the island's pmSurface.ts the change"
    );
}

#[test]
fn given_each_script_context_when_pm_is_walked_then_its_paths_are_the_recorded_surface() {
    assert_section("surface");
}

#[test]
fn given_sandbox_packages_when_each_is_required_then_every_one_loads_and_is_recorded() {
    assert_eq!(
        recorded()["requirable"],
        json!(SANDBOX_PACKAGES),
        "a sandbox package did not load"
    );
    assert_section("requirable");
}

#[test]
fn given_the_sandbox_when_its_builtins_are_walked_then_their_members_are_the_recorded_surface() {
    assert_section("builtins");
    assert_section("libraries");
}
