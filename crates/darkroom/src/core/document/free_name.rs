//! The name a new or renamed thing takes among those that hold one: its own, or the next free
//! number on it.
//!
//! The lowest free number is found in one pass over the held names, which gathers the numbers on
//! the base. Refused: asking for each number whether a name takes it, a pass over the names for
//! each; a counter kept beside the graph, a second source for what the titles say.

use std::collections::BTreeSet;

/// `wanted` when `held` has no such name, else its base (a trailing ` <number>` taken off) with the
/// smallest number from 2 that is free: a second "Blend" is "Blend 2", and a copy of "Blend 2" is
/// "Blend 3". Blender names copies the same way (`Cube`, `Cube.001`).
pub(crate) fn free_name<'a>(wanted: &str, held: impl IntoIterator<Item = &'a str>) -> String {
    let base = match wanted.rsplit_once(' ') {
        Some((base, number))
            if !base.is_empty() && number.parse::<usize>().is_ok_and(|n| n >= 2) =>
        {
            base
        }
        _ => wanted,
    };
    let mut taken = false;
    let mut numbers: BTreeSet<usize> = BTreeSet::new();
    for name in held {
        taken |= name == wanted;
        numbers.extend(number_on(base, name));
    }
    if !taken {
        return wanted.to_owned();
    }
    let mut free = 2;
    for number in numbers {
        if number != free {
            break;
        }
        free += 1;
    }
    format!("{base} {free}")
}

/// The number from 2 that `name` holds on `base`, written as a free name writes it: "Light 02" and
/// "Light +3" hold none.
fn number_on(base: &str, name: &str) -> Option<usize> {
    let digits = name.strip_prefix(base)?.strip_prefix(' ')?;
    let plain = !digits.starts_with('0') && digits.bytes().all(|byte| byte.is_ascii_digit());
    plain
        .then(|| digits.parse().ok())
        .flatten()
        .filter(|&number| number >= 2)
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use super::*;

    /// The numbers held as a free name writes them are taken, a gap among them is filled, and a
    /// hundred copies cost one read each.
    #[test]
    fn the_lowest_free_number_takes_one_pass() {
        let copies: Vec<String> = (1..=100)
            .map(|n| match n {
                1 => "Light".to_owned(),
                n => format!("Light {n}"),
            })
            .collect();
        let read = Cell::new(0);
        let held = copies
            .iter()
            .map(String::as_str)
            .inspect(|_| read.set(read.get() + 1));
        assert_eq!(free_name("Light", held), "Light 101");
        assert_eq!(read.get(), 100);

        for (held, expected) in [
            (["Light", "Light 02"], "Light 2"),
            (["Light", "Light +2"], "Light 2"),
            (["Light", "Light 3"], "Light 2"),
            (["Light", "Light 2"], "Light 3"),
            (["Light", "Light 2 2"], "Light 2"),
            (["Light", "Lights 2"], "Light 2"),
        ] {
            assert_eq!(free_name("Light", held), expected, "{held:?}");
        }
    }
}
