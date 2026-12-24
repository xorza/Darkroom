//! [`JpegQuality`]: how much of a picture a JPEG keeps.

/// How much of a picture a JPEG keeps: 1, the least, to 100.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct JpegQuality(u8);

/// A number that is no JPEG quality.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[error("a JPEG quality is from 1 to 100, and this is {quality}")]
pub struct JpegQualityError {
    pub quality: i64,
}

impl JpegQuality {
    pub fn checked(quality: i64) -> Result<Self, JpegQualityError> {
        match u8::try_from(quality) {
            Ok(within @ 1..=100) => Ok(Self(within)),
            _ => Err(JpegQualityError { quality }),
        }
    }

    /// # Panics
    ///
    /// Where [`Self::checked`] refuses.
    pub fn new(quality: i64) -> Self {
        Self::checked(quality).unwrap_or_else(|error| panic!("{error}"))
    }

    pub const fn get(self) -> u8 {
        self.0
    }
}

/// 85, [GIMP's](https://docs.gimp.org/3.2/en/file-jpeg-export.html) default.
impl Default for JpegQuality {
    fn default() -> Self {
        Self(85)
    }
}

#[cfg(test)]
mod tests {
    use crate::codec::jpeg_quality::{JpegQuality, JpegQualityError};

    #[test]
    fn a_quality_is_from_1_to_100() {
        for quality in [1, 85, 100] {
            assert_eq!(i64::from(JpegQuality::new(quality).get()), quality);
        }
        for quality in [0, 101, -1, 256 + 85, i64::MAX] {
            assert_eq!(
                JpegQuality::checked(quality),
                Err(JpegQualityError { quality })
            );
        }
        assert_eq!(JpegQuality::default(), JpegQuality::new(85));
    }
}
