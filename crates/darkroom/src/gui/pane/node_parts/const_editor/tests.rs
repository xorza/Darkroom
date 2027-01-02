use super::*;
use glam::{UVec2, Vec2};
use palantir::ColorScheme;
use palantir::Key;
use scenarium::{CompoundId, PortId};

use crate::gui::theme::Theme;
use crate::gui::ui_action::test_internals::{self, Harness};

/// The constant each editor sets.
const TARGET: ConstTarget = ConstTarget::InterfaceDefault {
    compound: CompoundId::from_u128(1),
    port: PortId::new(1),
};

/// The constants the editors' rows gave.
fn handed(h: &mut Harness) -> Vec<ConstValue> {
    let actions = h.take_actions().into_iter();
    actions
        .map(|action| match action {
            UiAction::SetConst { target, value } => {
                assert_eq!(target, TARGET);
                value
            }
            other => panic!("no editor raises {other:?}"),
        })
        .collect()
}

/// An input with nothing in it shows [`UNSET`] and takes no click; the row around it gets the
/// press.
#[test]
fn an_unset_field_shows_its_mark_and_takes_no_click() {
    let theme = Theme::new(ColorScheme::Dark);
    let wid = WidgetId::from_hash("const_editor::unset");
    let field = ConstField {
        theme: &theme.const_editor,
        wid,
    };
    let mut h = test_internals::mono_harness(UVec2::new(200, 60));
    let mut record = |ui: &mut Ui| {
        field.empty(ui);
    };
    h.frame(&mut record);
    let shown: Vec<String> = h.widgets(None).into_iter().map(|w| w.text).collect();
    assert!(
        !shown.iter().any(|text| text == UNSET),
        "nothing interactive reads {UNSET}: {shown:?}"
    );
    let center = h.rect(wid).expect("the field is arranged").center();
    h.click(center);
    h.frame(&mut record);
    assert_eq!(h.window().focused(), None, "the click focuses nothing");
}

/// A constant of an unregistered type, an enum's included, shows as written and edits nothing.
#[test]
fn an_unknown_types_constant_shows_as_written_and_takes_no_edit() {
    use scenarium::EnumId;

    let theme = Theme::new(ColorScheme::Dark);
    let library = Library::default();
    let wid = WidgetId::from_hash("const_editor::unknown");
    let value = ConstValue::Enum("Bicubic".to_string());
    let mut h = test_internals::mono_harness(UVec2::new(200, 60));
    let mut record = |ui: &mut Ui| {
        let editor = ConstEditor {
            field: ConstField {
                theme: &theme.const_editor,
                wid,
            },
            library: &library,
            value: &value,
            data_type: DataType::Enum(EnumId::from_u128(78)),
            domain: &ValueDomain::Any,
            target: TARGET,
        };
        editor.show(ui);
    };
    h.frame(&mut record);
    let center = h.rect(wid).expect("the field is arranged").center();
    h.click(center);
    h.frame(&mut record);
    assert_eq!(h.window().focused(), None, "the click focuses nothing");
}

