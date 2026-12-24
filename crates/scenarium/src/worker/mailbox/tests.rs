use std::sync::Arc;

use crate::exec::compile::Compiler;
use crate::exec::program_event::ProgramEvent;
use crate::graph::graph_set::GraphSet;
use crate::identity::NodeId;
use crate::identity::program_id::ProgramId;
use crate::library::Library;
use crate::worker::batch_intent::BatchIntent;
use crate::worker::mailbox::{Mailbox, Taken};
use crate::worker::protocol::WorkerMessage;

/// A replaced `Update` lets its program go as the next merges: the first program's count falls back
/// to the test's own handle, 1, from 2 while a queued message held it.
#[test]
fn a_replaced_update_drops_its_program_on_merge() {
    let program =
        || Arc::new(Compiler::default().compile(&GraphSet::default(), &Library::default()));
    let (first, second) = (program(), program());
    let mailbox = Mailbox::default();
    mailbox
        .post([WorkerMessage::Update {
            compiled: Arc::clone(&first),
        }])
        .unwrap();
    assert_eq!(Arc::strong_count(&first), 2);
    mailbox
        .post([WorkerMessage::Update {
            compiled: Arc::clone(&second),
        }])
        .unwrap();
    assert_eq!(Arc::strong_count(&first), 1);

    let mut intent = BatchIntent::default();
    assert_eq!(mailbox.take_into(&mut intent), Taken::Batch);
    assert!(Arc::ptr_eq(&intent.install.unwrap(), &second));
}

/// A stopped loop's events go and a post beside them stays: a batch left with a run takes it, one
/// left with nothing is no batch.
#[test]
fn voided_events_leave_what_was_posted_beside_them() {
    let event = ProgramEvent {
        program_id: ProgramId::from(NodeId::from_u128(1)),
        event_idx: 0,
    };
    let mailbox = Mailbox::default();
    let mut intent = BatchIntent::default();

    mailbox.fire(event);
    mailbox.void_events();
    assert_eq!(mailbox.take_into(&mut intent), Taken::Nothing);

    mailbox.fire(event);
    mailbox.post([WorkerMessage::RunSinks]).unwrap();
    mailbox.void_events();
    intent.clear();
    assert_eq!(mailbox.take_into(&mut intent), Taken::Batch);
    assert!(intent.seeds.sinks);
    assert_eq!(intent.seeds.events, []);
}

/// A cancel voids the runs posted before it and cancels the token; the take that follows clears the
/// token, so a post after the cancel stays.
#[test]
fn a_cancel_voids_the_runs_posted_before_it() {
    let mailbox = Mailbox::default();
    let token = mailbox.cancel_token();
    let mut intent = BatchIntent::default();

    mailbox.post([WorkerMessage::RunSinks]).unwrap();
    mailbox.cancel();
    assert!(token.is_cancelled());
    assert_eq!(mailbox.take_into(&mut intent), Taken::Nothing);
    assert!(!token.is_cancelled());

    mailbox.cancel();
    mailbox.post([WorkerMessage::RunSinks]).unwrap();
    intent.clear();
    assert_eq!(mailbox.take_into(&mut intent), Taken::Batch);
    assert!(intent.seeds.sinks);
    assert!(!token.is_cancelled());
}

/// An edit takes back a refresh and nothing else: of the batch in flight, only one that asks for no
/// other run is cancelled, a fired event and a loop's start being runs asked for; of the posts
/// waiting, only the refresh goes.
#[test]
fn a_refresh_alone_is_taken_back() {
    let program_id = ProgramId::from(NodeId::from_u128(1));
    let refresh = || WorkerMessage::RefreshNodes {
        program_ids: vec![program_id],
    };
    let fire = || WorkerMessage::FireEvents {
        events: vec![ProgramEvent {
            program_id,
            event_idx: 0,
        }],
    };
    for (msgs, cancelled) in [
        (vec![refresh()], true),
        (vec![WorkerMessage::RunSinks], false),
        (vec![WorkerMessage::RunSinks, refresh()], false),
        (vec![fire(), refresh()], false),
        (vec![WorkerMessage::StartEventLoop, refresh()], false),
    ] {
        let mailbox = Mailbox::default();
        let label = format!("{msgs:?}");
        mailbox.post(msgs).unwrap();
        let mut intent = BatchIntent::default();
        assert_eq!(mailbox.take_into(&mut intent), Taken::Batch);
        mailbox.cancel_refresh();
        assert_eq!(mailbox.cancel_token().is_cancelled(), cancelled, "{label}");
    }

    let mailbox = Mailbox::default();
    let mut intent = BatchIntent::default();
    mailbox.post([WorkerMessage::RunSinks, refresh()]).unwrap();
    mailbox.cancel_refresh();
    assert_eq!(mailbox.take_into(&mut intent), Taken::Batch);
    assert!(intent.seeds.sinks);
    assert!(intent.refresh.is_empty());

    mailbox.post([refresh()]).unwrap();
    mailbox.cancel_refresh();
    intent.clear();
    assert_eq!(mailbox.take_into(&mut intent), Taken::Nothing);
}
