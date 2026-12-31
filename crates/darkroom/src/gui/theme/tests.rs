use std::time::Duration;

use palantir::{CloseShown, SrgbaU8};
use scenarium::{CustomTypeId, EnumId, PortId};
use static_assertions::assert_not_impl_any;

use super::*;
use crate::gui::state::run_state::SkipCause;
use crate::gui::theme::hover::Hover;
use crate::gui::theme::themes::Themes;
use crate::gui::widgets::port_glyph;

assert_not_impl_any!(Theme: Copy);
assert_not_impl_any!(AppColors: Copy);
assert_not_impl_any!(CanvasTheme: Copy);
assert_not_impl_any!(CardTheme: Copy);
assert_not_impl_any!(PortTheme: Copy);
assert_not_impl_any!(StatusColors: Copy);
assert_not_impl_any!(TypeColors: Copy);
assert_not_impl_any!(ConstEditorTheme: Copy);

/// Pin which palette role reaches which field in each scheme, plus the non-trivial palantir tweak,
/// so a regression in `Theme::build`'s wiring or `palantir_bridge::theme` fails loudly. Checked
/// against the loaded palette, not hex literals: the values are the palette's to choose, but
/// landing `element_strong` in `canvas.bg` is a bug.
#[test]
fn default_wiring_and_menu_tweak() {
    for scheme in ColorScheme::ALL {
        let p = Palette::load(scheme);
        let SchemeTheme {
            own: theme,
            palantir,
        } = SchemeTheme::new(scheme);
        assert_eq!(theme.canvas.bg, p.canvas_bg, "{scheme:?}");
        assert_eq!(theme.card.lift, p.element_strong, "{scheme:?}");
        assert_eq!(theme.port.input, p.input_port, "{scheme:?}");
        assert_eq!(theme.port.lift, p.lift, "{scheme:?}");
        assert_eq!(theme.badge.cache, p.badge_cache, "{scheme:?}");
        assert_eq!(theme.badge.kind, p.badge_kind, "{scheme:?}");
        assert_eq!(theme.status.busy, p.status_busy, "{scheme:?}");
        // Distinct roles: a palette that collapsed them onto one color would pass every assertion
        // above.
        assert_ne!(theme.canvas.bg, theme.card.lift, "{scheme:?}");
        assert_eq!(palantir.base.window_bg, p.canvas_bg, "{scheme:?}");
        assert_eq!(palantir.widgets.menu_bar.bar, Chrome::new(p.surround_bg));
        assert_eq!(palantir.widgets.tabs.strip, Chrome::new(p.surround_bg));
    }
    assert_ne!(
        Theme::new(ColorScheme::Light).canvas.bg,
        Theme::new(ColorScheme::Dark).canvas.bg
    );

    let p = Palette::load(ColorScheme::Dark);
    let SchemeTheme {
        own: theme,
        palantir,
    } = SchemeTheme::new(ColorScheme::Dark);
    assert!(palantir.widgets.tooltip.max_size.h.is_infinite());

    // The open menu's trigger rests lit, as the hovered one does; a shut one rests flat.
    let title = &palantir.widgets.menu_bar.title;
    let open = &title.selected.normal;
    assert_eq!(open, &title.unselected.hovered);
    assert_ne!(open, &title.unselected.normal);
    assert_eq!(title.unselected.normal.text.color, Some(p.text_muted));
    assert_eq!(open.to_animated(palantir.base.text).text.color, p.text);
    let menu = &palantir.widgets.menu;
    assert_eq!(
        menu.item.defaults.padding,
        Spacing::xy(theme.space.md, theme.space.sm)
    );
    assert_eq!(menu.item.gap, theme.space.xl);
    // A header's icon button and a port row are one height: 16 + 2 · 6 = 28 = 14 · 2.
    assert_eq!(theme.icon.control.side(), theme.row_height());
    assert_eq!(theme.row_height(), 28.0);
    // Every floating surface sits on one tier.
    let floating = theme.elevation.floating;
    assert_eq!(menu.panel.paint.shadow, floating);
    assert_eq!(palantir.widgets.tooltip.panel.paint.shadow, floating);
    assert_eq!(palantir.widgets.modal.panel.paint.shadow, floating);

    // Every light-dismiss popup is frosted glass under its own color at
    // 0.72 alpha; a modal stays opaque under its scrim. The hand figures are the dark scheme's. The glass's ceiling holds the muted ink,
    // the dimmest each paints, at WCAG's 4.5:1 over the brightest backdrop as an 8-bit target
    // stores it: #a4a4a4 is `Y = 0.371238`, so the brightest ground is
    // `(0.371238 + 0.05) / 4.5 − 0.05 = 0.043608`, which encodes to byte 58.91, so byte 58 is the
    // highest at or under it, and the composite may reach byte 57, `0.04091520`, a step under it.
    // On the #2b2b2b panel, `Y = 0.024158`, the ceiling is
    // `(0.04091520 − 0.72 · 0.024158) / 0.28 = 0.08400608`. Byte 58 is
    // `0.04231141`, 4.563:1. Over white, the panel's tint alone left the ground at
    // `0.28 + 0.72 · 0.024158 = 0.297394`, 1.21:1. While transparency is reduced the glass draws as
    // a plain box of the panel's tint at the least alpha that holds the same ink over a white page:
    // `a · 0.024158 + (1 − a)` at most byte 57's `0.04091520`, so
    // `a ≥ (1 − 0.04091520) / (1 − 0.024158) = 0.98283`, 250.62 steps, so 251 of 255.
    // A floating bar wears the menu's glass without its shadow.
    let ui = &palantir;
    let level = |byte: u8| RgbaF32::from_srgba8(SrgbaU8::rgb(byte, byte, byte)).r;
    let muted = p.text_muted.luminance();
    assert!((muted + 0.05) / (level(58) + 0.05) >= 4.5);
    assert!(
        (muted + 0.05) / (level(59) + 0.05) < 4.5,
        "byte 58 is the highest"
    );
    for (name, glass, worn, tint, want) in [
        ("menu", &menu.panel, &menu.material, p.node_bg, 0.08400608),
        (
            "bar",
            &theme.bar.panel,
            &theme.bar.material,
            p.node_bg,
            0.08400608,
        ),
        (
            "tooltip",
            &ui.widgets.tooltip.panel,
            &ui.widgets.tooltip.material,
            p.node_bg,
            0.08400608,
        ),
        (
            "color picker",
            &ui.widgets.color_picker.popup.panel,
            &ui.widgets.color_picker.popup.material,
            p.node_bg,
            0.08400608,
        ),
    ] {
        let material = worn.clone().expect(name);
        let ceiling = material.max_luminance.expect(name);
        assert_eq!(
            material,
            Material::frosted(20.0)
                .with_fallback(tint.with_alpha(251.0 / 255.0))
                .with_max_luminance(ceiling),
            "{name}"
        );
        // The hand value's eighth digit, and the derivation's f32 rounding, a few ulps of 1e-8.
        assert!((ceiling - want).abs() < 1e-7, "{name}: {ceiling}");
        assert_eq!(glass.paint.fill, tint.with_alpha(0.72).into(), "{name}");
        let ground = 0.28 * ceiling + 0.72 * tint.luminance();
        // The same f32 rounding, carried through: a few ulps of 4e-9.
        assert!((ground - level(57)).abs() < 2e-8, "{name}: {ground}");
    }
    assert_eq!(theme.bar.panel.paint.shadow, palantir::Shadow::NONE);
    assert_eq!(theme.bar.panel.corners, menu.panel.corners);
    assert!(ui.widgets.modal.panel_material.is_none());
    assert_eq!(
        ui.widgets.modal.panel.paint.fill,
        p.node_bg.into(),
        "the modal sits on the card tier"
    );
    assert_eq!(
        ui.widgets.modal.scrim,
        Chrome::new(RgbaF32::hexa(0x00000080)),
        "palantir's half-clear dim"
    );
    assert_eq!(
        ui.widgets.modal.scrim_material,
        Some(Material::blur(4.0).with_fallback(RgbaF32::hexa(0x00000080))),
        "over a slight blur, a plain box of the dim while transparency is reduced"
    );
}