/// The text field commits as palantir's `TextEdit` does: Escape commits nothing and the
/// next session starts at the document value; Enter and a click elsewhere each commit what was
/// typed once, and a blur after Enter commits nothing more.
#[test]
fn escape_drops_the_draft_and_enter_or_blur_commits() {
    #[derive(Debug)]
    struct Probe<'a> {
        field: ConstField<'a>,
    }
    impl Probe<'_> {
        /// Every commit of the frame. The field fills a hugging host, taking its floor and
        /// leaving the harness's right side free to click.
        fn frame(&self, h: &mut Harness) -> Vec<ConstValue> {
            let field = self.field;
            h.frame(|ui| {
                Panel::hstack().id_salt("host").show(ui, |ui| {
                    field
                        .text(ui, "42")
                        .on_commit(ui, |text| UiAction::SetConst {
                            target: TARGET,
                            value: ConstValue::String(text),
                        });
                });
            });
            handed(h)
        }

        fn focus(&self, h: &mut Harness) {
            let center = h.rect(self.field.wid).expect("field arranged").center();
            h.click(center);
            assert!(self.frame(h).is_empty(), "focusing commits nothing");
        }

        fn focus_and_type(&self, h: &mut Harness) {
            self.focus(h);
            h.key(Key::Char('7'));
            assert!(self.frame(h).is_empty(), "typing commits nothing");
        }
    }

    let theme = Theme::new(ColorScheme::Dark);
    let field = Probe {
        field: ConstField {
            theme: &theme.const_editor,
            wid: WidgetId::from_hash("const_editor::commit_rules"),
        },
    };
    let mut h = test_internals::mono_harness(UVec2::new(200, 60));
    field.frame(&mut h);

    field.focus_and_type(&mut h);
    h.key(Key::Escape);
    assert_eq!(
        field.frame(&mut h),
        Vec::<ConstValue>::new(),
        "Escape must not commit"
    );
    for later in 0..3 {
        assert!(
            field.frame(&mut h).is_empty(),
            "frame {later} after Escape must not commit"
        );
    }
    field.focus(&mut h);
    h.key(Key::Enter);
    assert!(
        field.frame(&mut h).is_empty(),
        "the next session starts at the document value"
    );

    let elsewhere = Vec2::new(190.0, 55.0);
    field.focus_and_type(&mut h);
    h.key(Key::Enter);
    assert_eq!(field.frame(&mut h).len(), 1, "Enter commits the draft once");
    h.click(elsewhere);
    let commits: Vec<ConstValue> = (0..2).flat_map(|_| field.frame(&mut h)).collect();
    assert!(
        commits.is_empty(),
        "a blur with no edit since Enter commits nothing: {commits:?}"
    );

    field.focus_and_type(&mut h);
    h.click(elsewhere);
    let commits: Vec<ConstValue> = (0..2).flat_map(|_| field.frame(&mut h)).collect();
    assert_eq!(commits.len(), 1, "a click elsewhere commits the draft once");
}

#[test]
fn parse_any_infers_tightest_kind() {
    // Integers before floats: a bare integer is `Int`; the sign is accepted by `i64::from_str`.
    assert_eq!(inferred("42"), ConstValue::Int(42));
    assert_eq!(inferred("-7"), ConstValue::Int(-7));
    assert_eq!(inferred("+3"), ConstValue::Int(3));
    // Decimals / scientific / leading-or-trailing-dot fall through to float.
    assert_eq!(inferred("2.5"), ConstValue::Float(2.5));
    assert_eq!(inferred(".5"), ConstValue::Float(0.5));
    assert_eq!(inferred("5."), ConstValue::Float(5.0));
    assert_eq!(inferred("1e3"), ConstValue::Float(1000.0));
    // `true`/`false` in any casing are bools; a non-bool word stays text.
    assert_eq!(inferred("true"), ConstValue::Bool(true));
    assert_eq!(inferred("false"), ConstValue::Bool(false));
    assert_eq!(inferred("True"), ConstValue::Bool(true));
    assert_eq!(inferred("TRUE"), ConstValue::Bool(true));
    assert_eq!(inferred("False"), ConstValue::Bool(false));
    assert_eq!(inferred("yes"), ConstValue::String("yes".into()));
    // Non-finite floats parse as `f64` but stay text.
    assert_eq!(inferred("inf"), ConstValue::String("inf".into()));
    assert_eq!(inferred("nan"), ConstValue::String("nan".into()));
    // Empty, and numeric-with-suffix, are plain strings.
    assert_eq!(inferred(""), ConstValue::String(String::new()));
    assert_eq!(inferred("hello"), ConstValue::String("hello".into()));
    assert_eq!(inferred("42x"), ConstValue::String("42x".into()));
}

fn inferred(text: &str) -> ConstValue {
    parse_any(text.to_owned(), TextKind::Inferred)
}

/// A path absolute on the system the test runs on.
fn absolute(name: &str) -> String {
    let root = if cfg!(windows) { "C:\\" } else { "/" };
    format!("{root}{name}")
}

