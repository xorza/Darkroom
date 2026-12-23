//! [`LumosFormat`]: what an HDU Lumos writes states of its own layout.

use fits_well::header::{Header, Keyword};

use crate::io::fits::error::{FitsLoadError, FitsRefusal};

/// The keyword that names the Lumos format of an HDU, as `CFAIMAGE` or `PIXFLAGS`.
pub(crate) const FORMAT_KEYWORD: Keyword = Keyword::new("LUMOSFMT");
/// The keyword that states the version of an HDU's Lumos format.
pub(crate) const VERSION_KEYWORD: Keyword = Keyword::new("LUMOSVER");

/// A layout of an HDU: its `LUMOSFMT`, and the one `LUMOSVER` this build writes and reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct LumosFormat {
    pub(crate) name: &'static str,
    pub(crate) version: i64,
}

impl LumosFormat {
    pub(crate) fn stamp(self, header: &mut Header) -> fits_well::Result<()> {
        header
            .set(FORMAT_KEYWORD, self.name)?
            .set(VERSION_KEYWORD, self.version)?;
        Ok(())
    }

    /// Whether `header` names this format, of whatever version.
    pub(crate) fn names(self, header: &Header) -> fits_well::Result<bool> {
        Ok(header.get_text(FORMAT_KEYWORD)? == Some(self.name))
    }

    /// Whether `header` names this format at this version.
    pub(crate) fn matches(self, header: &Header) -> fits_well::Result<bool> {
        Ok(self.names(header)? && header.get_integer(VERSION_KEYWORD)? == Some(self.version))
    }

    /// Whether `header` is an image's of this format, refused when it names another version of it.
    pub(crate) fn check_image(self, header: &Header) -> Result<bool, FitsLoadError> {
        if !self.names(header)? {
            return Ok(false);
        }
        let version = header.get_integer(VERSION_KEYWORD)?;
        if version != Some(self.version) {
            return Err(FitsLoadError::from(FitsRefusal::FormatVersion {
                format: self.name,
                version,
                expected: self.version,
            }));
        }
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use fits_well::header::Header;

    use crate::io::fits::error::{FitsLoadError, FitsRefusal};
    use crate::io::fits::lumos_format::{FORMAT_KEYWORD, LumosFormat, VERSION_KEYWORD};

    const FORMAT: LumosFormat = LumosFormat {
        name: "TESTFMT",
        version: 3,
    };

    /// Only the stamp's own name and version match; a header of another name is another image, and
    /// one of this name at another version, or none, is refused with both versions named.
    #[test]
    fn a_header_is_a_formats_by_its_name_and_version() {
        let mut stamped = Header::new();
        FORMAT.stamp(&mut stamped).unwrap();
        assert_eq!(stamped.get_text(FORMAT_KEYWORD).unwrap(), Some("TESTFMT"));
        assert_eq!(stamped.get_integer(VERSION_KEYWORD).unwrap(), Some(3));
        assert!(FORMAT.names(&stamped).unwrap());
        assert!(FORMAT.matches(&stamped).unwrap());
        assert!(FORMAT.check_image(&stamped).unwrap());

        let other = LumosFormat {
            name: "OTHER",
            version: 3,
        };
        for header in [&stamped, &Header::new()] {
            assert!(!other.names(header).unwrap());
            assert!(!other.matches(header).unwrap());
            assert!(!other.check_image(header).unwrap());
        }

        let mut unversioned = Header::new();
        unversioned.set(FORMAT_KEYWORD, FORMAT.name).unwrap();
        let mut newer = Header::new();
        LumosFormat {
            version: 4,
            ..FORMAT
        }
        .stamp(&mut newer)
        .unwrap();
        for (header, version) in [(&unversioned, None), (&newer, Some(4))] {
            assert!(FORMAT.names(header).unwrap());
            assert!(!FORMAT.matches(header).unwrap());
            let error = FORMAT.check_image(header).unwrap_err();
            assert!(
                matches!(
                    &error,
                    FitsLoadError::Refused(FitsRefusal::FormatVersion {
                        format: "TESTFMT",
                        version: stated,
                        expected: 3,
                    }) if *stated == version
                ),
                "{error:?}"
            );
        }
    }
}