/// Every palantir widget resolves its text to the type scale's body, not to palantir's 16 px
/// default: the ambient size is the body tier, and no look pins a size of its own.
#[test]
fn every_palantir_widget_resolves_to_the_body_tier() {
    let SchemeTheme {
        own: theme,
        palantir,
    } = SchemeTheme::new(ColorScheme::Dark);
    let ui = &palantir;
    assert_eq!(ui.base.text.font_size, theme.font.body);
    let looks = [
        ("button", &ui.widgets.button.unselected),
        ("menu bar title", &ui.widgets.menu_bar.title.unselected),
        ("open menu bar title", &ui.widgets.menu_bar.title.selected),
        ("menu item", &ui.widgets.menu.item.unselected),
        ("selected menu item", &ui.widgets.menu.item.selected),
        ("selected tab", &ui.widgets.tabs.selected),
        ("unselected tab", &ui.widgets.tabs.unselected),
        ("text edit", &ui.widgets.text_edit.looks),
        ("unchecked checkbox", &ui.widgets.checkbox.toggle.unchecked),
        ("checked checkbox", &ui.widgets.checkbox.toggle.checked),
    ];
    for (widget, look) in looks {
        for state in [&look.normal, &look.hovered, &look.active, &look.disabled] {
            assert_eq!(
                state.text.apply(&ui.base.text).font_size,
                theme.font.body,
                "{widget}"
            );
        }
    }
    assert_eq!(
        ui.widgets.tooltip.text.apply(&ui.base.text).font_size,
        theme.font.body
    );
}