/// A path typed over is a path, and a value of an enum one of it, as no text says it is either. A
/// relative path has no folder to be read against, so over a path it reads as any text does.
#[test]
fn an_edit_keeps_a_path_and_an_enums_value_what_they_are() {
    for (kind, text, expected) in [
        (
            TextKind::Path,
            absolute("b.fit"),
            ConstValue::FsPath(absolute("b.fit")),
        ),
        (
            TextKind::Path,
            String::new(),
            ConstValue::FsPath(String::new()),
        ),
        (
            TextKind::Path,
            "b.fit".to_owned(),
            ConstValue::String("b.fit".to_owned()),
        ),
        (TextKind::Path, "5".to_owned(), ConstValue::Int(5)),
        (
            TextKind::Enum,
            "linear".to_owned(),
            ConstValue::Enum("linear".to_owned()),
        ),
        (
            TextKind::Inferred,
            absolute("b.fit"),
            ConstValue::String(absolute("b.fit")),
        ),
    ] {
        assert_eq!(parse_any(text.clone(), kind), expected, "{kind:?}, {text}");
    }
}

fn formatted_any(value: &ConstValue) -> String {
    AnyText(value).to_string()
}

#[test]
fn format_any_round_trips_non_string_kinds() {
    // Each kind but text survives a format→parse round-trip, with `Float` keeping its `.0`.
    for value in [
        ConstValue::Int(42),
        ConstValue::Float(3.0),
        ConstValue::Float(2.5),
        ConstValue::Float(1000.0),
        ConstValue::Bool(true),
        ConstValue::Bool(false),
        ConstValue::Enum("auto".to_owned()),
        ConstValue::FsPath(String::new()),
        ConstValue::FsPath(absolute("light.fit")),
    ] {
        assert_eq!(
            parse_any(formatted_any(&value), TextKind::of(&value)),
            value,
            "round-trip {value:?}"
        );
    }
    assert_eq!(formatted_any(&ConstValue::Float(3.0)), "3.0");
    // A numeric-looking string reparses as the number, the accepted ambiguity.
    assert_eq!(
        inferred(&formatted_any(&ConstValue::String("42".into()))),
        ConstValue::Int(42)
    );
}

/// 1 % of the magnitude a pixel, 50 → 0.5 and 1000 → 10 whatever the sign. The floor is 1 % of a
/// finite span, [0, 1] → 0.01 and [−2, 2] → 0.04, and with no ceiling a unit of the last decimal
/// shown: 0.001 at three decimals, 0.0001 for 0.0004, which shows four.
#[test]
fn float_speed_scales_with_magnitude_over_its_floor() {
    let unit = Some(FloatSpan::between(0.0, 1.0));
    let wide = Some(FloatSpan::between(-2.0, 2.0));
    let open = Some(FloatSpan::at_least(0.0));
    for (value, span, speed) in [
        (50.0, None, 0.5),
        (1000.0, None, 10.0),
        (-1000.0, None, 10.0),
        (1000.0, unit, 10.0),
        (0.5, unit, 0.01),
        (0.0, wide, 0.04),
        (0.0, None, 0.001),
        (0.0, open, 0.001),
        (0.000_4, None, 0.0001),
        (-0.5, None, 0.005),
    ] {
        assert_eq!(float_speed(value, span), speed, "{value} in {span:?}");
    }
}

#[test]
fn int_speed_floors_then_scales() {
    // Small counts floor at 0.25/px (~4 px per whole step).
    assert_eq!(int_speed(0), 0.25);
    assert_eq!(int_speed(5), 0.25);
    assert_eq!(int_speed(-5), 0.25);
    // Above the floor it scales: 200 → 2/px, 1000 → 10/px.
    assert_eq!(int_speed(200), 2.0);
    assert_eq!(int_speed(1000), 10.0);
    // The most negative count has no positive `i64`: |i64::MIN| = 2^63, and 2^63 · 0.01 as f64.
    assert_eq!(int_speed(i64::MIN), 2_f64.libm_powi(63) * 0.01);
}

