//! [`StatedCfa`]: what a header says of the sensor's color pattern.

use fits_well::header::Header;

use crate::image::cfa::bayer_pattern::BayerPattern;
use crate::image::cfa::cfa_type::CfaType;
use crate::image::cfa::mosaic::Mosaic;
use crate::image::cfa::xtrans_pattern::XTransPattern;
use crate::image::metadata::image_provenance::RowOrder;
use crate::io::fits::error::{FitsLoadError, FitsRefusal};
use crate::io::fits::fits_load_config::UndeclaredCfa;
use crate::io::fits::metadata::{XTRANS_ROW, read_row_order};

/// What a header says of the sensor's color pattern.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StatedCfa {
    /// Nothing, or a word for nothing: no capture program says that a sensor is mono.
    Absent,
    /// `BAYERPAT = 'TRUE'`: a mosaic of no stated phase.
    Unphased,
    /// A pattern, in the phase of the rows as stored.
    Stated(CfaType),
}

/// The sensor pattern a single-plane image is read as.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct SensorCfa {
    pub(crate) cfa_type: CfaType,
    pub(crate) origin: CfaOrigin,
}

/// Who named a [`SensorCfa`]'s pattern.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CfaOrigin {
    Header,
    /// The load's [`UndeclaredCfa`].
    Config,
    /// Nobody: the image is mono unless its pixels show a mosaic.
    Inferred,
}

impl SensorCfa {
    /// The pattern of an image `height` rows high, `undeclared` standing in for one its `header`
    /// does not name. `height` is the decoded image's, not `NAXIS2`, which counts tile rows in a
    /// tile-compressed HDU.
    pub(crate) fn read(
        header: &Header,
        height: usize,
        undeclared: UndeclaredCfa,
    ) -> Result<Self, FitsLoadError> {
        let (cfa_type, origin) = match (StatedCfa::read(header, height)?, undeclared) {
            (StatedCfa::Stated(cfa_type), _) => (cfa_type, CfaOrigin::Header),
            (StatedCfa::Absent | StatedCfa::Unphased, UndeclaredCfa::Pattern(mosaic)) => (
                CfaType::Mosaic(Placement::read(header, height)?.stored(mosaic)),
                CfaOrigin::Config,
            ),
            (StatedCfa::Unphased, UndeclaredCfa::Infer | UndeclaredCfa::Mono) => {
                return Err(FitsRefusal::UnstatedBayerPhase.into());
            }
            (StatedCfa::Absent, UndeclaredCfa::Mono) => (CfaType::Mono, CfaOrigin::Config),
            (StatedCfa::Absent, UndeclaredCfa::Infer) => (CfaType::Mono, CfaOrigin::Inferred),
        };
        Ok(Self { cfa_type, origin })
    }
}

impl StatedCfa {
    fn read(header: &Header, height: usize) -> Result<Self, FitsLoadError> {
        let bayer = match header.get_text("CFATYPE")? {
            Some(value) if value.eq_ignore_ascii_case("MONO") => {
                return Ok(Self::Stated(CfaType::Mono));
            }
            Some(value) if value.eq_ignore_ascii_case("XTRANS") => {
                return Ok(Self::Stated(CfaType::Mosaic(Mosaic::XTrans(
                    read_xtrans_rows(header)?,
                ))));
            }
            Some(value) if value.eq_ignore_ascii_case("BAYER") => true,
            Some(value) => {
                return Err(FitsRefusal::CfaTypeKeyword {
                    value: value.to_owned(),
                }
                .into());
            }
            None => false,
        };
        match read_bayerpat(header.get_text("BAYERPAT")?.unwrap_or_default())? {
            Bayerpat::NoPattern if bayer => Err(FitsRefusal::MissingBayerPattern.into()),
            Bayerpat::NoPattern => Ok(Self::Absent),
            Bayerpat::Unphased => Ok(Self::Unphased),
            Bayerpat::Mosaic(mosaic) => Ok(Self::Stated(CfaType::Mosaic(
                Placement::read(header, height)?.stored(mosaic),
            ))),
        }
    }
}

/// What the value of a `BAYERPAT` names, in the convention it is written in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Bayerpat {
    NoPattern,
    Unphased,
    Mosaic(Mosaic),
}

