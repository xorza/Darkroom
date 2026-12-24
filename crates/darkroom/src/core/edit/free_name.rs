//! The name a new or renamed thing takes among those that hold one: its own, or the next free
//! number on it.

/// `wanted` when it is not `taken`, else its base (a trailing ` <number>` taken off) with the
/// smallest number from 2 that is free: a second "Blend" is "Blend 2", and a copy of "Blend 2" is
/// "Blend 3". Blender names copies the same way (`Cube`, `Cube.001`). `held_count` is how many
/// names `taken` answers for.
pub(crate) fn free_name(wanted: &str, held_count: usize, taken: impl Fn(&str) -> bool) -> String {
    if !taken(wanted) {
        return wanted.to_owned();
    }
    let base = match wanted.rsplit_once(' ') {
        Some((base, number))
            if !base.is_empty() && number.parse::<usize>().is_ok_and(|n| n >= 2) =>
        {
            base
        }
        _ => wanted,
    };
    // Each holder takes at most one number, so one of their count plus one numbers from 2 is free.
    (2..=held_count + 2)
        .map(|n| format!("{base} {n}"))
        .find(|name| !taken(name))
        .expect("n names leave one of n + 1 numbers free")
}