/// Every badge is legible against every other in each scheme, because a node's head can carry
/// several at once; and the kind mark wears no status hue, as a kind is not a status. A badge may
/// share a hue with a wire type or a status, as they never share a surface; two badges do, so this
/// is the pair the roster cannot be allowed to collapse. Like [`surfaces_stand_apart`], it is a
/// rule a table of colors cannot state about itself.
#[test]
fn badges_are_told_apart_from_each_other() {
    for scheme in ColorScheme::ALL {
        let theme = Theme::new(scheme);
        let (c, b) = (&theme.colors, &theme.badge);
        let badges = [
            ("accent", c.accent),
            ("badge_cache", b.cache),
            ("badge_kind", b.kind),
        ];
        for (i, (name, color)) in badges.iter().enumerate() {
            for (other_name, other) in &badges[i + 1..] {
                assert_ne!(
                    color, other,
                    "{scheme:?}: {name} and {other_name} share a hue, and a head can show both",
                );
            }
        }
        let s = &theme.status;
        let statuses = [s.success, s.info, s.busy, s.warning, s.error];
        assert!(
            !statuses.contains(&b.kind),
            "{scheme:?}: the kind mark wears a status hue"
        );
    }
}

/// The five surfaces meet in one view — a graph, the bar around it, a node, a hovered control, a
/// pressed one — so each must be darker than its partner by a step of the neutral ramp, 1.10:1.
/// The dark scheme climbs from the graph to the press; the light one lifts a node off the graph
/// as a white card and steps hover and press down past both grounds, as palantir rests a field
/// and a button on the hover fill over them, the graph the lighter of it and the surround. The
/// palette's generator checks this before it writes the file; this is the half that would catch
/// a hand-edited asset, and it is the one rule a table of colors cannot state about itself.
#[test]
fn surfaces_stand_apart() {
    let dark = Palette::load(ColorScheme::Dark);
    let light = Palette::load(ColorScheme::Light);
    let pairs = [
        ("dark canvas/surround", dark.canvas_bg, dark.surround_bg),
        ("dark surround/node", dark.surround_bg, dark.node_bg),
        ("dark node/mid", dark.node_bg, dark.element_mid),
        ("dark mid/strong", dark.element_mid, dark.element_strong),
        ("light surround/canvas", light.surround_bg, light.canvas_bg),
        ("light canvas/node", light.canvas_bg, light.node_bg),
        ("light mid/surround", light.element_mid, light.surround_bg),
        ("light strong/mid", light.element_strong, light.element_mid),
    ];
    for (name, darker, lighter) in pairs {
        assert!(darker.luminance() < lighter.luminance(), "{name}");
        // The generator's 1.10:1 on the 8-bit values the file holds; f32 rounding a few ulps under.
        assert!(darker.contrast_ratio(lighter) >= 1.0999, "{name}");
    }
}

/// A disabled menu row reads dimmer than a live row's shortcut hint on the menu's surface, so a
/// menu whose rows are all disabled does not read as live.
#[test]
fn a_disabled_row_is_dimmer_than_a_hint() {
    for scheme in ColorScheme::ALL {
        let p = Palette::load(scheme);
        let ratio = |ink: RgbaF32| ink.contrast_ratio(p.node_bg);
        assert!(
            ratio(p.text_disabled) < ratio(p.text_muted),
            "{scheme:?}: disabled {:.2}:1 against muted {:.2}:1",
            ratio(p.text_disabled),
            ratio(p.text_muted),
        );
    }
}

/// A constant's text reads at 4.5:1, WCAG 1.4.3's floor for text, over its selection and a number's
/// over its range fill as well, on each fill the box takes: at rest, hovered and pressed. Each wash
/// is a layer, which palantir blends in linear light.
#[test]
fn a_constants_text_reads_over_its_washes() {
    for scheme in ColorScheme::ALL {
        let SchemeTheme {
            own: theme,
            palantir,
        } = SchemeTheme::new(scheme);
        let editor = &theme.const_editor;
        let number = &editor.number;
        let washes = [
            ("range", &number.looks, number.range_fill),
            ("number selection", &number.looks, number.selection),
            (
                "field selection",
                &editor.field.looks,
                editor.field.selection,
            ),
        ];
        for (wash, looks, fill) in washes {
            for (chip, look) in [
                ("normal", &looks.normal),
                ("hovered", &looks.hovered),
                ("active", &looks.active),
            ] {
                let ground = look.chrome.paint.fill.as_solid().expect("a solid chip");
                let text = look.to_animated(palantir.base.text).text.color;
                let ratio = text.contrast_ratio(layered(fill, ground));
                assert!(ratio >= 4.5, "{scheme:?} {chip} {wash}: {ratio:.2}:1");
            }
        }
    }
}