/// A number with a span commits inside it: 1.7 into [0, 1] lands 1.0, -3 lands 0.0. The field's
/// fill shows its place in the span: a quarter of its width at 0.25, none for a span with no
/// ceiling, following a scrub while held.
#[test]
fn a_spanned_number_commits_inside_its_span_and_shows_its_share() {
    use palantir::Modifiers;
    use scenarium::FloatSpan;

    let theme = Theme::new(ColorScheme::Dark);
    let library = Library::default();
    let wid = WidgetId::from_hash("const_editor::spanned");
    let span = ValueDomain::Float(FloatSpan::between(0.0, 1.0));
    let mut h = test_internals::mono_harness(UVec2::new(200, 60));
    let commit = |h: &mut Harness, domain: &ValueDomain, value: f64, typed: &str| {
        let value = ConstValue::Float(value);
        let mut record = |ui: &mut Ui| {
            let editor = ConstEditor {
                field: ConstField {
                    theme: &theme.const_editor,
                    wid,
                },
                library: &library,
                value: &value,
                data_type: DataType::Float,
                domain,
                target: TARGET,
            };
            editor.show(ui);
        };
        h.frame(&mut record);
        let fill = h.rect(wid.with("fill")).map(|rect| rect.size.w);
        let center = h.rect(wid).expect("the field is arranged").center();
        h.click(center);
        h.frame(&mut record);
        h.hold_modifiers(Modifiers::CTRL);
        h.key(Key::Char('a'));
        h.hold_modifiers(Modifiers::NONE);
        h.type_text(typed);
        h.key(Key::Enter);
        h.frame(&mut record);
        (handed(h), fill)
    };
    // 0.25 of the field's 200 px, the harness's width, which the field fills.
    let (committed, fill) = commit(&mut h, &span, 0.25, "1.7");
    assert_eq!(committed, [ConstValue::Float(1.0)]);
    assert_eq!(fill, Some(50.0));
    let (committed, _) = commit(&mut h, &span, 0.5, "-3");
    assert_eq!(committed, [ConstValue::Float(0.0)]);
    let unbounded = ValueDomain::Float(FloatSpan::at_least(0.0));
    let (committed, fill) = commit(&mut h, &unbounded, 0.5, "7");
    assert_eq!(
        committed,
        [ConstValue::Float(7.0)],
        "no ceiling to hold it under"
    );
    assert_eq!(fill, None, "no far end to fill toward");

    // A scrub moves the fill while it is held, before the commit moves the document's value:
    // 0.25 dragged 25 px right at 0.01 a pixel, `float_speed`'s 1 % of a unit, reads 0.5, a fill
    // half the field's 200 px. The record keeps the document's 0.25 throughout, as a frame does.
    let value = ConstValue::Float(0.25);
    let mut record = |ui: &mut Ui| {
        let editor = ConstEditor {
            field: ConstField {
                theme: &theme.const_editor,
                wid,
            },
            library: &library,
            value: &value,
            data_type: DataType::Float,
            domain: &span,
            target: TARGET,
        };
        editor.show(ui);
    };
    h.frame(&mut record);
    let center = h.rect(wid).expect("the field is arranged").center();
    let fill = |h: &Harness| h.rect(wid.with("fill")).map(|rect| rect.size.w);
    assert_eq!(fill(&h), Some(50.0));
    h.press(center, palantir::PointerButton::Left);
    h.frame(&mut record);
    h.drag_to(center + Vec2::new(25.0, 0.0));
    h.frame(&mut record);
    h.frame(&mut record);
    assert_eq!(fill(&h), Some(100.0), "the fill follows the drag");
    h.release(palantir::PointerButton::Left);
    h.frame(&mut record);
}

/// An enum's dropdown reads its variants' labels, and a pick writes the variant's name.
#[test]
fn an_enum_shows_its_labels_and_a_pick_writes_the_name() {
    use scenarium::{EnumId, EnumType, LibraryBuilder};

    let theme = Theme::new(ColorScheme::Dark);
    let protection = EnumId::from_u128(1);
    let mut library = LibraryBuilder::default();
    library.add_enum(
        protection,
        EnumType::new(
            "Protection",
            [
                ("average_neutral", "Average Neutral"),
                ("maximum_mask", "Maximum Mask"),
            ],
        ),
    );
    let library = library.build();
    let wid = WidgetId::from_hash("const_editor::enum");
    let value = ConstValue::Enum("maximum_mask".to_owned());
    let mut h = test_internals::mono_harness(UVec2::new(300, 200));
    let mut record = |ui: &mut Ui| {
        let editor = ConstEditor {
            field: ConstField {
                theme: &theme.const_editor,
                wid,
            },
            library: &library,
            value: &value,
            data_type: DataType::Enum(protection),
            domain: &ValueDomain::Any,
            target: TARGET,
        };
        // At its own height, so the list has room below it.
        Panel::vstack().id_salt("column").show(ui, |ui| {
            editor.show(ui);
        });
    };
    h.frame(&mut record);
    h.click(wid);
    h.frame(&mut record);
    let shown = |h: &Harness, text: &str| h.widgets(Some(text)).len();
    assert_eq!(
        shown(&h, "Maximum Mask"),
        2,
        "on the button and in the list"
    );
    assert_eq!(shown(&h, "average_neutral"), 0);
    let row = h.widgets(Some("Average Neutral"));
    let [row] = row.as_slice() else {
        panic!("one row reads Average Neutral: {row:?}");
    };
    h.click(row.id);
    h.frame(&mut record);
    assert_eq!(
        handed(&mut h),
        [ConstValue::Enum("average_neutral".to_owned())]
    );
}

