//! [`ShownValue`]: an input's constant as the editor shows it, on the node and in the inspector.

use std::fmt;
use std::fmt::{Display, Formatter};

use scenarium::ConstValue;

use crate::gui::format::path_preview::PathPreview;

/// What an input with nothing in it reads, on the node and in the inspector.
pub(crate) const UNSET: &str = "\u{2014}";

/// The decimals a float shows, the node's field as every other reader, so one value never shows two
/// ways: the fewest, from 3, that print it within 0.5 %, which three significant digits always do,
/// so a small value does not read 0. At most 15, the most a palantir field shows.
pub(crate) fn float_decimals(value: f64) -> usize {
    const LEAST: usize = 3;
    const MOST: usize = 15;
    let mut scale = 1000.0;
    let mut decimals = LEAST;
    // From 1 up, three decimals are always that close, and no product overflows below.
    while value.abs() < 1.0 && decimals < MOST {
        let printed = (value * scale).round() / scale;
        if (printed - value).abs() <= 0.005 * value.abs() {
            break;
        }
        scale *= 10.0;
        decimals += 1;
    }
    decimals
}

/// A constant by its own kind: a float at [`float_decimals`], a path by its file name, several by
/// their count, nothing as [`UNSET`]. Rendered on demand, so a per-frame label builds no `String`.
#[derive(Clone, Copy, Debug)]
pub(crate) struct ShownValue<'a>(pub(crate) &'a ConstValue);

impl Display for ShownValue<'_> {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        let path = match self.0 {
            ConstValue::Null => return f.write_str(UNSET),
            ConstValue::Float(value) => {
                return write!(f, "{value:.0$}", float_decimals(*value));
            }
            ConstValue::Int(value) => return write!(f, "{value}"),
            ConstValue::Bool(value) => return write!(f, "{value}"),
            ConstValue::String(value) | ConstValue::Enum(value) => return f.write_str(value),
            ConstValue::FsPath(path) => PathPreview::single(path),
            ConstValue::FsPaths(paths) => PathPreview::multi(paths),
        };
        match path {
            Some(path) => path.fmt(f),
            None => f.write_str(UNSET),
        }
    }
}

#[cfg(test)]
mod tests {
    use scenarium::ConstValue;

    use crate::gui::format::shown_value::{ShownValue, float_decimals};

    /// Each kind as itself: a float at its decimals, a path by its file name, several by their
    /// count, nothing and an empty path as a dash.
    #[test]
    fn each_constant_reads_by_its_kind() {
        let path = |path: &str| ConstValue::FsPath(path.into());
        let cases = [
            (ConstValue::Float(5.0), "5.000"),
            (ConstValue::Float(0.15), "0.150"),
            (ConstValue::Float(0.000_4), "0.0004"),
            // The nearest f32 to 0.3, as an f64.
            (ConstValue::Float(f64::from(0.3_f32)), "0.300"),
            (ConstValue::Int(-3), "-3"),
            (ConstValue::Bool(true), "true"),
            (ConstValue::String("a b".into()), "a b"),
            (ConstValue::Enum("Bicubic".into()), "Bicubic"),
            (path("frames/light-01.raf"), "light-01.raf"),
            (path(""), "\u{2014}"),
            (
                ConstValue::FsPaths(vec!["a.raf".into(), "b.raf".into()]),
                "2 files",
            ),
            (ConstValue::FsPaths(vec![]), "\u{2014}"),
            (ConstValue::Null, "\u{2014}"),
        ];
        for (value, shown) in cases {
            assert_eq!(ShownValue(&value).to_string(), shown, "{value:?}");
        }
    }

    /// Three decimals, and one more for each a small value needs: 0.1234 at three reads 0.123, 0.3 %
    /// off, where 0.0995 reads 0.100 (0.503 %) and 0.0015 reads 0.002, a third off.
    #[test]
    fn a_small_float_takes_the_decimals_it_needs() {
        for (value, decimals) in [
            (0.0, 3),
            (0.15, 3),
            (0.005, 3),
            (0.1234, 3),
            (0.0995, 4),
            (0.0015, 4),
            (0.000_4, 4),
            (-0.000_4, 4),
            (0.000_012_3, 7),
            (1e-20, 15),
            (1234.5, 3),
            (f64::MAX, 3),
        ] {
            assert_eq!(float_decimals(value), decimals, "{value}");
        }
    }
}