/// `fill` drawn over the opaque `ground`, as palantir blends a layer.
fn layered(fill: RgbaF32, ground: RgbaF32) -> RgbaF32 {
    let over = |ink: f32, under: f32| under + (ink - under) * fill.a;
    RgbaF32::new(
        over(fill.r, ground.r),
        over(fill.g, ground.g),
        over(fill.b, ground.b),
        1.0,
    )
}

/// A value's box is the surround, a well in a dark node and a gray field on a light one, and its
/// range fill is the text ink at 14 % over it on the encoded values: on the dark scheme
/// `0.14 · 235 + 0.86 · 31 = 59.56`, #3c, and on the light one `0.14 · 38 + 0.86 · 231 = 203.98`,
/// #cc. A disabled one is at 10 %: `0.1 · 235 + 0.9 · 31 = 51.4`, #33, and
/// `0.1 · 38 + 0.9 · 231 = 211.7`, #d4.
#[test]
fn a_value_box_sits_on_the_surround_under_a_neutral_fill() {
    for (scheme, live, disabled) in [
        (ColorScheme::Dark, 0x3c3c3c, 0x333333),
        (ColorScheme::Light, 0xcccccc, 0xd4d4d4),
    ] {
        let theme = Theme::new(scheme);
        let number = &theme.const_editor.number;
        let ground = theme.colors.surround_bg;
        for look in [&number.looks.normal, &number.looks.disabled] {
            assert_eq!(look.chrome.paint.fill, ground.into(), "{scheme:?}");
        }
        for (fill, want) in [
            (number.range_fill, live),
            (number.range_fill_disabled, disabled),
        ] {
            let shown = layered(fill, ground).to_srgba8();
            assert_eq!(shown, SrgbaU8::hex(want), "{scheme:?}");
        }
    }
}

/// The accent marks the selection and the focus alone: a chip or a swatch that is on, a link and
/// the focused strip's cap wear neutral inks.
#[test]
fn the_accent_is_kept_for_the_selection_and_the_focus() {
    for scheme in ColorScheme::ALL {
        let p = Palette::load(scheme);
        let SchemeTheme {
            own: theme,
            palantir,
        } = SchemeTheme::new(scheme);
        assert_eq!(theme.colors.link, theme.ink.text, "{scheme:?}");
        assert_eq!(palantir.widgets.tabs.cap_focused, theme.ink.muted);
        assert_eq!(theme.colors.accent, p.accent);
        assert_eq!(theme.card_border(CardTier::Selected), p.accent);
        assert_eq!(palantir_bridge::palette(&p).border_focused, p.accent);
    }
}

/// Each scheme's theme is its own palette's, and the frame reads the one `Ui` shows.
#[test]
fn themes_hand_out_each_schemes_theme() {
    let themes = Themes::new();
    for scheme in ColorScheme::ALL {
        assert_eq!(
            themes.get(scheme).own.canvas.bg,
            Palette::load(scheme).canvas_bg,
            "{scheme:?}"
        );
    }
    let mut h = palantir::Harness::new(glam::UVec2::new(64, 64));
    let mut assets = h.assets();
    for scheme in ColorScheme::ALL {
        let loaded = themes.get(scheme).load(&mut assets);
        h.edit_settings(|settings| {
            *settings.theme_mut(scheme) = loaded;
            settings.preferences.scheme = palantir::Preference::Fixed(scheme);
        });
        h.frame(|_| {});
        let ui = h.window();
        assert_eq!(ui.color_scheme(), scheme);
        assert_eq!(
            themes.settled(ui).canvas.bg,
            Palette::load(scheme).canvas_bg
        );
    }
}

/// A turn of the scheme fades the canvas with palantir's widgets: its ground is the window's in each
/// scheme, so it is at every step between, and halfway it is neither end's.
#[test]
fn the_canvas_fades_with_the_window_around_it() {
    let mut h = palantir::Harness::new(glam::UVec2::new(64, 64));
    let mut assets = h.assets();
    let themes = Themes::new();
    h.edit_settings(|settings| {
        for scheme in ColorScheme::ALL {
            *settings.theme_mut(scheme) = themes.get(scheme).load(&mut assets);
        }
        settings.preferences.scheme = palantir::Preference::Fixed(ColorScheme::Dark);
    });
    let grounds = |h: &mut palantir::Harness| {
        let mut read = None;
        h.frame(|ui| {
            read = Some((ui.theme_part::<Theme>().canvas.bg, ui.theme().window_bg));
        });
        read.expect("the frame recorded")
    };
    let [light, dark] =
        [ColorScheme::Light, ColorScheme::Dark].map(|scheme| Palette::load(scheme).canvas_bg);
    // A change right after a window's first frame lands at once.
    for _ in 0..2 {
        assert_eq!(grounds(&mut h), (dark, dark));
    }

    h.edit_settings(|settings| {
        settings.preferences.scheme = palantir::Preference::Fixed(ColorScheme::Light);
    });
    assert_eq!(grounds(&mut h), (dark, dark), "the fade starts at the old");
    h.advance(Duration::from_millis(100));
    let (canvas, window) = grounds(&mut h);
    assert_eq!(canvas, window);
    assert_ne!(canvas, dark);
    assert_ne!(canvas, light);

    // An animation moves at most 0.1 s a frame, and this one takes 0.3 s.
    for _ in 0..3 {
        h.advance(Duration::from_millis(100));
        let (canvas, window) = grounds(&mut h);
        assert_eq!(canvas, window);
    }
    assert_eq!(grounds(&mut h), (light, light));
}

