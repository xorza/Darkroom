use super::*;
use crate::core::edit::step_facts::StepFacts;

/// What landed is told once however many edits landed it: an edit apart from what it changed of what
/// a run reads, and one refused in part as no edit.
#[test]
fn what_landed_is_taken_once() {
    use crate::core::document::compound_side::ReadOnly;
    use crate::core::edit::error::EditRefusal;

    let landed = EditReport {
        committed: true,
        ..EditReport::default()
    };
    let program = EditReport {
        facts: StepFacts {
            program: true,
            ..StepFacts::NONE
        },
        ..landed
    };
    let refused = EditReport {
        refused: Some(EditRefusal::ReadOnly {
            why: ReadOnly::Locked,
        }),
        ..program
    };
    for (batches, edit, runs) in [
        (vec![EditReport::default()], false, false),
        (vec![landed], true, false),
        (vec![program, program, landed], true, true),
        (vec![refused], false, true),
    ] {
        let mut out = Requests::default();
        for report in &batches {
            out.note_landed(*report);
        }
        let expected = LandedEdits {
            edit,
            program: runs,
        };
        assert_eq!(out.take_landed(), expected, "{batches:?}");
        assert_eq!(out.take_landed(), LandedEdits::default(), "taken");
    }
}

/// Ghosts made of what a paste, a place or an update brought in raise one warning that counts them;
/// an undo and a redo, which note alone, raise none.
#[test]
fn a_landed_edit_warns_of_the_ghosts_it_brought_in() {
    let mut out = Requests::default();
    let report = EditReport {
        facts: StepFacts {
            entered_ghosts: 2,
            ..StepFacts::NONE
        },
        ..EditReport::default()
    };
    out.note_landed(report);
    assert!(out.pop_app().is_none());
    out.land(report);
    let Some(AppCommand::Warn(line)) = out.pop_app() else {
        panic!("a warning is raised");
    };
    assert_eq!(
        line,
        "the definitions brought in hold 2 node(s), wire(s) or value(s) kept as ghosts"
    );
    assert!(out.pop_app().is_none());
}