/// MaxIm DL writes `INVALID` or `NONE` for a mono frame, which Siril skips
/// (`fits_keywords.c`, `bayer_pattern_read`); 36 letters are Siril's form of an X-Trans pattern, its
/// six rows in turn.
fn read_bayerpat(stated: &str) -> Result<Bayerpat, FitsLoadError> {
    let value = stated.trim();
    if value.is_empty()
        || value.eq_ignore_ascii_case("INVALID")
        || value.eq_ignore_ascii_case("NONE")
    {
        return Ok(Bayerpat::NoPattern);
    }
    if value.eq_ignore_ascii_case("TRUE") {
        return Ok(Bayerpat::Unphased);
    }
    if let Some(pattern) = BayerPattern::from_bayerpat(value) {
        return Ok(Bayerpat::Mosaic(Mosaic::Bayer(pattern)));
    }
    let refused = || {
        FitsLoadError::from(FitsRefusal::BayerPattern {
            value: stated.to_owned(),
        })
    };
    let letters: &[u8; 36] = value.as_bytes().try_into().map_err(|_len| refused())?;
    let mut rows = [[0; 6]; 6];
    for (color, letter) in rows.as_flattened_mut().iter_mut().zip(letters) {
        *color = match letter.to_ascii_uppercase() {
            b'R' => 0,
            b'G' => 1,
            b'B' => 2,
            _ => return Err(refused()),
        };
    }
    XTransPattern::checked(rows)
        .map(|pattern| Bayerpat::Mosaic(Mosaic::XTrans(pattern)))
        .map_err(|error| FitsRefusal::XTransPattern(error).into())
}

/// Where a pattern given in `BAYERPAT`'s convention lies on the rows as stored: it describes the
/// image top-down, which is as stored where the file states no order, and starts `XBAYROFF` and
/// `YBAYROFF` photosites into it.
#[derive(Debug, Clone, Copy)]
struct Placement {
    order: RowOrder,
    height: usize,
    x_offset: i64,
    y_offset: i64,
}

impl Placement {
    fn read(header: &Header, height: usize) -> Result<Self, FitsLoadError> {
        Ok(Self {
            order: read_row_order(header)?.unwrap_or(RowOrder::TopDown),
            height,
            x_offset: header.get_integer("XBAYROFF")?.unwrap_or(0),
            y_offset: header.get_integer("YBAYROFF")?.unwrap_or(0),
        })
    }

    /// `mosaic` in the phase of the stored rows. The offsets are in stored coordinates, so they
    /// compose after the row-order correction, as in Siril's `compile_XTrans_pattern`.
    fn stored(self, mosaic: Mosaic) -> Mosaic {
        match mosaic {
            Mosaic::Bayer(pattern) => {
                let mut pattern = top_down_phase(pattern, self.order, self.height);
                if self.y_offset & 1 != 0 {
                    pattern = pattern.flip_vertical();
                }
                if self.x_offset & 1 != 0 {
                    pattern = pattern.flip_horizontal();
                }
                Mosaic::Bayer(pattern)
            }
            Mosaic::XTrans(pattern) => {
                let given = pattern.rows();
                let source = |idx: usize, offset: i64| {
                    (idx as i64 - offset.rem_euclid(6)).rem_euclid(6) as usize
                };
                let rows = std::array::from_fn(|y| {
                    let row = source(y, self.y_offset);
                    let row = match self.order {
                        RowOrder::TopDown => row,
                        // Stored row `f` is shown as row `height - 1 - f`.
                        RowOrder::BottomUp => (self.height % 6 + 5 - row) % 6,
                    };
                    std::array::from_fn(|x| given[row][source(x, self.x_offset)])
                });
                Mosaic::XTrans(
                    XTransPattern::checked(rows)
                        .expect("a flip and a shift of an X-Trans pattern are X-Trans patterns"),
                )
            }
        }
    }
}

/// `pattern`, the phase of the first stored row, as the phase of the first row top-down, the
/// convention `BAYERPAT` is written in. File row `f` of a `BOTTOM-UP` frame is displayed row
/// `H - 1 - f`, so the two differ only when `H` is even: for odd `H` (LibRaw reports 4015 for the
/// EOS 1500D) the pattern already matches the stored rows. The map is its own inverse.
pub(super) fn top_down_phase(
    pattern: BayerPattern,
    order: RowOrder,
    height: usize,
) -> BayerPattern {
    if order == RowOrder::BottomUp && height.is_multiple_of(2) {
        pattern.flip_vertical()
    } else {
        pattern
    }
}