/// The broken-path look is palantir's text edit with every state's border in
/// the error color, at the width each state already had.
#[test]
fn the_error_path_field_recolors_every_border_and_keeps_its_width() {
    let SchemeTheme {
        own: theme,
        palantir,
    } = SchemeTheme::new(ColorScheme::Dark);
    let (base, error) = (&palantir.widgets.text_edit, &theme.field_error);
    for (base, error) in [
        (&base.looks.normal, &error.looks.normal),
        (&base.looks.hovered, &error.looks.hovered),
        (&base.looks.active, &error.looks.active),
        (&base.looks.disabled, &error.looks.disabled),
    ] {
        assert_eq!(error.chrome.paint.border.color, theme.status.error);
        assert_eq!(
            error.chrome.paint.border.width,
            base.chrome.paint.border.width
        );
        assert_ne!(base.chrome.paint.border.color, theme.status.error);
    }
}

fn custom(id: u128) -> DataType {
    DataType::Custom(CustomTypeId::from_u128(id))
}

/// What a typed port's color varies with — the declared type and the hover
/// flag — and what it must not vary with: the column it sits in.
#[test]
fn a_typed_ports_color_varies_by_type_and_hover_but_not_by_column() {
    let theme = Theme::new(ColorScheme::Dark);
    let types = [
        DataType::Float,
        DataType::Int,
        DataType::Bool,
        DataType::String,
    ];

    // Pairwise distinct, so no two declared types read as the same wire.
    for (i, a) in types.iter().enumerate() {
        for b in &types[i + 1..] {
            assert_ne!(
                theme.port_color(*a),
                theme.port_color(*b),
                "{a:?} and {b:?} share a color",
            );
        }
    }

    for data_type in &types {
        let rest = theme.port_color(*data_type);
        assert_ne!(
            rest,
            theme.port.paint(Hover::Over, rest),
            "{data_type:?} must visibly lift on hover",
        );
    }
}

/// Every port lifts through one rule, so an untyped input rests on its
/// untyped color and hovers to the same emphasis a typed one would.
#[test]
fn any_falls_back_to_the_untyped_input_color() {
    let t = Theme::new(ColorScheme::Dark);
    assert_eq!(t.port_color(DataType::Any), t.port.input);
    assert_eq!(
        t.port.paint(Hover::Over, t.port_color(DataType::Any)),
        color::toward(t.port.input, t.port.lift, 0.28)
    );
}

/// A custom type lands on the ramp slot its id names modulo the ramp's six, so ids 0 to 5 wear six
/// hues and id 6 wraps onto id 0's; an enum keys the same way. The two numbers wear two hues, not
/// two tints of one.
#[test]
fn custom_types_keyed_by_type_id() {
    let t = Theme::new(ColorScheme::Dark);
    let ramp = &t.type_colors.ramp;
    assert_eq!(ramp.len(), 6);
    for (id, hue) in (0..6).zip(ramp) {
        assert_eq!(t.port_color(custom(id)), *hue, "id {id}");
    }
    for one in 0..ramp.len() {
        for other in one + 1..ramp.len() {
            assert_ne!(
                ramp[one], ramp[other],
                "slots {one} and {other} share a hue"
            );
        }
    }
    assert_eq!(t.port_color(custom(6)), ramp[0], "id 6 wraps onto slot 0");
    assert_eq!(
        t.port_color(DataType::Enum(EnumId::from_u128(7))),
        ramp[1],
        "an enum keys onto the ramp as a custom type does: 7 % 6 = 1"
    );
    assert_ne!(t.type_colors.int, t.type_colors.float);
    // The lens image type bypasses the ramp for its owned hue, which no ramp entry may duplicate.
    let image_type = DataType::Custom(lens::IMAGE_TYPE_ID);
    assert_eq!(t.port_color(image_type), t.type_colors.image);
    assert!(!t.type_colors.ramp.contains(&t.type_colors.image));
}

