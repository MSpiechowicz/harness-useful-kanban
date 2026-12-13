//! Project updates: the one transaction behind `replace_project` and `replace_project_by_id`.

use serde_json::json;

use super::StoreError;
use super::activity::{self, Actor, NewActivity};
use crate::db::{Connection, TransactionBehavior};
use crate::events::EventHub;
use crate::model::{ActivityEvent, now_millis};
use crate::params;
use crate::project::Project;

/// Refuses a `name` another project (not `except`) has: names are unique.
pub(super) fn require_free_name(conn: &Connection, name: &str, except: Option<i64>) -> Result<(), StoreError> {
    let taken: i64 = conn.query_row(
        "SELECT COUNT(*) FROM projects WHERE name = ?1 AND id <> ?2",
        params![name, except.unwrap_or(0)],
        |row| row.get(0),
    )?;

    if taken > 0 {
        return Err(StoreError::Conflict(format!("a project named `{name}` exists already")));
    }

    Ok(())
}

/// Replaces project `id` (the default project when none is given) with `project`, and logs `project.updated` with
/// the fields that changed. `keeps_name` leaves the stored name alone. A database with no project at all gets the
/// default one created instead.
pub(super) fn replace(
    conn: &mut Connection,
    hub: &EventHub,
    actor: Actor,
    id: Option<i64>,
    mut project: Project,
    keeps_name: bool,
) -> Result<Project, StoreError> {
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;

    let previous = match id {
        Some(id) => Some(Project::load_by_id(&tx, id)?.ok_or(StoreError::NotFound)?),
        None => Project::load_all(&tx)?.into_iter().next(),
    };

    let (id, changed) = match previous {
        Some(previous) => {
            if keeps_name {
                project.name = previous.name.clone();
            }

            require_free_name(&tx, &project.name, Some(previous.id))?;
            Project::update(&tx, previous.id, &project)?;

            (previous.id, changed_fields(&previous, &project))
        }
        None => {
            require_free_name(&tx, &project.name, None)?;

            (Project::insert(&tx, &project)?, vec!["name", "repo", "forge"])
        }
    };

    let activity = activity::insert(
        &tx,
        now_millis(),
        &NewActivity {
            actor,
            ticket_id: None,
            kind: "project.updated",
            station: None,
            round: None,
            summary: format!("The project `{}` was updated", project.name),
            data: json!({ "id": id, "name": project.name, "changed": changed }),
        },
    )?;

    tx.commit()?;

    hub.publish(ActivityEvent { activity, ticket: None });

    Project::load_by_id(conn, id)?.ok_or(StoreError::NotFound)
}

/// The names of the fields that differ between the project as it was and as it is now.
fn changed_fields(previous: &Project, project: &Project) -> Vec<&'static str> {
    let mut changed = Vec::new();

    if previous.name != project.name {
        changed.push("name");
    }

    if previous.repo != project.repo {
        changed.push("repo");
    }

    if previous.base_ref != project.base_ref {
        changed.push("base_ref");
    }

    if previous.remote != project.remote {
        changed.push("remote");
    }

    if previous.base_branch != project.base_branch {
        changed.push("base_branch");
    }

    if previous.secrets != project.secrets {
        changed.push("secrets");
    }

    if previous.forge != project.forge {
        changed.push("forge");
    }

    changed
}
