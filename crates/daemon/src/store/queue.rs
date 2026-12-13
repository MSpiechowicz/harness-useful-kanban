//! Why queued jobs wait. Worked out from the board as it is when asked, never stored: the squad, the runners that
//! are connected and the seats that are busy.
//!
//! The check for whether a runner can take a job is [`fits`]; [`super::Store::claim_next`] uses it to hand out jobs
//! and the reasons here use its parts, so what the board says and what the daemon does cannot drift.

use harness_useful_kanban_protocol::{Harness, RuntimeKind};

use super::StoreError;
use super::jobs::{self, Queued};
use super::runners::{self, RunnerRow};
use crate::db::Connection;
use crate::model::{Waiting, WaitingJob};
use crate::squad::{Squad, seat_ids};

/// True when a runner that offers these harnesses, runtimes and labels can take the job: its harness and runtime are
/// offered and the labels cover what the job's role `requires`.
pub(super) fn fits(
    harnesses: &[Harness],
    runtimes: &[RuntimeKind],
    labels: &[String],
    job: &Queued,
    requires: &[String],
) -> bool {
    offers_harness(harnesses, job) && offers_runtime(runtimes, job) && has_labels(labels, requires)
}

fn offers_harness(harnesses: &[Harness], job: &Queued) -> bool {
    harnesses.iter().any(|offered| offered.as_str() == job.harness)
}

fn offers_runtime(runtimes: &[RuntimeKind], job: &Queued) -> bool {
    runtimes.contains(&job.runtime)
}

fn has_labels(labels: &[String], requires: &[String]) -> bool {
    requires
        .iter()
        .all(|required| labels.iter().any(|label| label == required))
}

/// Every queued job with why it has not started, in the order the queue hands them out.
pub(super) fn waiting(conn: &Connection, squad: &Squad, stale_before: i64) -> Result<Vec<WaitingJob>, StoreError> {
    let runners = runners::live(conn, stale_before)?;
    let busy = jobs::busy_seats(conn)?;

    Ok(jobs::queued(conn)?
        .into_iter()
        .map(|job| WaitingJob {
            job_id: job.id,
            ticket_id: job.ticket_id,
            reason: reason(&job, squad, &runners, &busy),
        })
        .collect())
}

/// The first thing that holds the job back, checked from the widest cause to the narrowest: no runner at all, none
/// with the harness, none of those with the runtime, none of those with the labels, no free seat of the role, no
/// free slot on a runner that fits. When none holds it back it waits for its turn.
fn reason(job: &Queued, squad: &Squad, runners: &[RunnerRow], busy: &[String]) -> Waiting {
    let role = squad.role(job.role);

    if runners.is_empty() {
        return Waiting::NoRunner;
    }

    let with_harness: Vec<&RunnerRow> = runners
        .iter()
        .filter(|runner| offers_harness(&runner.offer.harnesses, job))
        .collect();

    if with_harness.is_empty() {
        return Waiting::NoHarness {
            harness: job.harness.clone(),
        };
    }

    let with_runtime: Vec<&RunnerRow> = with_harness
        .into_iter()
        .filter(|runner| offers_runtime(&runner.offer.runtimes, job))
        .collect();

    if with_runtime.is_empty() {
        return Waiting::NoRuntime { runtime: job.runtime };
    }

    let fitting: Vec<&RunnerRow> = with_runtime
        .into_iter()
        .filter(|runner| has_labels(&runner.offer.labels, &role.requires))
        .collect();

    if fitting.is_empty() {
        return Waiting::NoLabels {
            labels: role.requires.clone(),
        };
    }

    if !seat_ids(job.role, role.seats).any(|seat| !busy.contains(&seat)) {
        return Waiting::SeatsBusy {
            role: job.role,
            seats: role.seats,
        };
    }

    if fitting.iter().all(|runner| runner.busy >= runner.offer.slots) {
        return Waiting::SlotsFull;
    }

    Waiting::InQueue
}

