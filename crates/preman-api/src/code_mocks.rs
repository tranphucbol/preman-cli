//! Postman 12's code mocks (record 126) as the command line, the desktop and lint read them: the
//! workspace's mocks, which one a name means, and what in each preman cannot run.

use preman_errors::{Exit, PremanError};
use preman_scripts::modules::mock_can_require;
use preman_workspace::discover::{Workspace, require_workspace};
use preman_workspace::mocks::{CodeMock, MockProblem, MockProblemKind, RequireSite, code_mocks};
use serde::Serialize;

use crate::lint::{LintFinding, LintSeverity, rules};

/// The conditions a scenario may carry that preman applies before the handler runs.
pub const KNOWN_CONDITIONS: [&str; 4] = ["latency", "rate_limit", "chaos", "error"];

/// One code mock, with what keeps it from running in preman.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MockSummary {
    #[serde(flatten)]
    pub mock: CodeMock,
    /// The `require` calls preman has no module for: while there is one, the mock needs Node.
    pub needs_node: Vec<RequireSite>,
    /// Condition names a scenario carries that preman does not apply, as `scenario.condition`.
    pub unknown_conditions: Vec<String>,
}

impl MockSummary {
    pub fn runnable(&self) -> bool {
        self.needs_node.is_empty() && !self.mock.default_scenario().missing
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct MockReport {
    pub root: String,
    pub mocks: Vec<MockSummary>,
    pub problems: Vec<MockProblem>,
}

pub fn list_code_mocks(dir: &str) -> Result<MockReport, PremanError> {
    report_of(&require_workspace(dir)?)
}

pub fn report_of(ws: &Workspace) -> Result<MockReport, PremanError> {
    let listing = code_mocks(ws)?;
    Ok(MockReport {
        root: ws.root.clone(),
        mocks: listing.mocks.into_iter().map(summarise).collect(),
        problems: listing.problems,
    })
}

pub fn summarise(mock: CodeMock) -> MockSummary {
    let needs_node = mock
        .requires
        .iter()
        .filter(|site| !mock_can_require(&site.module))
        .cloned()
        .collect();
    let unknown_conditions = mock
        .scenarios
        .iter()
        .flat_map(|scenario| {
            scenario
                .conditions
                .as_object()
                .into_iter()
                .flat_map(|map| map.keys())
                .filter(|key| !KNOWN_CONDITIONS.contains(&key.as_str()))
                .map(|key| format!("{}.{key}", scenario.name))
        })
        .collect();
    MockSummary {
        mock,
        needs_node,
        unknown_conditions,
    }
}

/// The mock `name` means: its slug (or folder name when it has none), else its folder's name,
/// else the title in its manifest. More than one at the same step is an error that lists them.
pub fn find_code_mock(report: &MockReport, name: &str) -> Result<MockSummary, PremanError> {
    if let Some(found) = match_code_mock(report, name)? {
        return Ok(found);
    }
    let known = if report.mocks.is_empty() {
        "this workspace has no code mocks under postman/mocks".to_string()
    } else {
        format!(
            "code mocks: {}",
            report
                .mocks
                .iter()
                .map(|m| m.mock.name.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        )
    };
    Err(PremanError::new(format!("no code mock named \"{name}\""))
        .with_exit_code(Exit::Cli)
        .with_details([known]))
}

/// [`find_code_mock`] without the error when nothing matches: `preman mock <name>` falls back to
/// requests by that name.
pub fn match_code_mock(
    report: &MockReport,
    name: &str,
) -> Result<Option<MockSummary>, PremanError> {
    let steps: [&dyn Fn(&MockSummary) -> bool; 3] = [
        &|m| m.mock.name == name,
        &|m| folder_name(&m.mock) == name,
        &|m| m.mock.title == name,
    ];
    for matches in steps {
        let found: Vec<&MockSummary> = report.mocks.iter().filter(|m| matches(m)).collect();
        match found.as_slice() {
            [] => {}
            [one] => return Ok(Some((*one).clone())),
            many => {
                let details = std::iter::once("candidates:".to_string())
                    .chain(many.iter().map(|m| format!("  {}", m.mock.folder)));
                return Err(PremanError::new(format!("mock \"{name}\" is ambiguous"))
                    .with_exit_code(Exit::Cli)
                    .with_details(details));
            }
        }
    }
    Ok(None)
}

fn folder_name(mock: &CodeMock) -> &str {
    mock.folder.rsplit('/').next().unwrap_or(&mock.folder)
}

/// The workspace-level lint findings of its code mocks.
pub fn lint_code_mocks(report: &MockReport) -> Vec<LintFinding> {
    let mut out = Vec::new();
    for problem in &report.problems {
        out.push(match problem.kind {
            MockProblemKind::Legacy => LintFinding::workspace(
                rules::MOCK_LEGACY,
                LintSeverity::Warning,
                format!("{} is {}", problem.file, problem.message),
                "open the workspace in Postman 12 once; it moves the mock into a folder",
            ),
            MockProblemKind::Manifest => LintFinding::workspace(
                rules::MOCK_MANIFEST,
                LintSeverity::Error,
                format!("{}: {}", problem.file, problem.message),
                "give the manifest a `name`, as Postman writes it",
            ),
        });
    }
    for summary in &report.mocks {
        let mock = &summary.mock;
        for site in &summary.needs_node {
            out.push(LintFinding::workspace(
                rules::MOCK_NEEDS_NODE,
                LintSeverity::Warning,
                format!(
                    "mock \"{}\" needs Node: require(\"{}\") at {}:{}",
                    mock.name, site.module, site.file, site.line
                ),
                "run this mock in Postman, or use a module preman has (see `preman mock --help`)",
            ));
        }
        for key in &mock.ignored {
            out.push(LintFinding::workspace(
                rules::MOCK_IGNORED,
                LintSeverity::Warning,
                format!(
                    "mock \"{}\" sets `{key}`, which preman does not apply",
                    mock.name
                ),
                "the mock answers every call from its script in preman",
            ));
        }
        for condition in &summary.unknown_conditions {
            out.push(LintFinding::workspace(
                rules::MOCK_CONDITION_UNKNOWN,
                LintSeverity::Warning,
                format!(
                    "mock \"{}\" has a condition `{condition}` that neither Postman nor preman knows",
                    mock.name
                ),
                format!(
                    "use one of {} or remove it",
                    KNOWN_CONDITIONS.join(", ")
                ),
            ));
        }
        for warning in &mock.warnings {
            out.push(LintFinding::workspace(
                rules::MOCK_MANIFEST,
                LintSeverity::Warning,
                format!("mock \"{}\": {warning}", mock.name),
                format!("correct {}", mock.manifest),
            ));
        }
    }
    out
}
