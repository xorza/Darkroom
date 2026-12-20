//! Demosaicing for Fujifilm X-Trans sensors, whose 6×6 pattern has 20 green, 8 red and 8 blue
//! pixels per tile, every row and column holding all three colors.
//!
//! Uses the Markesteijn algorithm, one pass or three: directional interpolation with
//! homogeneity-based selection.

pub(crate) mod markesteijn;

#[cfg(test)]
mod tests;