/// The pattern of the six keywords `XTRNROW0` to `XTRNROW5`.
fn read_xtrans_rows(header: &Header) -> Result<XTransPattern, FitsLoadError> {
    let mut pattern = [[0u8; 6]; 6];
    for (row, values) in pattern.iter_mut().enumerate() {
        let refused = || FitsLoadError::from(FitsRefusal::XTransRow { row });
        let value = header
            .get_text(XTRANS_ROW.indexed(row)?)?
            .ok_or_else(refused)?;
        if value.len() != 6 {
            return Err(refused());
        }
        for (col, byte) in value.bytes().enumerate() {
            values[col] = match byte {
                b'0'..=b'2' => byte - b'0',
                _ => return Err(refused()),
            };
        }
    }
    XTransPattern::checked(pattern).map_err(|error| FitsRefusal::XTransPattern(error).into())
}

#[cfg(test)]
mod tests {
    use fits_well::header::Header;

    use crate::image::cfa::bayer_pattern::BayerPattern;
    use crate::image::cfa::cfa_type::CfaType;
    use crate::image::cfa::mosaic::Mosaic;
    use crate::image::cfa::xtrans_pattern::XTransPattern;
    use crate::internals::fits::fits_refusal;
    use crate::io::fits::error::{FitsLoadError, FitsRefusal};
    use crate::io::fits::fits_load_config::UndeclaredCfa;
    use crate::io::fits::metadata::stated_cfa::{CfaOrigin, SensorCfa};

    const MONO: CfaType = CfaType::Mono;
    const XTRANS_ROWS: [[u8; 6]; 6] = [
        [1, 1, 0, 1, 1, 2],
        [1, 1, 2, 1, 1, 0],
        [2, 0, 1, 0, 2, 1],
        [1, 1, 2, 1, 1, 0],
        [1, 1, 0, 1, 1, 2],
        [0, 2, 1, 2, 0, 1],
    ];
    /// [`XTRANS_ROWS`] as Siril writes them.
    const XTRANS_LETTERS: &str = "GGRGGBGGBGGRBRGRBGGGBGGRGGRGGBRBGBRG";

    const fn bayer(pattern: BayerPattern) -> CfaType {
        CfaType::Mosaic(Mosaic::Bayer(pattern))
    }

    fn header(entries: &[(&str, &str)]) -> Header {
        let mut header = Header::new();
        for &(keyword, value) in entries {
            header.set(keyword, value).unwrap();
        }
        header
    }

    fn read(
        entries: &[(&str, &str)],
        undeclared: UndeclaredCfa,
    ) -> Result<SensorCfa, FitsLoadError> {
        SensorCfa::read(&header(entries), 4, undeclared)
    }

    /// The pattern `header` states for an image `height` rows high.
    fn stated(header: &Header, height: usize) -> CfaType {
        let cfa = SensorCfa::read(header, height, UndeclaredCfa::Infer).unwrap();
        assert_eq!(cfa.origin, CfaOrigin::Header, "{header:?}");
        cfa.cfa_type
    }

