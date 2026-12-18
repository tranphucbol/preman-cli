//! `--proto`, `--import-path` and `--reflect`: one run's schema, read instead of or on top of what
//! each gRPC request names, and never written back (record 089).

use preman_errors::PremanError;
use preman_workspace::path;

const DESCRIPTOR_CONFLICT: &str = "--proto and --descriptor are mutually exclusive";
const DESCRIPTOR_CONFLICT_HINT: &str =
    "drop --descriptor to read the --proto file, or --proto to read the embedded descriptor";
const REFLECT_PROTO_CONFLICT: &str = "--reflect and --proto are mutually exclusive";
const REFLECT_PROTO_CONFLICT_HINT: &str =
    "drop --proto to ask the server for its schema, or --reflect to read the --proto file";
const REFLECT_DESCRIPTOR_CONFLICT: &str = "--reflect and --descriptor are mutually exclusive";
const REFLECT_DESCRIPTOR_CONFLICT_HINT: &str = "drop --descriptor to ask the server for its schema, or --reflect to read the embedded descriptor";

/// What the flags settled on, as absolute paths. The default overrides nothing.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SchemaOverride {
    /// Read in place of every gRPC request's `schema.location`, with no descriptor fallback.
    pub proto: Option<String>,
    /// Searched for imports before the roots preman derives, in the order given.
    pub import_paths: Vec<String>,
    /// Ask each call's server for its schema instead of reading what the request names.
    pub reflect: bool,
}

impl SchemaOverride {
    /// The include dirs for `spec`: the user's first, then the derived ones they do not repeat.
    pub fn include_dirs(&self, derived: Vec<String>) -> Vec<String> {
        if self.import_paths.is_empty() {
            return derived;
        }
        let mut dirs = self.import_paths.clone();
        dirs.extend(
            derived
                .into_iter()
                .filter(|d| !self.import_paths.contains(d)),
        );
        dirs
    }
}

fn absolute(raw: &str, base: &str) -> String {
    if path::is_absolute(raw) {
        path::normalize(raw)
    } else {
        path::resolve(&[base, raw])
    }
}

fn is_dir(path: &str) -> bool {
    std::path::Path::new(path).is_dir()
}

fn is_file(path: &str) -> bool {
    std::path::Path::new(path).is_file()
}

