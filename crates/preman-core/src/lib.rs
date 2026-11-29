//! The declared public surface of the engine, the Rust counterpart of `packages/core/src/index.ts`; anything not re-exported here is an implementation detail.

// errors.ts
pub use preman_errors::{Exit, PremanError};

// workspace/discover.ts
pub use preman_workspace::port::discover::{Workspace, find_workspace, require_workspace};

// workspace/collections.ts
pub use preman_workspace::port::collections::{
    RequestEntry, RequestGroup, RunTarget, list_groups, list_requests, target_label, target_labels,
};

// workspace/environments.ts
pub use preman_workspace::port::environments::EnvironmentEntry;

// runner.ts
pub use preman_runner::outcome::{GroupRunItem, GroupRunOutcome, RunOutcome};
pub use preman_runner::runner::{RunOptions, run_group, run_request};

// api/run.ts
pub use preman_runner::run::{RunSelectionArgs, RunSelectionResult, run_selection};

// api/select.ts
pub use preman_api::select::{FAIL_ON_AMBIGUITY, FailOnAmbiguity, SelectionPort};

// api/inspect.ts
pub use preman_api::inspect::{
    SnapshotEnvironment, SnapshotRequest, WorkspaceSnapshot, describe_workspace,
};

// api/catalog.ts
pub use preman_api::catalog::{
    Catalog, CatalogNode, NodeKind, Protocol, build_catalog, refresh_catalog,
};

// api/watch.ts
pub use preman_api::watch::{WorkspaceWatch, watch_workspace};

// api/mutate.ts
pub use preman_api::mutate::{
    FieldEdit, RequestKind, create_collection, create_environment_file, create_folder,
    create_request_file, delete_node, duplicate_environment_file, duplicate_request_file,
    edit_definition_file, edit_request_file, move_node, rename_node, reorder_siblings,
    replace_file_text, write_request_file,
};

// api/import.ts
pub use preman_api::import::{PlanImportArgs, apply_import_plan, plan_import};

// import/plan.ts
pub use preman_api::import::ImportPlan;
pub use preman_import::port::plan::DroppedFlag;

// command/format.ts
pub use preman_api::command::format::CommandFormat;

// api/command.ts
pub use preman_api::command::{
    CopySelectionArgs, CopySelectionResult, PlanCommandArgs, copy_selection, plan_command,
};

// command/plan.ts
pub use preman_api::command::plan::{CommandPlan, Revealed, Unexpressed};

// api/events.ts
pub use preman_runner::events::{
    HeaderPairs, RunEvent, RunEventSink, SentRequest, flatten_headers,
};

// api/bodies.ts
pub use preman_runner::bodies::{BodyHead, BodyMatch, BodyStore, BodyWindow};
pub use preman_runner::events::ResponseBody;

// api/environments.ts
pub use preman_api::environments::{
    EnvironmentView, EnvironmentWrite, read_environment, select_environment,
    write_environment_value,
};

// api/variables.ts
pub use preman_api::variables::{
    VariableBinding, VariableLayer, VariableView, read_variables, write_collection_variable,
};

// api/preview.ts
pub use preman_api::variables::{TextPreview, preview_text};

// api/lint.ts
pub use preman_api::lint::{
    LintFinding, LintReport, LintSeverity, LintedRequest, lint_workspace, rules,
};

// api/specs.ts
pub use preman_api::specs::{
    DeclaredSpec, LinkAction, LinkOverride, PlanOptions, PlannedLink, PlannedSpec, SpecPlan,
    SpecsView, apply_spec_plan, collect_proto_files, describe_specs, is_proto_file, link_checkout,
    plan_spec_conversion, plan_specs, remove_spec,
};

// workspace/links.ts
pub use preman_workspace::port::links::{
    DEFAULT_SHARED_PROTO_ROOT, SHARED_PROTO_ROOT_ENV, SharedLink, shared_proto_root,
};

// api/migrate.ts
pub use preman_api::migrate::{
    MigrateArgs, MigrationOutcome, list_cloud_workspaces, migrate_cloud_workspace,
};

// postman/model.ts
pub use preman_api::migrate::CloudWorkspaceView;

// postman/plan.ts
pub use preman_postman::port::convert::SkippedItem;

// postman/progress.ts
pub use preman_postman::port::progress::{MigrationPhase, MigrationProgress, MigrationReporter};

// vars/store.ts
pub use preman_vars::port::store::Scope;

// report/json.ts
pub use preman_report::{to_group_json_report, to_json_report};

// report/junit.ts
pub use preman_report::{RunReport, to_junit_report};
