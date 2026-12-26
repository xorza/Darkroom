use ron::de;
use ron::ser;
use ron::ser::PrettyConfig;
use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::serde::{DeserializeError, SerializeError};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SerdeFormat {
    /// Pretty-printed RON text, for files a person reads or edits. Lines end in `\n` on every
    /// system, as ron's default is `\r\n` on Windows.
    Ron,
    Bitcode,
}

impl SerdeFormat {
    pub fn serialize<T: Serialize + ?Sized>(self, value: &T) -> Result<Vec<u8>, SerializeError> {
        Ok(match self {
            Self::Ron => {
                ser::to_string_pretty(value, PrettyConfig::default().new_line("\n"))?.into_bytes()
            }
            Self::Bitcode => bitcode::serialize(value)?,
        })
    }

    pub fn deserialize<T: DeserializeOwned>(
        self,
        serialized: &[u8],
    ) -> Result<T, DeserializeError> {
        match self {
            Self::Ron => Ok(de::from_bytes(serialized)?),
            Self::Bitcode => Ok(bitcode::deserialize(serialized)?),
        }
    }
}

#[cfg(feature = "internals")]
pub(crate) mod internals {
    use crate::serde::serde_format::SerdeFormat;

    impl SerdeFormat {
        /// Every format; the match below stops compiling on a new variant, as a reminder to
        /// list it here.
        pub const ALL: [Self; 2] = [Self::Ron, Self::Bitcode];
    }

    const _: () = match SerdeFormat::Ron {
        SerdeFormat::Ron | SerdeFormat::Bitcode => (),
    };
}