/// Settle the flags against `base`, the directory relative paths are typed from. A relative
/// `--proto` is looked for there first and then under each `--import-path`, as grpcurl names a
/// source file relative to its import paths.
pub fn resolve_schema_override(
    proto: Option<&str>,
    import_paths: &[String],
    prefer_descriptor: bool,
    reflect: bool,
    base: &str,
) -> Result<SchemaOverride, PremanError> {
    if proto.is_some() && prefer_descriptor {
        return Err(PremanError::new(DESCRIPTOR_CONFLICT).with_details([DESCRIPTOR_CONFLICT_HINT]));
    }
    if reflect && proto.is_some() {
        return Err(
            PremanError::new(REFLECT_PROTO_CONFLICT).with_details([REFLECT_PROTO_CONFLICT_HINT])
        );
    }
    if reflect && prefer_descriptor {
        return Err(PremanError::new(REFLECT_DESCRIPTOR_CONFLICT)
            .with_details([REFLECT_DESCRIPTOR_CONFLICT_HINT]));
    }
    let mut dirs = Vec::with_capacity(import_paths.len());
    for raw in import_paths {
        let dir = absolute(raw, base);
        if !is_dir(&dir) {
            return Err(
                PremanError::new(format!("--import-path is not a directory: {raw}"))
                    .with_details([format!("resolved to {dir}")]),
            );
        }
        if !dirs.contains(&dir) {
            dirs.push(dir);
        }
    }
    let proto = match proto {
        None => None,
        Some(raw) => {
            let mut tried = vec![absolute(raw, base)];
            if !path::is_absolute(raw) {
                tried.extend(dirs.iter().map(|dir| path::resolve(&[dir, raw])));
            }
            match tried.iter().find(|candidate| is_file(candidate)) {
                Some(found) => Some(found.clone()),
                None => {
                    return Err(PremanError::new(format!("--proto file not found: {raw}"))
                        .with_details(tried.iter().map(|t| format!("looked for {t}"))));
                }
            }
        }
    };
    Ok(SchemaOverride {
        proto,
        import_paths: dirs,
        reflect,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> String {
        let manifest = env!("CARGO_MANIFEST_DIR");
        path::resolve(&[manifest, "../../tests/fixtures/ws/src/main/proto"])
    }

    #[test]
    fn given_no_flags_when_resolved_then_nothing_is_overridden() {
        let settled = resolve_schema_override(None, &[], false, false, "/").unwrap_or_else(|e| {
            panic!("{}", e.message);
        });
        assert_eq!(settled, SchemaOverride::default());
        assert_eq!(settled.include_dirs(vec!["/a".into()]), ["/a"]);
    }

    #[test]
    fn given_a_relative_proto_when_resolved_then_it_is_found_under_an_import_path() {
        let root = fixture();
        let settled = resolve_schema_override(
            Some("echo/echo.proto"),
            std::slice::from_ref(&root),
            false,
            false,
            "/",
        )
        .unwrap_or_else(|e| panic!("{}", e.message));
        assert_eq!(settled.proto, Some(format!("{root}/echo/echo.proto")));
        assert_eq!(settled.import_paths, std::slice::from_ref(&root));
        assert_eq!(
            settled.include_dirs(vec!["/derived".into(), root.clone()]),
            [root, "/derived".to_owned()]
        );
    }

    #[test]
    fn given_a_relative_proto_when_resolved_then_the_base_comes_before_the_import_paths() {
        let root = fixture();
        let settled = resolve_schema_override(Some("echo/echo.proto"), &[], false, false, &root)
            .unwrap_or_else(|e| panic!("{}", e.message));
        assert_eq!(settled.proto, Some(format!("{root}/echo/echo.proto")));
    }

    #[test]
    fn given_a_proto_that_is_nowhere_when_resolved_then_every_place_looked_is_listed() {
        let root = fixture();
        let error = resolve_schema_override(
            Some("nope.proto"),
            std::slice::from_ref(&root),
            false,
            false,
            "/base",
        )
        .expect_err("no such file");
        assert_eq!(error.message, "--proto file not found: nope.proto");
        assert_eq!(
            error.details,
            [
                "looked for /base/nope.proto".to_owned(),
                format!("looked for {root}/nope.proto"),
            ]
        );
    }

    #[test]
    fn given_an_import_path_that_is_not_a_directory_when_resolved_then_it_is_named() {
        let error = resolve_schema_override(None, &["missing".into()], false, false, "/base")
            .expect_err("no such dir");
        assert_eq!(error.message, "--import-path is not a directory: missing");
        assert_eq!(error.details, ["resolved to /base/missing"]);
    }

    #[test]
    fn given_proto_and_descriptor_when_resolved_then_they_conflict() {
        let error =
            resolve_schema_override(Some("x.proto"), &[], true, false, "/").expect_err("conflict");
        assert_eq!(error.message, DESCRIPTOR_CONFLICT);
        assert_eq!(error.details, [DESCRIPTOR_CONFLICT_HINT]);
    }

    #[test]
    fn given_reflect_and_proto_when_resolved_then_they_conflict() {
        let error =
            resolve_schema_override(Some("x.proto"), &[], false, true, "/").expect_err("conflict");
        assert_eq!(error.message, REFLECT_PROTO_CONFLICT);
        assert_eq!(error.details, [REFLECT_PROTO_CONFLICT_HINT]);
    }

    #[test]
    fn given_reflect_and_descriptor_when_resolved_then_they_conflict() {
        let error = resolve_schema_override(None, &[], true, true, "/").expect_err("conflict");
        assert_eq!(error.message, REFLECT_DESCRIPTOR_CONFLICT);
        assert_eq!(error.details, [REFLECT_DESCRIPTOR_CONFLICT_HINT]);
    }

    #[test]
    fn given_reflect_alone_when_resolved_then_it_is_kept() {
        let settled = resolve_schema_override(None, &[], false, true, "/")
            .unwrap_or_else(|e| panic!("{}", e.message));
        assert!(settled.reflect);
        assert_eq!(settled.proto, None);
    }
}
