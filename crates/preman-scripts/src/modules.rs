//! Port of `scripts/modules.ts` and `scripts/module-names.ts`: what `require` may load.
//!
//! The modules are browser bundles of the versions `packages/core` pins, made by `js/build.ts`
//! and compiled into the binary; Rust evaluates one the first time a script asks for it.

use preman_errors::{Exit, PremanError};

/// `SANDBOX_PACKAGES`: the names a script may `require`, in the order the error lists them.
pub const SANDBOX_PACKAGES: [&str; 12] = [
    "ajv",
    "atob",
    "btoa",
    "chai",
    "cheerio",
    "crypto-js",
    "csv-parse/lib/sync",
    "lodash",
    "moment",
    "tv4",
    "uuid",
    "xml2js",
];

/// Node's modules a code mock may `require` (record 126), as preman's own facades of them; the
/// `node:` prefix is accepted too. Anything else a mock asks for needs Node.
pub const MOCK_NODE_MODULES: [&str; 10] = [
    "assert",
    "buffer",
    "crypto",
    "events",
    "http",
    "path",
    "querystring",
    "timers",
    "url",
    "util",
];

pub const NODE_PREFIX: &str = "node:";

/// Whether a code mock's `require(name)` resolves in preman: a Node facade or a bundled package.
pub fn mock_can_require(name: &str) -> bool {
    let bare = name.strip_prefix(NODE_PREFIX).unwrap_or(name);
    MOCK_NODE_MODULES.contains(&bare) || SANDBOX_PACKAGES.contains(&name)
}

/// One bundled module: the name `require` takes and the factory source.
pub struct Bundle {
    pub name: &'static str,
    pub source: &'static str,
}

/// The bundles, by the name `require` takes. `chai` is preman's `expect.ts` with chai inside.
pub const BUNDLES: [Bundle; 12] = [
    Bundle {
        name: "ajv",
        source: include_str!("js/ajv.js"),
    },
    Bundle {
        name: "atob",
        source: include_str!("js/atob.js"),
    },
    Bundle {
        name: "btoa",
        source: include_str!("js/btoa.js"),
    },
    Bundle {
        name: "chai",
        source: include_str!("js/chai.js"),
    },
    Bundle {
        name: "cheerio",
        source: include_str!("js/cheerio.js"),
    },
    Bundle {
        name: "crypto-js",
        source: include_str!("js/crypto-js.js"),
    },
    // `SANDBOX_ALIASES`: csv-parse 5 moved the sync API; scripts keep the Postman path.
    Bundle {
        name: "csv-parse/lib/sync",
        source: include_str!("js/csv-parse.js"),
    },
    Bundle {
        name: "lodash",
        source: include_str!("js/lodash.js"),
    },
    Bundle {
        name: "moment",
        source: include_str!("js/moment.js"),
    },
    Bundle {
        name: "tv4",
        source: include_str!("js/tv4.js"),
    },
    Bundle {
        name: "uuid",
        source: include_str!("js/uuid.js"),
    },
    Bundle {
        name: "xml2js",
        source: include_str!("js/xml2js.js"),
    },
];

/// The pm shim (`js/pm.ts`).
pub const PM_SOURCE: &str = include_str!("js/pm.js");

/// The Node facade a code mock runs on (`js/mock.ts`, record 126).
pub const MOCK_SOURCE: &str = include_str!("js/mock.js");

/// What a code mock's `require` says about a module it cannot load.
pub fn mock_cannot_require(name: &str) -> String {
    format!(
        "require(\"{name}\") needs Node: preman's code mocks load {} and {}",
        MOCK_NODE_MODULES.join(", "),
        SANDBOX_PACKAGES.join(", ")
    )
}

/// `vars/dynamic/index.ts` with faker inside, for [`crate::faker::FakerSource`].
pub const DYNAMIC_SOURCE: &str = include_str!("js/dynamic.js");

/// The bundle `require(name)` loads, or the TypeScript's error for a name it refuses.
/// `name` is `None` when the script passed something other than a string.
pub fn bundle_for(name: Option<&str>) -> Result<&'static Bundle, PremanError> {
    let found = name.and_then(|n| BUNDLES.iter().find(|b| b.name == n));
    found.ok_or_else(|| {
        let what = name.map_or_else(
            || "without a module name".to_string(),
            |n| format!("\"{n}\""),
        );
        PremanError::new(format!("sandbox require() cannot load {what}"))
            .with_exit_code(Exit::Cli)
            .with_details([format!(
                "available modules: {}",
                SANDBOX_PACKAGES.join(", ")
            )])
    })
}

/// A bundle that failed to evaluate: `sandbox module "x" could not be loaded`.
pub fn load_failure(name: &str, message: &str) -> PremanError {
    PremanError::new(format!("sandbox module \"{name}\" could not be loaded"))
        .with_details([message.to_string()])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn given_disallowed_names_when_required_then_errors_list_modules() {
        let fs = bundle_for(Some("fs")).err().unwrap();
        assert_eq!(fs.message, "sandbox require() cannot load \"fs\"");
        assert_eq!(fs.exit_code, Exit::Cli);
        assert!(fs.details[0].contains("lodash"));
        assert_eq!(
            bundle_for(Some("./helper.js")).err().unwrap().message,
            "sandbox require() cannot load \"./helper.js\""
        );
        assert_eq!(
            bundle_for(None).err().unwrap().message,
            "sandbox require() cannot load without a module name"
        );
        assert_eq!(
            bundle_for(Some("node:fs")).err().unwrap().exit_code,
            Exit::Cli
        );
    }

    #[test]
    fn given_every_package_when_looked_up_then_bundled() {
        for name in SANDBOX_PACKAGES {
            assert!(bundle_for(Some(name)).is_ok(), "{name}");
        }
    }
}
