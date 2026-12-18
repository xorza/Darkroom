//! [`EventLambda`]: what makes an event fire, and [`EventFires`], its fires over one event loop.

use std::fmt;
use std::future;
use std::sync::Arc;
use std::task::{Context, Poll, ready};

use crate::runtime::shared_any_state::SharedAnyState;

/// An event's implementation. Every event has one: it is an argument of
/// [`FuncBuilder::event`](crate::FuncBuilder::event).
#[derive(Clone)]
pub struct EventLambda(Arc<dyn Fn(SharedAnyState) -> EventFires + Send + Sync>);

/// An event's fires over one event loop, without end.
///
/// A poll of the author's future, made again in one pinned box after each fire: two allocations
/// for each loop start, none for each fire. Refused: a boxed future for each fire, an allocation at
/// the event's rate; an author's loop that sends to the worker, which puts the worker's mailbox in
/// the graph layer; `futures_util::stream::unfold`, a crate to save one allocation for each loop
/// start.
pub struct EventFires(Box<PollFire>);

/// Polls the fire under way, starting the next one when none is.
type PollFire = dyn FnMut(&mut Context<'_>) -> Poll<()> + Send;

impl EventLambda {
    /// The event that fires each time a future `lambda` makes of the node's state completes, and
    /// waits for the next fire through a new one.
    pub fn new<F, Fut>(lambda: F) -> Self
    where
        F: Fn(SharedAnyState) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = ()> + Send + 'static,
    {
        let lambda = Arc::new(lambda);
        Self(Arc::new(move |state| {
            let lambda = Arc::clone(&lambda);
            let mut fire = Box::pin(None);
            EventFires(Box::new(move |cx| {
                if fire.is_none() {
                    fire.set(Some(lambda(state.clone())));
                }
                let running = fire.as_mut().as_pin_mut().expect("a fire is under way");
                ready!(running.poll(cx));
                fire.set(None);
                Poll::Ready(())
            }))
        }))
    }

    /// The event's fires on `state`, for one event loop.
    pub fn fires(&self, state: SharedAnyState) -> EventFires {
        (self.0)(state)
    }
}

impl EventFires {
    /// Wait for the next fire. Dropped before it, the next call waits for the same fire.
    pub async fn next(&mut self) {
        future::poll_fn(|cx| (self.0)(cx)).await;
    }
}

impl fmt::Debug for EventLambda {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("EventLambda")
    }
}

impl fmt::Debug for EventFires {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("EventFires")
    }
}

#[cfg(test)]
mod tests {
    use std::pin::pin;
    use std::task::{Context, Waker};

    use common::internals::alloc_audit;
    use tokio::task;

    use crate::decl::func::event_lambda::{EventFires, EventLambda};
    use crate::runtime::shared_any_state::SharedAnyState;

    /// A loop start makes two allocations, the box of its fires and the box its futures take turns
    /// in; each fire after it makes none. Each fire runs a new future of the lambda on the loop's
    /// state: three fires count 3 in it.
    #[test]
    fn an_event_allocates_only_at_its_loop_start() {
        let lambda = EventLambda::new(|state: SharedAnyState| async move {
            *state.lock().get_mut::<usize>().unwrap() += 1;
        });
        let state = SharedAnyState::default();
        state.lock().set(0_usize);
        let mut fires: Option<EventFires> = None;
        let started = alloc_audit::allocations(|| fires = Some(lambda.fires(state.clone())));
        assert_eq!(started, 2);
        let mut fires = fires.unwrap();
        let mut cx = Context::from_waker(Waker::noop());
        let fired = alloc_audit::allocations(|| {
            for _ in 0..3 {
                assert!(pin!(fires.next()).poll(&mut cx).is_ready());
            }
        });
        assert_eq!(fired, 0);
        assert_eq!(state.lock().get::<usize>(), Some(&3));
    }

    /// A wait dropped halfway leaves its fire under way: the future that counted 1 and yielded is
    /// the one the next wait completes, and the wait after it starts a second.
    #[test]
    fn a_dropped_wait_keeps_its_fire() {
        let lambda = EventLambda::new(|state: SharedAnyState| async move {
            *state.lock().get_mut::<usize>().unwrap() += 1;
            task::yield_now().await;
        });
        let state = SharedAnyState::default();
        state.lock().set(0_usize);
        let mut fires = lambda.fires(state.clone());
        let mut cx = Context::from_waker(Waker::noop());
        for (ready, started) in [(false, 1), (true, 1), (false, 2), (true, 2)] {
            assert_eq!(pin!(fires.next()).poll(&mut cx).is_ready(), ready);
            assert_eq!(state.lock().get::<usize>(), Some(&started));
        }
    }
}
