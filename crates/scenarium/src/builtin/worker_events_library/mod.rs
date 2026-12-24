use std::future;
use std::time::Duration;

use crate::async_lambda;
use crate::data::data_type::DataType;
use crate::decl::func::Func;
use crate::decl::func::error::{InvokeError, InvokeResult};
use crate::decl::func::event_lambda::EventLambda;
use crate::decl::func::func_lambda::Invocation;
use crate::decl::ports::{EventDecl, InputDecl, OutputDecl};
use crate::decl::value_domain::float_span::FloatSpan;
use crate::identity::FuncId;
use crate::library::library_builder::LibraryBuilder;
use crate::runtime::shared_any_state::SharedAnyState;
use tokio::time;
use tokio::time::Instant;

pub const FRAME_EVENT_FUNC_ID: FuncId = FuncId::literal("714dbc9a-ac0a-428b-90ee-eb13c1652c9e");

#[derive(Debug)]
struct FpsEventState {
    period: Option<Duration>,
    last_exec: Instant,
    /// When the last FPS event was due, or when it fired, where a period or more was missed.
    last_fps_emit: Instant,
    frame_no: i64,
}

fn fps_period(frequency: f64) -> InvokeResult<Option<Duration>> {
    const EXPECTED: &str = "zero or a finite positive frequency with a representable period";

    if frequency == 0.0 {
        return Ok(None);
    }
    if !frequency.is_finite() || frequency < 0.0 {
        return Err(InvokeError::invalid_input(0, EXPECTED, frequency));
    }

    let period = Duration::try_from_secs_f64(frequency.recip())
        .map_err(|_| InvokeError::invalid_input(0, EXPECTED, frequency))?;
    if period.is_zero() || Instant::now().checked_add(period).is_none() {
        return Err(InvokeError::invalid_input(0, EXPECTED, frequency));
    }

    Ok(Some(period))
}

/// Fires a period after the last event was due, not after it was handled, so a timer that wakes late
/// does not slow the rate. A period missed whole is skipped, not caught up in a burst, near tokio's
/// [`MissedTickBehavior::Skip`](tokio::time::MissedTickBehavior::Skip).
async fn wait_for_fps_event(state: SharedAnyState) {
    loop {
        let due = {
            let state = state.lock();
            let fps_state = state
                .get::<FpsEventState>()
                .expect("node must execute before registering its events");
            fps_state
                .period
                .map(|period| fps_state.last_fps_emit + period)
        };

        let Some(due) = due else {
            future::pending::<()>().await;
            return;
        };
        if Instant::now() < due {
            time::sleep_until(due).await;
        }

        let mut state = state.lock();
        let fps_state = state
            .get_mut::<FpsEventState>()
            .expect("node must execute before registering its events");
        let Some(period) = fps_state.period else {
            continue;
        };
        let due = fps_state.last_fps_emit + period;
        let now = Instant::now();
        if now < due {
            continue;
        }

        fps_state.last_fps_emit = if now - due < period { due } else { now };
        return;
    }
}

/// The worker frame / fps event-source nodes.
pub fn worker_events_library() -> LibraryBuilder {
    let mut library = LibraryBuilder::default();

    library.add(
        Func::builder(
            FRAME_EVENT_FUNC_ID,
            "Frame Event",
            async_lambda!(move |Invocation {
                                    event_state,
                                    inputs,
                                    outputs,
                                    ..
                                }| {
                let frequency = inputs[0].required_f64();
                let period = fps_period(frequency)?;
                let now = Instant::now();

                let delta;
                let frame_no;
                {
                    let mut event_state = event_state.lock();
                    if let Some(prev) = event_state.get_mut::<FpsEventState>() {
                        delta = now.duration_since(prev.last_exec).as_secs_f64();
                        frame_no = prev.frame_no;
                        prev.period = period;
                        prev.last_exec = now;
                        // `last_fps_emit` is stamped by `wait_for_fps_event` alone: stamping it
                        // here too would restart the countdown on every execution and postpone
                        // the event indefinitely for a subscriber re-reading faster than the
                        // period.
                        prev.frame_no += 1;
                    } else {
                        delta = period.map_or(0.0, |period| period.as_secs_f64());
                        frame_no = 1;
                        event_state.set(FpsEventState {
                            period,
                            last_exec: now,
                            last_fps_emit: now,
                            frame_no: 2,
                        });
                    }
                }

                outputs[0] = delta.into();
                outputs[1] = frame_no.into();

                Ok(())
            }),
        )
        .description("Emits a recurring frame tick, carrying the elapsed time and frame count.")
        .category("System")
        .input(
            1,
            InputDecl::required("Frequency", DataType::Float)
                .description("Target ticks per second (Hz). 0 disables the FPS event.")
                .float_span(FloatSpan::at_least(0.0))
                .default(1.0)
                .const_only(),
        )
        .output(
            1,
            OutputDecl::new("Delta", DataType::Float)
                .description("Seconds elapsed since the previous frame."),
        )
        .output(
            2,
            OutputDecl::new("Frame #", DataType::Int)
                .description("Frame counter, incremented each tick."),
        )
        .event(
            1,
            EventDecl::new("Always"),
            EventLambda::new(|_state| async {}),
        )
        .event(
            2,
            EventDecl::new("FPS"),
            EventLambda::new(wait_for_fps_event),
        )
        .build(),
    );

    library
}

#[cfg(test)]
mod tests;
