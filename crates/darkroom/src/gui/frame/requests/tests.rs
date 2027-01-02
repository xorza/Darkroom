use super::*;

/// What a run reads moved is told once, however many edits moved it, and only by those that did.
#[test]
fn a_changed_program_is_taken_once() {
    let edit = |reach| StepFacts {
        reach,
        ..StepFacts::default()
    };
    for (reaches, changed) in [
        (vec![], false),
        (
            vec![Reach::Navigation, Reach::Layout, Reach::Definition],
            false,
        ),
        (vec![Reach::Program, Reach::Program, Reach::Layout], true),
    ] {
        let mut out = Requests::default();
        for &reach in &reaches {
            out.note_edit(edit(reach));
        }
        assert_eq!(out.take_program_changed(), changed, "{reaches:?}");
        assert!(!out.take_program_changed(), "taken");
    }
}
