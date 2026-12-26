//! [`CacheMode`]: how a node's output is kept between runs.

use serde::{Deserialize, Serialize};

/// How a node's computed output is kept between runs: how long RAM keeps it, and whether disk
/// holds a copy. Every combination is a mode a person may want, so the two are fields of their
/// own.
///
/// A storage choice only; it never affects reproducibility. A value is kept only for a node with a
/// content digest; a node with an impure node upstream has none, so its output is released after
/// the run whatever its mode. The disk bit degrades to memory alone until a caller attaches a
/// `DiskStore` with a disk root.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, Hash, Default)]
#[serde(deny_unknown_fields)]
pub struct CacheMode {
    /// How long RAM keeps the output.
    pub ram: Keep,
    /// The output is persisted to the disk store, so it survives a reload; a value RAM does not
    /// keep is read back from it when a run demands it.
    pub disk: bool,
}

/// How long RAM keeps a node's output after the run that made it.
///
/// - **Every output is kept by default, until memory runs short**, as Houdini keeps each SOP's
///   cooked geometry and Nuke its buffer cache, and ComfyUI caches every node's result
///   ([caching](https://docs.comfy.org/development/comfyui-server/startup-flags)): an edit then
///   recomputes what it changed and serves the rest. The engine drops the least recently used of
///   these while the memory the process can still allocate stays under its headroom.
/// - **`Never` is Houdini's Unload flag** ([flags](https://www.sidefx.com/docs/houdini/network/flags.html)):
///   a node whose output is cheap to make, or too big to keep, recomputes when demanded.
/// - **`Always` is Nuke's cached box**: a node whose output is dear to make stays resident whatever
///   the memory, until its digest changes.
///
/// Ordered by how long each keeps, the order [`CacheMode::join`] takes the longer of.
#[derive(
    Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, Hash, Default, PartialOrd, Ord,
)]
pub enum Keep {
    /// Dropped once the run that made it has delivered it.
    Never,
    /// Kept until memory runs short, the least recently used dropped first.
    #[default]
    Auto,
    /// Kept whatever the memory.
    Always,
}

impl CacheMode {
    /// The default, kept in RAM until memory runs short and on no disk.
    pub const AUTO: Self = Self {
        ram: Keep::Auto,
        disk: false,
    };

    /// Kept in RAM whatever the memory, on no disk.
    pub const ALWAYS: Self = Self {
        ram: Keep::Always,
        disk: false,
    };

    /// Kept nowhere: recomputed whenever a run demands it.
    pub const NEVER: Self = Self {
        ram: Keep::Never,
        disk: false,
    };

    /// Whether a current reproducible value is retained in RAM after its run and reused.
    pub(crate) const fn caches_in_ram(self) -> bool {
        !matches!(self.ram, Keep::Never)
    }

    /// What both modes keep: RAM as long as either keeps it, disk where either saves it.
    #[must_use]
    pub fn join(self, other: Self) -> Self {
        Self {
            ram: self.ram.max(other.ram),
            disk: self.disk || other.disk,
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::decl::cache_mode::{CacheMode, Keep};

    /// Each mode's RAM answer, hand-tabulated: RAM keeps an output unless it keeps it never; a
    /// join keeps RAM as long as either and disk where either does.
    #[test]
    fn ram_keeps_an_output_unless_never_and_a_join_keeps_the_longer() {
        let mode = |ram, disk| CacheMode { ram, disk };
        let table = [
            (mode(Keep::Never, false), false),
            (mode(Keep::Auto, false), true),
            (mode(Keep::Always, false), true),
            (mode(Keep::Never, true), false),
            (mode(Keep::Always, true), true),
        ];
        for (mode, ram) in table {
            assert_eq!(mode.caches_in_ram(), ram, "{mode:?}");
        }
        assert_eq!(CacheMode::default(), CacheMode::AUTO);
        assert_eq!(CacheMode::NEVER.join(CacheMode::AUTO), CacheMode::AUTO);
        assert_eq!(
            CacheMode::ALWAYS.join(mode(Keep::Never, true)),
            mode(Keep::Always, true)
        );
        assert_eq!(CacheMode::NEVER.join(CacheMode::NEVER), CacheMode::NEVER);
    }
}
