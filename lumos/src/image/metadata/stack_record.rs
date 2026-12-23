//! [`StackRecord`]: what a stack states of the frames it holds.

use fits_well::time::Datetime;
use serde::{Deserialize, Serialize};

use crate::image::metadata::observation_header::ObservationHeader;

/// The frames a stack holds, those of a stack it was itself made of among them. Its header's dates
/// are the earliest frame's, and its exposure what each was taken at.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct StackRecord {
    /// FITS `STACKCNT`, as Siril writes it.
    pub frame_count: u64,
    /// Every frame's exposure together, in seconds, `LIVETIME`; `None` where one states none.
    pub total_exposure_s: Option<f64>,
    /// When the last frame's exposure ended, a Modified Julian Date in the time scale of
    /// [`ObservationHeader::date_obs`], `MJD-END`; `None` where a frame does not state it.
    pub end_mjd: Option<f64>,
}

const DAY_S: f64 = 86_400.0;

impl StackRecord {
    /// The record of a stack of the frames of `headers`.
    pub(crate) fn of<'a>(headers: impl IntoIterator<Item = &'a ObservationHeader>) -> Self {
        let none = Self {
            frame_count: 0,
            total_exposure_s: Some(0.0),
            end_mjd: Some(f64::NEG_INFINITY),
        };
        let all = headers.into_iter().fold(none, |all, header| {
            let frame = Self::of_frame(header);
            Self {
                frame_count: all.frame_count + frame.frame_count,
                total_exposure_s: all
                    .total_exposure_s
                    .zip(frame.total_exposure_s)
                    .map(|(all, frame)| all + frame),
                end_mjd: all
                    .end_mjd
                    .zip(frame.end_mjd)
                    .map(|(all, frame)| all.max(frame)),
            }
        });
        debug_assert!(all.frame_count > 0, "a stack holds a frame");
        all
    }

    /// What one frame adds: its own record where it is a stack.
    fn of_frame(header: &ObservationHeader) -> Self {
        header.stack.unwrap_or_else(|| {
            let start = header.date_obs.as_deref().and_then(mjd);
            Self {
                frame_count: 1,
                total_exposure_s: header.exposure_time,
                end_mjd: start
                    .zip(header.exposure_time)
                    .map(|(start, exposure)| start + exposure / DAY_S),
            }
        })
    }
}

/// The earliest of `dates`, as it is written; `None` where one is missing or is no FITS date, as it
/// could be the earliest.
pub(crate) fn earliest<'a>(dates: impl IntoIterator<Item = Option<&'a str>>) -> Option<&'a str> {
    let timed = |date: Option<&'a str>| {
        let date = date?;
        Some((mjd(date)?, date))
    };
    let dated: Option<Vec<(f64, &str)>> = dates.into_iter().map(timed).collect();
    let first = dated?.into_iter().min_by(|a, b| a.0.total_cmp(&b.0));
    first.map(|(_, date)| date)
}

fn mjd(date: &str) -> Option<f64> {
    let date: Datetime = date.parse().ok()?;
    Some(date.to_mjd().ok()?.to_f64())
}

#[cfg(test)]
mod tests {
    use crate::image::metadata::observation_header::ObservationHeader;
    use crate::image::metadata::stack_record::{StackRecord, earliest};

    fn frame(date_obs: &str, exposure_time: Option<f64>) -> ObservationHeader {
        ObservationHeader {
            date_obs: Some(date_obs.to_owned()),
            exposure_time,
            ..ObservationHeader::default()
        }
    }

    /// Frames of 60, 60 and 61 s are 3 of 181 s, and the stack of them with one of 60 s is 4 of
    /// 241 s. 2026-01-01 is MJD 61041, and the last to end starts 675 s into it. A frame with no
    /// exposure leaves the total and the end unknown, one with no date the end alone.
    #[test]
    fn a_stack_of_stacks_counts_their_frames() {
        let nights = [
            frame("2026-01-01T00:11:15", Some(61.0)),
            frame("2026-01-01T00:00:00", Some(60.0)),
            frame("2026-01-01T00:05:00", Some(60.0)),
        ];
        let first = StackRecord::of(&nights);
        assert_eq!(
            first,
            StackRecord {
                frame_count: 3,
                total_exposure_s: Some(181.0),
                end_mjd: Some(61_041.0 + 675.0 / 86_400.0 + 61.0 / 86_400.0),
            }
        );
        let master = ObservationHeader {
            stack: Some(first),
            // Its own exposure is not one of the frames'.
            ..frame("2026-01-01T00:00:00", Some(1000.0))
        };
        let last = frame("2026-01-02", Some(60.0));
        assert_eq!(
            StackRecord::of([&master, &last]),
            StackRecord {
                frame_count: 4,
                total_exposure_s: Some(241.0),
                end_mjd: Some(61_042.0 + 60.0 / 86_400.0),
            }
        );

        let unexposed = frame("2026-01-01", None);
        let undated = ObservationHeader {
            exposure_time: Some(60.0),
            ..ObservationHeader::default()
        };
        for (partial, total_exposure_s) in [(&unexposed, None), (&undated, Some(120.0))] {
            assert_eq!(
                StackRecord::of([partial, &last]),
                StackRecord {
                    frame_count: 2,
                    total_exposure_s,
                    end_mjd: None,
                }
            );
        }
    }

    /// The earliest by its time and not by its text: a fraction of a second is after the whole one,
    /// and a date alone its midnight.
    #[test]
    fn the_earliest_date_is_the_first_in_time() {
        let [night, later, fraction] =
            ["2026-01-01", "2025-12-31T23:59:59", "2025-12-31T23:59:59.5"];
        assert_eq!(
            earliest([Some(night), Some(fraction), Some(later)]),
            Some(later)
        );
        assert_eq!(earliest([Some(night), Some(fraction)]), Some(fraction));
        assert_eq!(earliest([Some(night), None]), None);
        assert_eq!(earliest([Some(night), Some("yesterday")]), None);
    }
}
