//! Persistent editable drawings for the independent headless MCP service.
//!
//! Module layout (each file is one concern; this root keeps only the routing hooks):
//! - persistence: on-disk record, baselines, conflict detection and recovery, the
//!   one save/commit path, and preview invalidation.
//! - lifecycle: opening/creating/importing drawings, adoption and project-name
//!   claims, metadata changes on reopen, and the read-side catalogue tools.
//! - script_tx: script runs as transactions (journalled sidecars, crash recovery).
//! - service_calls: service-level script runs and the crtalo.<name> functions.
//! - script_jobs: background script runs (`background: true`): their job record, the busy refusal
//!   of writes while one runs, cancellation, and the one save at the end.
//! - service_jobs: the crtalo.jobs.* functions (start, cancel, list background script jobs).
//! - service_recipes: saved script recipes (crtalo.recipes.*) and `script {recipe, params}`.
//! - export_orch: still and video exports of a drawing at one revision.
//! - dispatch: the tool_as routing table and the shared one-drawing call path.
//! - preview: dry-run previews of one edit and their token-bound apply.
//! - tests / project_tests: service-level integration tests.
//!
//! Concurrency contract: the catalogue lock (Service::catalogue_lock) serializes only
//! catalogue publication (adopting a project file, claiming a project name until its
//! location is written). Everything else takes the drawing's own lock
//! (Service::drawing_lock) plus the document file lock, so unrelated drawings are
//! edited, scripted, rendered and exported in parallel while one drawing's operations
//! stay serialized and revision-checked. See docs/features/storage.md.

// This file is included from service.rs with an explicit #[path], so its submodules
// name their files explicitly too.
#[path = "headless/dispatch.rs"]
mod dispatch;
#[path = "headless/document_stage.rs"]
mod document_stage;
#[path = "headless/document_tickets.rs"]
mod document_tickets;
#[path = "headless/export_orch.rs"]
mod export_orch;
#[path = "headless/leases.rs"]
mod leases;
#[path = "headless/lifecycle.rs"]
mod lifecycle;
#[path = "headless/merge.rs"]
mod merge;
#[path = "headless/pause.rs"]
mod pause;
#[path = "headless/persistence.rs"]
mod persistence;
#[path = "headless/preview.rs"]
mod preview;
#[path = "headless/script_jobs.rs"]
mod script_jobs;
#[path = "headless/script_tx.rs"]
mod script_tx;
#[path = "headless/service_calls.rs"]
mod service_calls;
#[path = "headless/service_documents.rs"]
mod service_documents;
#[path = "headless/service_jobs.rs"]
mod service_jobs;
#[path = "headless/service_recipes.rs"]
mod service_recipes;
#[path = "headless/service_share.rs"]
mod service_share;
#[path = "headless/service_styles.rs"]
mod service_styles;
#[path = "headless/service_templates.rs"]
mod service_templates;
#[path = "headless/window_leases.rs"]
pub(crate) mod window_leases;
#[path = "headless/workspace.rs"]
mod workspace;

#[cfg(test)]
#[path = "headless/components_tests.rs"]
mod components_tests;
#[cfg(test)]
#[path = "headless/functions_tests.rs"]
mod functions_tests;
#[cfg(test)]
#[path = "headless/pause_tests.rs"]
mod pause_tests;
#[cfg(test)]
#[path = "headless/preview_tests.rs"]
mod preview_tests;
#[cfg(test)]
#[path = "headless/project_tests.rs"]
mod project_tests;
#[cfg(test)]
#[path = "headless/read_revision_tests.rs"]
mod read_revision_tests;
#[cfg(test)]
#[path = "headless/script_args_tests.rs"]
mod script_args_tests;
#[cfg(test)]
#[path = "headless/script_jobs_tests.rs"]
mod script_jobs_tests;
#[cfg(test)]
#[path = "headless/service_documents_tests.rs"]
mod service_documents_tests;
#[cfg(test)]
#[path = "headless/service_recipes_tests.rs"]
mod service_recipes_tests;
#[cfg(test)]
#[path = "headless/service_styles_tests.rs"]
mod service_styles_tests;
#[cfg(test)]
#[path = "headless/service_templates_tests.rs"]
mod service_templates_tests;
#[cfg(test)]
#[path = "headless/service_tests.rs"]
mod service_tests;
#[cfg(test)]
#[path = "headless/share_script_tests.rs"]
mod share_script_tests;
#[cfg(test)]
#[path = "headless/tests.rs"]
mod tests;
#[cfg(test)]
#[path = "headless/workspace_tests.rs"]
mod workspace_tests;

pub(super) use dispatch::tool_as;
pub(super) use lifecycle::{claim_project_location, private_folders};
pub(super) use workspace::sweep_all as sweep_workspaces;

#[cfg(test)]
pub(super) use dispatch::tool;

#[cfg(test)]
#[path = "headless/merge_tests.rs"]
mod merge_tests;
