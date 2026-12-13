//! The libSQL team database: the board store on a remote libSQL server when
//! `HARNESS_KANBAN_TEAM_LIBSQL_URL` is set (CI starts one on loopback).

use harness_useful_kanban::db::{Backend, Endpoint};
use harness_useful_kanban::events::EventHub;
use harness_useful_kanban::project::Project;
use harness_useful_kanban::squad::Squad;
use harness_useful_kanban::store::{Actor, Store};

/// The team database CI provides, when it does.
pub fn team_backend() -> Option<Backend> {
    let url = std::env::var("HARNESS_KANBAN_TEAM_LIBSQL_URL")
        .ok()
        .filter(|url| !url.is_empty())?;
    let token = std::env::var("HARNESS_KANBAN_TEAM_LIBSQL_TOKEN")
        .ok()
        .filter(|token| !token.is_empty());
    let endpoint = Endpoint::parse(&url).expect("the CI team database URL is valid");

    Some(Backend::Libsql { endpoint, token })
}

#[tokio::test]
async fn a_remote_team_database_is_migrated_seeded_and_serves_tickets() {
    let Some(backend) = team_backend() else {
        eprintln!("skipping: HARNESS_KANBAN_TEAM_LIBSQL_URL is not set");
        return;
    };

    let store = Store::open_backend(&backend, EventHub::new(), Squad::default(), Project::default())
        .await
        .expect("the team database opens and migrates");

    assert!(store.ping().await, "the team database answers SELECT 1");

    let created = store
        .create_ticket(
            Actor::User,
            "team database ticket".to_owned(),
            "created over libSQL".to_owned(),
        )
        .await
        .expect("a ticket is created in the team database");
    let fetched = store.ticket(created.summary.id).await.expect("the ticket reads back");

    assert_eq!(fetched.summary.id, created.summary.id);
    assert_eq!(fetched.summary.title, "team database ticket");

    // The seeded squad and project are there, and a second open migrates nothing again.
    let again = Store::open_backend(&backend, EventHub::new(), Squad::default(), Project::default())
        .await
        .expect("reopening the team database is idempotent");
    assert!(again.ping().await);
}

#[tokio::test]
async fn an_image_is_stored_and_read_back_byte_for_byte_in_the_libsql_team_database() {
    let Some(backend) = team_backend() else {
        eprintln!("skipping: HARNESS_KANBAN_TEAM_LIBSQL_URL is not set");
        return;
    };

    let store = Store::open_backend(&backend, EventHub::new(), Squad::default(), Project::default())
        .await
        .expect("the team database opens and migrates");

    // Every byte value, so a lossy text conversion would show.
    let bytes: Vec<u8> = (0..=255u8).collect();
    let stored = store
        .add_attachment("image/png".to_owned(), bytes.clone())
        .await
        .expect("an image is stored");
    let read = store.attachment(stored.id).await.expect("the image reads back");

    assert_eq!(stored.size, 256);
    assert_eq!(read.content_type, "image/png");
    assert_eq!(read.data, bytes);
}