    /// No pattern, in each way a program writes one, is mono by inference, mono by the config, or
    /// the config's mosaic; `'TRUE'` names a mosaic, so it takes a mosaic alone; and a pattern the
    /// header names wins over each.
    #[test]
    fn the_config_stands_in_for_a_pattern_the_header_does_not_name() {
        use UndeclaredCfa::{Infer, Mono, Pattern};
        let grbg = Pattern(Mosaic::Bayer(BayerPattern::Grbg));
        for entries in [
            &[][..],
            &[("BAYERPAT", "")],
            &[("BAYERPAT", "   ")],
            &[("BAYERPAT", "INVALID")],
            &[("BAYERPAT", "None")],
        ] {
            for (undeclared, cfa_type, origin) in [
                (Infer, MONO, CfaOrigin::Inferred),
                (Mono, MONO, CfaOrigin::Config),
                (grbg, bayer(BayerPattern::Grbg), CfaOrigin::Config),
            ] {
                assert_eq!(
                    read(entries, undeclared).unwrap(),
                    SensorCfa { cfa_type, origin },
                    "{entries:?} under {undeclared:?}"
                );
            }
        }
        let unphased = &[("BAYERPAT", "TRUE")];
        for undeclared in [Infer, Mono] {
            assert_eq!(
                fits_refusal(read(unphased, undeclared).unwrap_err()),
                FitsRefusal::UnstatedBayerPhase,
                "{undeclared:?}"
            );
        }
        assert_eq!(
            read(unphased, grbg).unwrap(),
            SensorCfa {
                cfa_type: bayer(BayerPattern::Grbg),
                origin: CfaOrigin::Config,
            }
        );
        // Bottom-up at an even height, GR over BG reads BG over GR: BGGR.
        assert_eq!(
            read(&[("BAYERPAT", "TRUE"), ("ROWORDER", "BOTTOM-UP")], grbg)
                .unwrap()
                .cfa_type,
            bayer(BayerPattern::Bggr)
        );
        for undeclared in [Infer, Mono, grbg] {
            for (entries, cfa_type) in [
                (&[("BAYERPAT", "BGGR")][..], bayer(BayerPattern::Bggr)),
                (&[("BAYERPAT", " bggr ")], bayer(BayerPattern::Bggr)),
                (&[("CFATYPE", "MONO")], MONO),
            ] {
                assert_eq!(
                    read(entries, undeclared).unwrap(),
                    SensorCfa {
                        cfa_type,
                        origin: CfaOrigin::Header,
                    },
                    "{entries:?} under {undeclared:?}"
                );
            }
        }
    }

    /// `BAYERPAT` describes the image top-down, so at an even height file row 0 of a bottom-up
    /// frame holds the G/B row of RGGB and the file reads GBRG, where at an odd one, as LibRaw's
    /// 4015 rows of the EOS 1500D, it holds the row the pattern starts on. An odd `YBAYROFF` is the
    /// same flip and cancels it, an odd `XBAYROFF` swaps the columns, and an even one changes
    /// nothing. The height is the decoded image's, never `NAXIS2`, which counts tile rows in a
    /// compressed HDU: an fpacked frame of 4175 rows in tiles of 100 declares 42.
    #[test]
    fn a_bayer_phase_follows_the_row_order_and_the_offsets() {
        use BayerPattern::{Bggr, Gbrg, Grbg, Rggb};
        for (order, height, x_offset, y_offset, expected) in [
            (None, 4, 0, 0, Rggb),
            (None, 5, 0, 0, Rggb),
            (Some("TOP-DOWN"), 4, 0, 0, Rggb),
            (Some("TOP-DOWN"), 5, 0, 0, Rggb),
            (Some("BOTTOM-UP"), 4, 0, 0, Gbrg),
            (Some("BOTTOM-UP"), 4015, 0, 0, Rggb),
            (Some("BOTTOM-UP"), 4, 0, 1, Rggb),
            (Some("BOTTOM-UP"), 5, 0, 1, Gbrg),
            (None, 4, 1, 0, Grbg),
            (None, 4, 1, 1, Bggr),
            (None, 4, 2, -2, Rggb),
            (None, 4, 0, -1, Gbrg),
        ] {
            let mut header = header(&[("BAYERPAT", "RGGB")]);
            if let Some(order) = order {
                header.set("ROWORDER", order).unwrap();
            }
            header.set("XBAYROFF", x_offset).unwrap();
            header.set("YBAYROFF", y_offset).unwrap();
            assert_eq!(
                stated(&header, height),
                bayer(expected),
                "{order:?}, {height} rows, offset {x_offset}, {y_offset}"
            );
        }
        let mut tiled = header(&[("BAYERPAT", "RGGB"), ("ROWORDER", "BOTTOM-UP")]);
        tiled.set("NAXIS2", 42).unwrap();
        assert_eq!(stated(&tiled, 4175), bayer(Rggb));
        assert_eq!(stated(&tiled, 4176), bayer(Gbrg));
    }