#[cfg(test)]
mod tests {
    use harness_useful_kanban_protocol::Role;

    use super::*;
    use crate::squad::RoleConfig;
    use crate::store::runners::RunnerOffer;

    fn job() -> Queued {
        Queued {
            id: 1,
            ticket_id: 1,
            role: Role::Backend,
            harness: "claude".to_owned(),
            runtime: RuntimeKind::Process,
        }
    }

    fn runner(harnesses: &[Harness], runtimes: &[RuntimeKind], labels: &[&str], slots: u32, busy: u32) -> RunnerRow {
        RunnerRow {
            id: "r".to_owned(),
            runner: None,
            version: "0".to_owned(),
            offer: RunnerOffer {
                harnesses: harnesses.to_vec(),
                runtimes: runtimes.to_vec(),
                labels: labels.iter().map(|label| (*label).to_owned()).collect(),
                slots,
            },
            busy,
            connected_at: 0,
            last_seen: 0,
        }
    }

    fn capable() -> RunnerRow {
        runner(&[Harness::Claude], &[RuntimeKind::Process], &[], 1, 0)
    }

    fn squad_with(backend: RoleConfig) -> Squad {
        Squad {
            backend,
            ..Squad::default()
        }
    }

    #[test]
    fn without_a_runner_the_job_has_none() {
        assert_eq!(reason(&job(), &Squad::default(), &[], &[]), Waiting::NoRunner);
    }

    #[test]
    fn a_job_whose_harness_no_runner_offers_names_it() {
        let codex = runner(&[Harness::Codex], &[RuntimeKind::Process], &[], 1, 0);

        assert_eq!(
            reason(&job(), &Squad::default(), &[codex], &[]),
            Waiting::NoHarness {
                harness: "claude".to_owned()
            }
        );
    }

    #[test]
    fn the_harness_is_checked_before_the_runtime() {
        let docker_codex = runner(&[Harness::Codex], &[RuntimeKind::Docker], &[], 1, 0);
        let docker_job = Queued {
            runtime: RuntimeKind::Docker,
            ..job()
        };

        assert!(matches!(
            reason(&docker_job, &Squad::default(), &[docker_codex], &[]),
            Waiting::NoHarness { .. }
        ));
    }

    #[test]
    fn a_job_whose_runtime_no_runner_with_its_harness_offers_names_it() {
        let docker_job = Queued {
            runtime: RuntimeKind::Docker,
            ..job()
        };

        assert_eq!(
            reason(&docker_job, &Squad::default(), &[capable()], &[]),
            Waiting::NoRuntime {
                runtime: RuntimeKind::Docker
            }
        );
    }

    #[test]
    fn the_labels_must_be_on_one_runner_that_has_the_harness_and_the_runtime() {
        let squad = squad_with(RoleConfig {
            requires: vec!["gpu".to_owned()],
            ..RoleConfig::default()
        });
        // One runner has the label but not the harness: it does not count.
        let gpu_codex = runner(&[Harness::Codex], &[RuntimeKind::Process], &["gpu"], 1, 0);

        assert_eq!(
            reason(&job(), &squad, &[capable(), gpu_codex], &[]),
            Waiting::NoLabels {
                labels: vec!["gpu".to_owned()]
            }
        );
    }

    #[test]
    fn a_job_whose_role_has_every_seat_busy_names_the_role_and_its_seats() {
        let busy = vec!["backend-1".to_owned()];

        assert_eq!(
            reason(&job(), &Squad::default(), &[capable()], &busy),
            Waiting::SeatsBusy {
                role: Role::Backend,
                seats: 1
            }
        );
    }

    #[test]
    fn a_free_seat_of_a_role_with_several_is_not_busy() {
        let squad = squad_with(RoleConfig {
            seats: 2,
            ..RoleConfig::default()
        });
        let busy = vec!["backend-1".to_owned()];

        assert_eq!(reason(&job(), &squad, &[capable()], &busy), Waiting::InQueue);
    }