/// A hovered port moves 28 % of its way to the scheme's lift and keeps its alpha: on the dark
/// scheme toward white, so a zero channel lands on 0 + (1 − 0)·0.28 = 0.28 and a full one stays
/// at 1; on the light one toward black, so a full channel lands on 1 + (0 − 1)·0.28 = 0.72. Either
/// way the hovered port stands further off the node's body than the resting one.
#[test]
fn a_port_lifts_toward_the_schemes_far_end_on_hover() {
    let green = RgbaF32::new(0.0, 1.0, 0.0, 0.5);
    for (scheme, lift, want) in [
        (ColorScheme::Dark, RgbaF32::WHITE, (0.28, 1.0, 0.28, 0.5)),
        (ColorScheme::Light, RgbaF32::BLACK, (0.0, 0.72, 0.0, 0.5)),
    ] {
        let t = Theme::new(scheme);
        assert_eq!(t.port.lift, lift, "{scheme:?}");
        let lifted = t.port.paint(Hover::Over, green);
        assert_eq!((lifted.r, lifted.g, lifted.b, lifted.a), want, "{scheme:?}");
        let body = t.card.fill;
        for rest in [t.port.event, t.port.input, t.type_colors.string] {
            let hovered = t.port.paint(Hover::Over, rest);
            assert!(
                hovered.contrast_ratio(body) > rest.contrast_ratio(body),
                "{scheme:?}: {rest:?} lifts off the body"
            );
            assert_eq!(
                t.port.paint(Hover::Rest, rest),
                rest,
                "at rest nothing lifts"
            );
        }
    }
    // The flag a caller holds maps onto the state.
    assert_eq!(
        (Hover::from(false), Hover::from(true)),
        (Hover::Rest, Hover::Over)
    );
}

/// A hovered link moves half its way to the scheme's lift, so it reads lit on either ground: on
/// a node's body it stands further off than the resting link.
#[test]
fn a_link_lifts_halfway_toward_the_schemes_far_end() {
    for scheme in ColorScheme::ALL {
        let t = Theme::new(scheme);
        let (link, hovered) = (t.colors.link, t.colors.link_hovered);
        assert_eq!(hovered, color::toward(link, t.port.lift, 0.5), "{scheme:?}");
        assert!(
            hovered.contrast_ratio(t.card.fill) > link.contrast_ratio(t.card.fill),
            "{scheme:?}"
        );
    }
}

/// The light scheme's popups hold their dark ink with a floor under the frost, the dark scheme's
/// their light ink with a ceiling, so a black page cannot sink a light popup's ground under its
/// ink nor a white page lift a dark one's over it.
#[test]
fn a_frosted_popup_bounds_its_backdrop_on_the_side_its_ink_needs() {
    for (scheme, floor, ceiling) in [
        (ColorScheme::Dark, false, true),
        (ColorScheme::Light, true, false),
    ] {
        let palantir = SchemeTheme::new(scheme).palantir;
        let material = palantir.widgets.menu.material.expect("frosted");
        assert_eq!(material.min_luminance.is_some(), floor, "{scheme:?}");
        assert_eq!(material.max_luminance.is_some(), ceiling, "{scheme:?}");
    }
}

/// The viewer registers its checker tile once and keeps it across a turn of the scheme, so both
/// schemes paint one checker: a transparency reference, the same in every theme.
#[test]
fn both_schemes_paint_one_checker() {
    let [light, dark] = [ColorScheme::Light, ColorScheme::Dark].map(|s| Theme::new(s).viewer);
    assert_eq!(light.checker_light, dark.checker_light);
    assert_eq!(light.checker_dark, dark.checker_dark);
}

/// The tile is the theme's two checker inks, `#4d4d4d` and `#333333`, as one period.
#[test]
fn the_checker_is_one_2x2_period() {
    const L: u8 = 0x4d;
    const D: u8 = 0x33;
    #[rustfmt::skip]
    let expected = [
        L, L, L, 255,  D, D, D, 255,
        D, D, D, 255,  L, L, L, 255,
    ];
    assert_eq!(
        Theme::new(ColorScheme::Dark).viewer.checker(),
        palantir::Image::from_srgba8(glam::UVec2::splat(2), expected.to_vec())
            .expect("2×2 RGBA8 is 16 bytes")
    );
}