    /// Siril's 36 letters, row by row, moved as its reader moves them. Stored row `f` of a
    /// bottom-up frame of `H` rows is row `H − 1 − f` of the pattern: at 12 rows its rows turned
    /// over, at 13 row 0 first and then the rest turned over. An offset moves the pattern on by
    /// itself: `YBAYROFF = 1` puts row 5 first, and `XBAYROFF = 1` its last column.
    #[test]
    fn an_xtrans_pattern_follows_the_row_order_and_the_offsets() {
        for (order, height, x_offset, y_offset, rows) in [
            ("TOP-DOWN", 12, 0, 0, [0, 1, 2, 3, 4, 5]),
            ("BOTTOM-UP", 12, 0, 0, [5, 4, 3, 2, 1, 0]),
            ("BOTTOM-UP", 13, 0, 0, [0, 5, 4, 3, 2, 1]),
            ("BOTTOM-UP", 16, 0, 0, [3, 2, 1, 0, 5, 4]),
            ("TOP-DOWN", 12, 0, 1, [5, 0, 1, 2, 3, 4]),
            ("TOP-DOWN", 12, 0, -1, [1, 2, 3, 4, 5, 0]),
            ("BOTTOM-UP", 12, 0, 1, [0, 5, 4, 3, 2, 1]),
            ("TOP-DOWN", 12, 1, 0, [0, 1, 2, 3, 4, 5]),
            ("TOP-DOWN", 12, 7, 6, [0, 1, 2, 3, 4, 5]),
        ] {
            let mut header = header(&[("BAYERPAT", XTRANS_LETTERS), ("ROWORDER", order)]);
            header.set("XBAYROFF", x_offset).unwrap();
            header.set("YBAYROFF", y_offset).unwrap();
            let expected = rows.map(|row: usize| {
                let mut row = XTRANS_ROWS[row];
                row.rotate_right(usize::try_from(x_offset).unwrap() % 6);
                row
            });
            assert_eq!(
                stated(&header, height),
                CfaType::Mosaic(Mosaic::XTrans(XTransPattern::new(expected))),
                "{order}, {height} rows, offset {x_offset}, {y_offset}"
            );
        }
    }

    /// Each rule a stated pattern is held to is refused as its own case: a type or a pattern no
    /// reader knows, a Bayer type without its phase, an X-Trans row missing, short or of a digit
    /// past 2, and six rows of no layout, in digits as in letters.
    #[test]
    fn a_pattern_no_reader_knows_is_refused_as_its_own_case() {
        let refusal = |header: &Header| {
            fits_refusal(SensorCfa::read(header, 6, UndeclaredCfa::Infer).unwrap_err())
        };
        let xtrans = |rows: [&str; 6]| {
            let names = [
                "XTRNROW0", "XTRNROW1", "XTRNROW2", "XTRNROW3", "XTRNROW4", "XTRNROW5",
            ];
            let mut entries = vec![("CFATYPE", "XTRANS")];
            entries.extend(names.into_iter().zip(rows));
            header(&entries)
        };
        let valid = ["110112", "112110", "201021", "112110", "110112", "021201"];
        assert_eq!(
            stated(&xtrans(valid), 6),
            CfaType::Mosaic(Mosaic::XTrans(XTransPattern::new(XTRANS_ROWS)))
        );
        let mut short = valid;
        short[3] = "11211";
        let mut digit = valid;
        digit[5] = "021203";
        let unread = |value: &str| FitsRefusal::BayerPattern {
            value: value.to_owned(),
        };
        let yellow = XTRANS_LETTERS.replacen('B', "Y", 1);
        for (header, expected) in [
            (
                header(&[("CFATYPE", "QUAD")]),
                FitsRefusal::CfaTypeKeyword {
                    value: "QUAD".to_owned(),
                },
            ),
            (
                header(&[("CFATYPE", "BAYER")]),
                FitsRefusal::MissingBayerPattern,
            ),
            (
                header(&[("CFATYPE", "BAYER"), ("BAYERPAT", "INVALID")]),
                FitsRefusal::MissingBayerPattern,
            ),
            (header(&[("BAYERPAT", "RGBG")]), unread("RGBG")),
            (header(&[("BAYERPAT", &yellow)]), unread(&yellow)),
            (
                header(&[("BAYERPAT", &XTRANS_LETTERS[..35])]),
                unread(&XTRANS_LETTERS[..35]),
            ),
            (
                header(&[("CFATYPE", "XTRANS")]),
                FitsRefusal::XTransRow { row: 0 },
            ),
            (xtrans(short), FitsRefusal::XTransRow { row: 3 }),
            (xtrans(digit), FitsRefusal::XTransRow { row: 5 }),
        ] {
            assert_eq!(refusal(&header), expected);
        }
        let green = "G".repeat(36);
        for header in [xtrans(["111111"; 6]), header(&[("BAYERPAT", &green)])] {
            assert!(matches!(refusal(&header), FitsRefusal::XTransPattern(_)));
        }
    }
}