    #[test]
    fn a_job_waits_for_a_slot_when_every_fitting_runner_runs_as_much_as_it_may() {
        let full = runner(&[Harness::Claude], &[RuntimeKind::Process], &[], 2, 2);

        assert_eq!(reason(&job(), &Squad::default(), &[full], &[]), Waiting::SlotsFull);
    }

    #[test]
    fn a_runner_that_does_not_fit_cannot_free_a_slot() {
        let full = runner(&[Harness::Claude], &[RuntimeKind::Process], &[], 1, 1);
        let codex = runner(&[Harness::Codex], &[RuntimeKind::Process], &[], 4, 0);

        assert_eq!(
            reason(&job(), &Squad::default(), &[full, codex], &[]),
            Waiting::SlotsFull
        );
    }

    #[test]
    fn a_job_that_nothing_holds_back_waits_in_the_queue() {
        let full = runner(&[Harness::Claude], &[RuntimeKind::Process], &[], 1, 1);

        assert_eq!(
            reason(&job(), &Squad::default(), &[full, capable()], &[]),
            Waiting::InQueue
        );
    }

    #[test]
    fn the_checks_run_from_the_widest_cause_to_the_narrowest() {
        let squad = squad_with(RoleConfig {
            requires: vec!["gpu".to_owned()],
            ..RoleConfig::default()
        });
        let busy = vec!["backend-1".to_owned()];
        let docker_job = Queued {
            runtime: RuntimeKind::Docker,
            ..job()
        };

        // Every cause holds at once; each runner added removes the widest one.
        let none: [RunnerRow; 0] = [];
        let other_harness = runner(&[Harness::Codex], &[RuntimeKind::Process], &[], 1, 1);
        let other_runtime = runner(&[Harness::Claude], &[RuntimeKind::Process], &[], 1, 1);
        let other_labels = runner(&[Harness::Claude], &[RuntimeKind::Docker], &[], 1, 1);
        let full = runner(&[Harness::Claude], &[RuntimeKind::Docker], &["gpu"], 1, 1);

        let kinds = [
            reason(&docker_job, &squad, &none, &busy),
            reason(&docker_job, &squad, std::slice::from_ref(&other_harness), &busy),
            reason(
                &docker_job,
                &squad,
                &[other_harness.clone(), other_runtime.clone()],
                &busy,
            ),
            reason(
                &docker_job,
                &squad,
                &[other_harness.clone(), other_runtime.clone(), other_labels.clone()],
                &busy,
            ),
            reason(
                &docker_job,
                &squad,
                &[other_harness, other_runtime, other_labels, full.clone()],
                &busy,
            ),
            reason(&docker_job, &squad, &[full], &[]),
        ];

        assert!(matches!(kinds[0], Waiting::NoRunner));
        assert!(matches!(kinds[1], Waiting::NoHarness { .. }));
        assert!(matches!(kinds[2], Waiting::NoRuntime { .. }));
        assert!(matches!(kinds[3], Waiting::NoLabels { .. }));
        assert!(matches!(kinds[4], Waiting::SeatsBusy { .. }));
        assert!(matches!(kinds[5], Waiting::SlotsFull));
    }

    #[test]
    fn a_waiting_reason_is_sent_with_its_fields_and_a_message() {
        let sent = serde_json::to_value(Waiting::NoRuntime {
            runtime: RuntimeKind::Docker,
        })
        .unwrap();

        assert_eq!(sent["kind"], "no_runtime");
        assert_eq!(sent["runtime"], "docker");
        assert!(sent["message"].as_str().is_some_and(|message| !message.is_empty()));

        let sent = serde_json::to_value(Waiting::InQueue).unwrap();

        assert_eq!(sent["kind"], "in_queue");
        assert!(sent["message"].as_str().is_some_and(|message| !message.is_empty()));
    }
}
