//! [`IngestRun`]: one run's memory reading, decode policy, storage and progress, taken once at its
//! entry.

use std::num::NonZeroUsize;

use common::{SystemMemory, par};

use crate::ingest::ingest_config::IngestConfig;
use crate::io::load_ctx::LoadCtx;
use crate::memory::budget::Budget;
use crate::progress::progress_callback::ProgressCallback;
use crate::progress::progress_monitor::ProgressMonitor;

/// One run's memory reading, decode policy, storage and progress, taken once at its entry and
/// passed to every stage, so they cannot disagree.
#[derive(Debug, Clone)]
pub(crate) struct IngestRun<'a> {
    pub(crate) config: &'a IngestConfig,
    pub(crate) budget: Budget,
    /// The config's decode policy, the run's cancel token and each decode's share of the workers.
    pub(crate) ctx: LoadCtx,
    pub(crate) progress: ProgressCallback,
}

impl<'a> IngestRun<'a> {
    /// A run planned for the caller's override when given, else the available memory the system
    /// reports now, on every thread of the pool. Stacks run side by side each read the whole
    /// system figure; a caller that runs them so divides it through the override.
    pub(crate) fn new(config: &'a IngestConfig, monitor: ProgressMonitor) -> Self {
        let memory = config
            .memory_override
            .unwrap_or_else(SystemMemory::available);
        Self::of(Budget::of_memory(memory, par::threads()), config, monitor)
    }

    fn of(budget: Budget, config: &'a IngestConfig, monitor: ProgressMonitor) -> Self {
        let ProgressMonitor { progress, cancel } = monitor;
        Self {
            config,
            budget,
            ctx: LoadCtx {
                decode: config.decode.clone(),
                cancel,
                decode_threads: NonZeroUsize::new(budget.workers())
                    .expect("a budget has a worker at least"),
            },
            progress,
        }
    }

    /// The progress and cancel token the run took at its entry, joined again.
    pub(crate) fn monitor(&self) -> ProgressMonitor {
        ProgressMonitor::new(self.progress.clone(), self.ctx.cancel.clone())
    }

    /// [`Self::monitor`], for the run's last stage.
    pub(crate) fn into_monitor(self) -> ProgressMonitor {
        ProgressMonitor::new(self.progress, self.ctx.cancel)
    }
}

#[cfg(test)]
pub(crate) mod test_internals {
    use common::par;

    use crate::ingest::ingest_config::IngestConfig;
    use crate::ingest::ingest_run::IngestRun;
    use crate::memory::budget::Budget;
    use crate::progress::progress_monitor::ProgressMonitor;

    impl<'a> IngestRun<'a> {
        pub(crate) fn planned(memory: u64, config: &'a IngestConfig) -> Self {
            Self::of(
                Budget::of_memory(memory, par::threads()),
                config,
                ProgressMonitor::unattended(),
            )
        }
    }
}

#[cfg(test)]
mod tests {
    use common::MutexExt;
    use std::path::Path;
    use std::sync::{Arc, Mutex};

    use common::CancelToken;

    use crate::ingest::ingest_config::IngestConfig;
    use crate::ingest::ingest_run::IngestRun;
    use crate::io::null_policy::NullPolicy;
    use crate::memory::budget::Budget;
    use crate::progress::progress_callback::ProgressCallback;
    use crate::progress::progress_monitor::ProgressMonitor;
    use crate::progress::stacking_progress::StackingStage;

    /// The budget is 75% of the memory the run plans for (75 of 100 here), and an override of 100
    /// replaces the system's reading. A decode takes all three of the run's workers. The null
    /// policy and storage are the config's. The monitor's halves land where the stages read them
    /// and join again whole: its token is the decode context's, cancelled through either, and its
    /// callback hears the run's reports.
    #[test]
    fn the_run_carries_the_budget_the_policy_and_the_monitor() {
        let reports = Arc::new(Mutex::new(Vec::new()));
        let progress = ProgressCallback::new({
            let reports = Arc::clone(&reports);
            move |report| {
                reports.lock_unpoisoned().push((report.cur, report.total));
            }
        });
        let cancel = CancelToken::new();
        let mut config = IngestConfig {
            keep_cache: true,
            ..IngestConfig::with_cache_dir("cache".into())
        };
        config.decode.nulls = NullPolicy::Reject;
        let run = IngestRun::of(
            Budget::of_memory(100, 3),
            &config,
            ProgressMonitor::new(progress, cancel.clone()),
        );
        assert_eq!(run.budget, Budget::new(75, 3));
        let overridden = IngestConfig {
            memory_override: Some(100),
            ..config.clone()
        };
        assert_eq!(
            IngestRun::new(&overridden, ProgressMonitor::unattended())
                .budget
                .usable(),
            75
        );
        assert_eq!(run.ctx.decode_threads.get(), 3);
        assert_eq!(run.ctx.decode.nulls, NullPolicy::Reject);
        assert_eq!(run.config.cache_dir, Path::new("cache"));
        assert!(run.config.keep_cache);

        assert!(!run.ctx.cancel.is_cancelled());
        cancel.cancel();
        assert!(run.ctx.cancel.is_cancelled());
        let monitor = run.monitor();
        assert!(monitor.cancel.is_cancelled());
        run.progress.report(1, 2, StackingStage::Loading);
        monitor.progress.report(2, 2, StackingStage::Loading);
        let whole = run.into_monitor();
        assert!(whole.cancel.is_cancelled());
        whole.progress.report(1, 1, StackingStage::Combining);
        assert_eq!(*reports.lock_unpoisoned(), [(1, 2), (2, 2), (1, 1)]);
    }
}
