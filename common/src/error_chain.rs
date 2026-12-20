//! [`ErrorChain`]: an error and every cause under it, as one line of text.

use std::error::Error;
use std::fmt;

/// Formats the [`Error::source`] chain with `": "` separators, like anyhow's `{:#}`. Workspace
/// errors report causes through `source` alone.
///
/// Some foreign errors also print their cause. As in snafu's `CleanedErrorText`, strip a repeated
/// cause at a word boundary and skip empty layers, preserving words like “reload” above “load”.
/// Comparing layers requires strings, but a leaf prints without allocating.
#[derive(Clone, Copy, Debug)]
pub struct ErrorChain<'a>(&'a dyn Error);

impl<'a> ErrorChain<'a> {
    pub const fn new(error: &'a dyn Error) -> Self {
        Self(error)
    }
}

impl fmt::Display for ErrorChain<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut next = self.0.source();
        if next.is_none() {
            return write!(f, "{}", self.0);
        }
        let mut text = self.0.to_string();
        let mut first = true;
        loop {
            let next_text = next.map(ToString::to_string);
            let own = next_text
                .as_deref()
                .and_then(|cause| text.strip_suffix(cause))
                .filter(|rest| rest.is_empty() || rest.ends_with([' ', ':']))
                .map_or(text.as_str(), |rest| {
                    let rest = rest.trim_end();
                    rest.strip_suffix(':').unwrap_or(rest).trim_end()
                });
            if !own.is_empty() {
                if !first {
                    f.write_str(": ")?;
                }
                f.write_str(own)?;
                first = false;
            }
            let (Some(cause), Some(cause_text)) = (next, next_text) else {
                return Ok(());
            };
            text = cause_text;
            next = cause.source();
        }
    }
}

#[cfg(test)]
mod tests {
    use std::io;

    use crate::ErrorChain;

    #[derive(Debug, thiserror::Error)]
    #[error("the {layer} failed")]
    struct Layer {
        layer: &'static str,
        #[source]
        source: Option<Box<Self>>,
    }

    #[derive(Debug, thiserror::Error)]
    #[error("could not read the file")]
    struct Read(#[source] io::Error);

    /// A foreign error that breaks the rule: it prints its cause and returns it as its source.
    #[derive(Debug, thiserror::Error)]
    #[error("{1}{0}")]
    struct Repeats(#[source] io::Error, &'static str);

    #[derive(Debug, thiserror::Error)]
    #[error("the decode failed")]
    struct Decode(#[source] Repeats);

    #[test]
    fn a_leaf_prints_alone() {
        let leaf = Layer {
            layer: "codec",
            source: None,
        };
        assert_eq!(ErrorChain::new(&leaf).to_string(), "the codec failed");
    }

    #[test]
    fn each_cause_follows_the_error_in_order() {
        let chain = Layer {
            layer: "load",
            source: Some(Box::new(Layer {
                layer: "decode",
                source: Some(Box::new(Layer {
                    layer: "codec",
                    source: None,
                })),
            })),
        };
        assert_eq!(
            ErrorChain::new(&chain).to_string(),
            "the load failed: the decode failed: the codec failed"
        );
        let read = Read(io::Error::other("disk full"));
        assert_eq!(
            ErrorChain::new(&read).to_string(),
            "could not read the file: disk full"
        );
    }

    /// The text a layer repeats from its cause prints once: the separator before it goes with it,
    /// and a layer that is only its cause's text drops out. Text that only ends like the cause,
    /// inside a word, is the layer's own.
    #[test]
    fn a_cause_a_layer_repeats_prints_once() {
        for (prefix, chain) in [
            ("", "the decode failed: disk full"),
            ("tile 3: ", "the decode failed: tile 3: disk full"),
            ("tile 3 ", "the decode failed: tile 3: disk full"),
            ("re", "the decode failed: redisk full: disk full"),
        ] {
            let decode = Decode(Repeats(io::Error::other("disk full"), prefix));
            assert_eq!(ErrorChain::new(&decode).to_string(), chain, "{prefix:?}");
        }
    }
}