/// palantir's recipes read the theme's own steps, and palantir's
/// `every_recipe_reads_its_geometry_from_the_metrics` holds each of its recipes to its step, so
/// every padding, radius, line and floating shadow palantir's widgets wear is darkroom's: a
/// palantir control lines up with a darkroom one beside it.
#[test]
fn every_palantir_padding_and_radius_is_on_the_scale() {
    let SchemeTheme {
        own: theme,
        palantir,
    } = SchemeTheme::new(ColorScheme::Dark);
    let ui = &palantir;
    let SpaceSteps { xs, sm, md, .. } = theme.space;
    let RadiusSteps {
        mark,
        control,
        float,
        ..
    } = theme.radius;
    assert_eq!(ui.base.text.font_size, theme.font.body);
    assert_eq!(ui.widgets.menu.panel.paint.shadow, theme.elevation.floating);
    // The tab strip starts its tabs at the surround's inset, as the menu bar starts its titles.
    assert_eq!(
        palantir.widgets.tabs.strip_padding.left(),
        theme.surround_inset()
    );
    assert_eq!(ui.widgets.dock.preview.corners, Corners::all(mark));
    // A dragged tab's ghost is a tab lifted off its strip; a value's box is a field's.
    assert_eq!(ui.widgets.dock.ghost_padding, ui.widgets.tabs.chip_padding);
    assert_eq!(
        theme.const_editor.button.defaults.padding,
        ui.widgets.text_edit.defaults.padding
    );
    // The values the bridge picks, not only that each is a step: a field and the button beside
    // it share a height, and a menu rounds like a floating surface.
    assert_eq!(
        ui.widgets.button.defaults.padding.to_array(),
        [md, xs, md, xs]
    );
    assert_eq!(
        ui.widgets.text_edit.defaults.padding.to_array(),
        [sm, xs, sm, xs]
    );
    assert_eq!(ui.widgets.menu.panel.corners.to_array(), [float; 4]);
    assert_eq!(ui.widgets.tabs.strip_padding.to_array(), [sm, xs, sm, 0.0]);
    assert_eq!(ui.widgets.menu_bar.bar_padding.to_array(), [sm, xs, sm, xs]);
    assert_eq!(
        ui.widgets.tabs.chip_padding,
        ui.widgets.menu.item.defaults.padding
    );
    assert_eq!(
        ui.widgets.menu_bar.title.defaults.padding,
        ui.widgets.tabs.chip_padding
    );
    assert_eq!(ui.widgets.menu_bar.gap, xs);
    assert_eq!(ui.widgets.tabs.chip_padding.to_array(), [md, sm, md, sm]);
    assert_eq!(
        (
            ui.widgets.tabs.gap,
            ui.widgets.tabs.label_gap,
            ui.widgets.tabs.trailing_inset
        ),
        (xs, sm, xs)
    );
    assert_eq!(
        ui.widgets.tabs.close.hovered.chrome.corners.to_array(),
        [control; 4]
    );
}

/// A tab chip is a bare button with a menu title's fills, as the two share the surround: no fill at
/// rest, `element_mid` under the pointer and `element_strong` pressed; its close button lifts on
/// `element_strong`, the one fill that shows on a hovered chip. Its close button is the icon set's `Cross` in a 12 px
/// box, 12 of 24 grid units across at the set's 2-unit stroke: a 6 px cross of 1 px strokes, shown
/// on the selected chip and the one under the pointer.
#[test]
fn a_tab_chip_and_its_close_button_are_bare() {
    let palantir = SchemeTheme::new(ColorScheme::Dark).palantir;
    let tabs = &palantir.widgets.tabs;
    let looks = &tabs.unselected;
    assert_eq!(looks.normal.chrome.paint.fill, Chrome::NONE.paint.fill);
    assert_eq!(looks.disabled.chrome.paint.fill, Chrome::NONE.paint.fill);
    let titles = &palantir.widgets.menu_bar.title.unselected;
    assert_eq!(
        looks.hovered.chrome.paint.fill,
        titles.hovered.chrome.paint.fill
    );
    assert_eq!(
        looks.active.chrome.paint.fill,
        titles.active.chrome.paint.fill
    );
    assert_eq!(
        tabs.close.hovered.chrome.paint.fill,
        titles.active.chrome.paint.fill
    );
    assert_ne!(
        tabs.close.hovered.chrome.paint.fill,
        looks.hovered.chrome.paint.fill
    );
    assert_eq!(
        tabs.close.normal.chrome,
        Chrome::NONE.with_corners(tabs.close.hovered.chrome.corners)
    );
    assert_eq!(
        (
            tabs.close_size,
            tabs.close_glyph_span,
            tabs.close_glyph_width
        ),
        (18.0, 6.0, 1.0)
    );
    assert_eq!(tabs.close_shown, CloseShown::SelectedOrHovered);
}

/// Only a status that asks for attention frames the node: one in progress, one the run could
/// not feed, and the one that failed. A good run, a cache hit and a node a failure stopped keep
/// the resting shadow; their inks still tell them apart in the footer.
#[test]
fn only_a_status_that_asks_for_attention_frames_the_node() {
    let theme = Theme::new(ColorScheme::Dark);
    let s = &theme.status;
    let cases = [
        (ExecStatus::None, None, theme.ink.muted),
        (ExecStatus::Cached, None, s.info),
        (ExecStatus::Executed(0.5), None, s.success),
        (
            ExecStatus::Skipped(SkipCause::Upstream),
            None,
            theme.ink.muted,
        ),
        (
            ExecStatus::Running {
                since: std::time::Instant::now(),
                step: None,
            },
            Some(s.busy),
            s.busy,
        ),
        (
            ExecStatus::MissingInputs(vec![PortId::new(1)]),
            Some(s.warning),
            s.warning,
        ),
        (ExecStatus::Errored(None), Some(s.error), s.error),
    ];
    for (status, frame, ink) in cases {
        assert_eq!(theme.exec_frame(&status), frame, "{status:?} frame");
        assert_eq!(theme.exec_ink(&status), ink, "{status:?} ink");
    }
}