/// Every editor in a column takes the column's width so the boxes line up on both edges: a picker
/// wider than the floor widens the column, and every other editor fills it; with only narrow values
/// the column is the floor, `ConstEditorTheme::width`.
#[test]
fn every_editor_fills_its_column() {
    use scenarium::{CustomType, CustomTypeId, LibraryBuilder};

    let theme = Theme::new(ColorScheme::Dark);
    let config = CustomTypeId::from_u128(1);
    let mut library = LibraryBuilder::default();
    library.add_custom_type(
        config,
        CustomType::new("Config").picks([
            ("wide", "a picker label wider than the floor"),
            ("narrow", "narrow"),
        ]),
    );
    let library = library.build();
    let wide = ConstValue::Enum("wide".to_owned());
    let wids = ["picker", "float", "text", "empty"].map(WidgetId::from_hash);
    let mut h = test_internals::mono_harness(UVec2::new(600, 200));
    let widths = |h: &mut Harness, with_picker: bool| {
        h.frame(&mut |ui: &mut Ui| {
            Panel::vstack().id_salt("column").show(ui, |ui| {
                let field = |wid| ConstField {
                    theme: &theme.const_editor,
                    wid,
                };
                let editor = |wid, value, data_type, domain| ConstEditor {
                    field: field(wid),
                    library: &library,
                    value,
                    data_type,
                    domain,
                    target: TARGET,
                };
                if with_picker {
                    let picker = DataType::Custom(config);
                    editor(wids[0], &wide, picker, &ValueDomain::Any).show(ui);
                }
                editor(
                    wids[1],
                    &ConstValue::Float(0.5),
                    DataType::Float,
                    &ValueDomain::Any,
                )
                .show(ui);
                let text = ConstValue::String("hi".to_owned());
                editor(wids[2], &text, DataType::String, &ValueDomain::Any).show(ui);
                field(wids[3]).empty(ui);
            });
        });
        wids.map(|wid| h.rect(wid).map(|rect| rect.size.w))
    };
    let [picker_w, float_w, text_w, empty_w] = widths(&mut h, true);
    let picker_w = picker_w.expect("the picker is arranged");
    assert!(
        picker_w > theme.const_editor.width,
        "the label widens the column past the floor: {picker_w}"
    );
    assert_eq!(float_w, Some(picker_w));
    assert_eq!(text_w, Some(picker_w));
    assert_eq!(empty_w, Some(picker_w));
    let [picker_w, float_w, text_w, empty_w] = widths(&mut h, false);
    let floor = Some(theme.const_editor.width);
    assert_eq!(picker_w, None);
    assert_eq!(float_w, floor);
    assert_eq!(text_w, floor);
    assert_eq!(empty_w, floor);
}

/// A checkbox hands over the value it does not hold.
#[test]
fn a_checkbox_hands_over_the_other_value() {
    let theme = Theme::new(ColorScheme::Dark);
    let library = Library::default();
    let wid = WidgetId::from_hash("const_editor::bool");
    let mut h = test_internals::mono_harness(UVec2::new(200, 60));
    for cur in [false, true] {
        let mut record = |ui: &mut Ui| {
            let editor = ConstEditor {
                field: ConstField {
                    theme: &theme.const_editor,
                    wid,
                },
                library: &library,
                value: &ConstValue::Bool(cur),
                data_type: DataType::Bool,
                domain: &ValueDomain::Any,
                target: TARGET,
            };
            editor.show(ui);
        };
        h.frame(&mut record);
        assert!(handed(&mut h).is_empty(), "nothing asked");
        h.click(wid);
        h.frame(&mut record);
        assert_eq!(handed(&mut h), [ConstValue::Bool(!cur)]);
    }
}
