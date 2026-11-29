//! The declared public surface of the engine, the Rust counterpart of `packages/core/src/index.ts`; anything not re-exported here is an implementation detail.

// errors.ts
pub use core_errors_rs::{Exit, PremanError};

// workspace/discover.ts
pub use core_workspace_rs::port::discover::{Workspace, find_workspace, require_workspace};

// workspace/collections.ts
pub use core_workspace_rs::port::collections::{
    RequestEntry, RequestGroup, RunTarget, list_groups, list_requests, target_label, target_labels,
};

// workspace/environments.ts
pub use core_workspace_rs::port::environments::EnvironmentEntry;

// runner.ts
pub use core_runner_rs::outcome::{GroupRunItem, GroupRunOutcome, RunOutcome};
pub use core_runner_rs::runner::{RunOptions, run_group, run_request};

// api/run.ts
pub use core_runner_rs::run::{RunSelectionArgs, RunSelectionResult, run_selection};

// api/select.ts
pub use core_api_rs::select::{FAIL_ON_AMBIGUITY, FailOnAmbiguity, SelectionPort};

// api/inspect.ts
pub use core_api_rs::inspect::{
    SnapshotEnvironment, SnapshotRequest, WorkspaceSnapshot, describe_workspace,
};

// api/catalog.ts
pub use core_api_rs::catalog::{
    Catalog, CatalogNode, NodeKind, Protocol, build_catalog, refresh_catalog,
};

// api/watch.ts
pub use core_api_rs::watch::{WorkspaceWatch, watch_workspace};

// api/mutate.ts
pub use core_api_rs::mutate::{
    FieldEdit, RequestKind, create_collection, create_environment_file, create_folder,
    create_request_file, delete_node, duplicate_environment_file, duplicate_request_file,
    edit_definition_file, edit_request_file, move_node, rename_node, reorder_siblings,
    replace_file_text, write_request_file,
};

// api/import.ts
pub use core_api_rs::import::{PlanImportArgs, apply_import_plan, plan_import};

// import/plan.ts
pub use core_api_rs::import::ImportPlan;
pub use core_import_rs::port::plan::DroppedFlag;

// command/format.ts
pub use core_api_rs::command::format::CommandFormat;

// api/command.ts
pub use core_api_rs::command::{
    CopySelectionArgs, CopySelectionResult, PlanCommandArgs, copy_selection, plan_command,
};

// command/plan.ts
pub use core_api_rs::command::plan::{CommandPlan, Revealed, Unexpressed};

// api/events.ts
pub use core_runner_rs::events::{
    HeaderPairs, RunEvent, RunEventSink, SentRequest, flatten_headers,
};

// api/bodies.ts
pub use core_runner_rs::bodies::{BodyHead, BodyMatch, BodyStore, BodyWindow};
pub use core_runner_rs::events::ResponseBody;

// api/environments.ts
pub use core_api_rs::environments::{
    EnvironmentView, EnvironmentWrite, read_environment, select_environment,
    write_environment_value,
};

// api/variables.ts
pub use core_api_rs::variables::{
    VariableBinding, VariableLayer, VariableView, read_variables, write_collection_variable,
};

// api/preview.ts
pub use core_api_rs::variables::{TextPreview, preview_text};

// api/lint.ts
pub use core_api_rs::lint::{
    LintFinding, LintReport, LintSeverity, LintedRequest, lint_workspace, rules,
};

// api/specs.ts
pub use core_api_rs::specs::{
    DeclaredSpec, LinkAction, LinkOverride, PlanOptions, PlannedLink, PlannedSpec, SpecPlan,
    SpecsView, apply_spec_plan, collect_proto_files, describe_specs, is_proto_file, link_checkout,
    plan_spec_conversion, plan_specs, remove_spec,
};

// workspace/links.ts
pub use core_workspace_rs::port::links::{
    DEFAULT_SHARED_PROTO_ROOT, SHARED_PROTO_ROOT_ENV, SharedLink, shared_proto_root,
};

// api/migrate.ts
pub use core_api_rs::migrate::{
    MigrateArgs, MigrationOutcome, list_cloud_workspaces, migrate_cloud_workspace,
};

// postman/model.ts
pub use core_api_rs::migrate::CloudWorkspaceView;

// postman/plan.ts
pub use core_postman_rs::port::convert::SkippedItem;

// postman/progress.ts
pub use core_postman_rs::port::progress::{MigrationPhase, MigrationProgress, MigrationReporter};

// vars/store.ts
pub use core_vars_rs::port::store::Scope;

// report/json.ts
pub use core_report_rs::{to_group_json_report, to_json_report};

// report/junit.ts
pub use core_report_rs::{RunReport, to_junit_report};
