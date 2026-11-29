//! Names every item `preman_core` declares, in `src/lib.rs` order, so dropping one from the
//! surface fails to compile rather than going unnoticed.

use std::time::Duration;

macro_rules! names {
    (fns: [$($f:ident),* $(,)?] types: [$($t:ty),* $(,)?]) => {
        $( let _ = preman_core::$f; )*
        $( let _: Option<$t> = None; )*
    };
}

/// `watch_workspace` takes its callbacks as `impl Fn`, so it can only be named by calling it.
#[allow(dead_code)]
fn watch(root: &str) -> preman_core::WorkspaceWatch {
    preman_core::watch_workspace(root, &[], Duration::ZERO, |_| {}, |_| {})
}

#[test]
fn given_the_engine_surface_when_compiled_then_every_declared_item_resolves() {
    let _ = preman_core::FAIL_ON_AMBIGUITY;
    let _ = preman_core::rules::SHAPE;
    let _ = preman_core::DEFAULT_SHARED_PROTO_ROOT;
    let _ = preman_core::SHARED_PROTO_ROOT_ENV;
    let _: Option<&dyn preman_core::SelectionPort> = None;
    let _: Option<&dyn preman_core::RunEventSink> = None;

    names! {
        fns: [
            // errors.ts, workspace/discover.ts, workspace/collections.ts
            find_workspace, require_workspace,
            list_groups, list_requests, target_label, target_labels,
            // runner.ts, api/run.ts, api/inspect.ts, api/catalog.ts
            run_group, run_request,
            run_selection,
            describe_workspace,
            build_catalog, refresh_catalog,
            // api/mutate.ts
            create_collection, create_environment_file, create_folder, create_request_file,
            delete_node, duplicate_environment_file, duplicate_request_file, edit_definition_file,
            edit_request_file, move_node, rename_node, reorder_siblings, replace_file_text,
            write_request_file,
            // api/import.ts, api/command.ts, api/events.ts
            apply_import_plan, plan_import,
            copy_selection, plan_command,
            flatten_headers,
            // api/environments.ts, api/variables.ts, api/preview.ts, api/lint.ts
            read_environment, select_environment, write_environment_value,
            read_variables, write_collection_variable,
            preview_text,
            lint_workspace,
            // api/specs.ts, workspace/links.ts, api/migrate.ts
            apply_spec_plan, collect_proto_files, describe_specs, is_proto_file, link_checkout,
            plan_spec_conversion, plan_specs, remove_spec,
            shared_proto_root,
            list_cloud_workspaces, migrate_cloud_workspace,
            // report/json.ts, report/junit.ts
            to_group_json_report, to_json_report,
            to_junit_report,
        ]
        types: [
            preman_core::Exit, preman_core::PremanError,
            preman_core::Workspace,
            preman_core::RequestEntry, preman_core::RequestGroup, preman_core::RunTarget,
            preman_core::EnvironmentEntry,
            preman_core::GroupRunItem, preman_core::GroupRunOutcome, preman_core::RunOptions,
            preman_core::RunOutcome,
            preman_core::RunSelectionArgs, preman_core::RunSelectionResult,
            preman_core::FailOnAmbiguity,
            preman_core::SnapshotEnvironment, preman_core::SnapshotRequest,
            preman_core::WorkspaceSnapshot,
            preman_core::Catalog, preman_core::CatalogNode, preman_core::NodeKind,
            preman_core::Protocol,
            preman_core::WorkspaceWatch,
            preman_core::FieldEdit, preman_core::RequestKind,
            preman_core::PlanImportArgs,
            preman_core::ImportPlan, preman_core::DroppedFlag,
            preman_core::CommandFormat,
            preman_core::CopySelectionArgs, preman_core::CopySelectionResult,
            preman_core::PlanCommandArgs,
            preman_core::CommandPlan, preman_core::Revealed, preman_core::Unexpressed,
            preman_core::HeaderPairs, preman_core::RunEvent, preman_core::SentRequest,
            preman_core::BodyHead, preman_core::BodyMatch, preman_core::BodyStore,
            preman_core::BodyWindow, preman_core::ResponseBody,
            preman_core::EnvironmentView, preman_core::EnvironmentWrite,
            preman_core::VariableBinding, preman_core::VariableLayer, preman_core::VariableView,
            preman_core::TextPreview,
            preman_core::LintFinding, preman_core::LintReport, preman_core::LintSeverity,
            preman_core::LintedRequest,
            preman_core::DeclaredSpec, preman_core::LinkAction, preman_core::LinkOverride,
            preman_core::PlanOptions, preman_core::PlannedLink, preman_core::PlannedSpec,
            preman_core::SpecPlan, preman_core::SpecsView,
            preman_core::SharedLink,
            preman_core::MigrateArgs, preman_core::MigrationOutcome,
            preman_core::CloudWorkspaceView,
            preman_core::SkippedItem,
            preman_core::MigrationPhase, preman_core::MigrationProgress,
            preman_core::MigrationReporter,
            preman_core::Scope,
            preman_core::RunReport,
        ]
    }
}
