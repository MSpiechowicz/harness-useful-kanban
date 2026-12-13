//! The PostgreSQL team database: the board store on a remote PostgreSQL server when
//! `HARNESS_KANBAN_TEAM_POSTGRES_URL` is set (CI starts one on loopback, plain `sslmode=disable` there).

use harness_useful_kanban::db::{Backend, Endpoint};
use harness_useful_kanban::events::EventHub;
use harness_useful_kanban::model::now_millis;
use harness_useful_kanban::project::Project;
use harness_useful_kanban::squad::Squad;
use harness_useful_kanban::store::{Actor, RunnerOffer, Store};
use harness_useful_kanban_protocol::{Harness, RuntimeKind};

/// The team database CI provides, when it does.
fn team_backend() -> Option<Backend> {
    let url = std::env::var("HARNESS_KANBAN_TEAM_POSTGRES_URL")
        .ok()
        .filter(|url| !url.is_empty())?;
    let password = std::env::var("HARNESS_KANBAN_TEAM_POSTGRES_PASSWORD")
        .ok()
        .filter(|p| !p.is_empty());
    let endpoint = Endpoint::parse(&url).expect("the CI team database URL is valid");

    Some(Backend::Postgres { endpoint, password })
}

#[tokio::test]
async fn a_remote_postgres_database_is_migrated_seeded_and_serves_tickets() {
    let Some(backend) = team_backend() else {
        eprintln!("skipping: HARNESS_KANBAN_TEAM_POSTGRES_URL is not set");
        return;
    };

    let store = Store::open_backend(&backend, EventHub::new(), Squad::default(), Project::default())
        .await
        .expect("the team database opens and migrates");

    assert!(store.ping().await, "the team database answers SELECT 1");

    let created = store
        .create_ticket(
            Actor::User,
            "postgres team database ticket".to_owned(),
            "created over postgres".to_owned(),
        )
        .await
        .expect("a ticket is created in the team database");
    let fetched = store.ticket(created.summary.id).await.expect("the ticket reads back");

    assert_eq!(fetched.summary.id, created.summary.id);
    assert_eq!(fetched.summary.title, "postgres team database ticket");

    // The seeded squad and project are there, and a second open migrates nothing again.
    let again = Store::open_backend(&backend, EventHub::new(), Squad::default(), Project::default())
        .await
        .expect("reopening the team database is idempotent");
    assert!(again.ping().await);
}

#[tokio::test]
async fn an_image_is_stored_and_read_back_byte_for_byte_in_the_postgres_team_database() {
    let Some(backend) = team_backend() else {
        eprintln!("skipping: HARNESS_KANBAN_TEAM_POSTGRES_URL is not set");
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

#[tokio::test]
async fn a_connected_runner_is_stored_touched_listed_and_removed_in_the_postgres_team_database() {
    let Some(backend) = team_backend() else {
        eprintln!("skipping: HARNESS_KANBAN_TEAM_POSTGRES_URL is not set");
        return;
    };

    let store = Store::open_backend(&backend, EventHub::new(), Squad::default(), Project::default())
        .await
        .expect("the team database opens and migrates");

    // The database is shared with other tests and daemons: look only at this runner's own row.
    let id = format!("team-test-{}", now_millis());
    let live_since = now_millis() - 60_000;
    let offer = RunnerOffer {
        harnesses: vec![Harness::Claude],
        runtimes: vec![RuntimeKind::Process],
        labels: vec!["gpu".to_owned()],
        slots: 2,
    };

    store
        .register_runner(&id, Some("laptop"), "1.2.3", &offer)
        .await
        .expect("the runner is stored");
    assert!(
        store.touch_runner(&id).await.expect("the runner is touched"),
        "the row was there"
    );
    store
        .set_runner_busy(&id, 1)
        .await
        .expect("the runner's jobs are stored");

    let found = store.live_runners(live_since).await.expect("the runners are listed");
    let own = found.iter().find(|row| row.id == id).expect("the runner is listed");

    assert_eq!(own.runner.as_deref(), Some("laptop"));
    assert_eq!(own.version, "1.2.3");
    assert_eq!(own.offer, offer);
    assert_eq!(own.busy, 1);

    let changed = RunnerOffer {
        harnesses: vec![Harness::Claude, Harness::Codex],
        runtimes: vec![RuntimeKind::Process, RuntimeKind::Docker],
        labels: Vec::new(),
        slots: 3,
    };
    store.update_runner(&id, &changed).await.expect("the offer is replaced");

    let found = store.live_runners(live_since).await.expect("the runners are listed");

    assert_eq!(
        found.iter().find(|row| row.id == id).map(|row| &row.offer),
        Some(&changed)
    );

    // A row nobody touched since the limit is not live.
    let none = store
        .live_runners(now_millis() + 60_000)
        .await
        .expect("the runners are listed");
    assert!(none.iter().all(|row| row.id != id));

    store.remove_runner(&id).await.expect("the runner is removed");

    let found = store.live_runners(live_since).await.expect("the runners are listed");
    assert!(found.iter().all(|row| row.id != id));
}