/// No untyped port takes a hue a run status, an alarm or a data type spends: an event is not the
/// Bool and error red, and an untyped input is not the String and success green, so a port on a
/// framed node reads as a port, and an untyped input as no type. Busy is left out: it and the
/// untyped input share the neutral, each as no verdict and no type, in forms that differ,
/// a spinner and a halo against a hollow ring.
#[test]
fn no_untyped_port_borrows_a_status_or_a_type_hue() {
    for scheme in ColorScheme::ALL {
        let t = Theme::new(scheme);
        let s = &t.status;
        let statuses = [
            s.success,
            s.info,
            s.warning,
            s.error,
            t.canvas.wire_broken,
            t.canvas.breaker_stroke,
        ];
        let hues = &t.type_colors;
        let types = [
            hues.boolean,
            hues.int,
            hues.float,
            hues.string,
            hues.path,
            hues.image,
        ];
        for (name, port) in [("event", t.port.event), ("untyped input", t.port.input)] {
            assert!(
                !statuses.contains(&port),
                "the {name} port wears a status hue"
            );
            assert!(!types.contains(&port), "the {name} port wears a type hue");
            assert!(
                !hues.ramp.contains(&port),
                "the {name} port wears a ramp hue"
            );
        }
    }
}

/// A wash composites on the encoded values, as the review drew it: the error ink `#ff8b8c` at
/// 14 % over the canvas `#141414` is `0.14·255 + 0.86·20 = 52.9`, `0.14·139 + 0.86·20 = 36.66`
/// and `0.14·140 + 0.86·20 = 36.8`, so `#352525`, where a linear blend lands near `#653c3c`.
#[test]
fn a_wash_composites_on_the_encoded_values() {
    let theme = Theme::new(ColorScheme::Dark);
    assert_eq!(
        theme.status.error.to_srgba8(),
        SrgbaU8::hex(0xff8b8c),
        "premise"
    );
    assert_eq!(
        theme.canvas.bg.to_srgba8(),
        SrgbaU8::hex(0x141414),
        "premise"
    );
    assert_eq!(
        color::wash(theme.status.error, 0.14, theme.canvas.bg).to_srgba8(),
        SrgbaU8::hex(0x352525)
    );
    assert_eq!(
        color::wash(theme.status.error, 0.0, theme.canvas.bg).to_srgba8(),
        SrgbaU8::hex(0x141414)
    );
}

/// A port glyph hangs on the body's edge and takes no room in its cell, so every label starts at
/// the column inset, the border plus `space.md`, as the header's title does: the glyph's left
/// edge sits a radius out from the body's edge, and its margins, width and the cell's gap sum to
/// zero, for the plain 12 px circle, a required input's bigger one, and on either side.
#[test]
fn a_port_glyph_hangs_on_the_edge_and_leaves_its_label_at_the_inset() {
    let theme = Theme::new(ColorScheme::Dark);
    let inset = theme.card.border_width + theme.port.col_pad_x;
    assert_eq!(inset, theme.card.border_width + theme.space.md);
    // A required input's disc: the 12 px port and a 2 px ring each side, 12 + 2 × 2 = 16.
    let enlarged = port_glyph::enlarged_diameter(theme.port.size, theme.stroke.line);
    assert_eq!(enlarged, 16.0);
    for radius in [theme.port.radius(), enlarged * 0.5] {
        let input = theme.port_margin(PortKind::Input, radius);
        let [left, _, right, _] = input.to_array();
        // From the body's outer edge: the cell starts at the inset, the glyph a margin before it.
        assert_eq!(inset + left, -radius, "the glyph's center is on the edge");
        assert_eq!(
            left + 2.0 * radius + right + theme.space.xs,
            0.0,
            "{radius}"
        );
        let output = theme.port_margin(PortKind::Output, radius);
        assert_eq!(output.to_array(), [right, 0.0, left, 0.0], "mirrored");
    }
}

/// A wire is never thinner than 2.5 px on screen: at 50 % its world width doubles to 5 so the
/// screen keeps 2.5; at 100 % it is 2.5; at 200 % it zooms with the canvas, 2.5 in the world and
/// 5 on screen.
#[test]
fn a_wire_keeps_its_width_on_screen_when_zoomed_out() {
    let canvas = Theme::new(ColorScheme::Dark).canvas;
    assert_eq!(canvas.wire, 2.5);
    for (zoom, world, screen) in [(0.5, 5.0, 2.5), (1.0, 2.5, 2.5), (2.0, 2.5, 5.0)] {
        assert_eq!(canvas.wire_at(zoom), world, "{zoom}");
        assert_eq!(canvas.wire_at(zoom) * zoom, screen, "{zoom}");
    }
}
