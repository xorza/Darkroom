//! [`copy_hashed`]: the one loop that reads a resource, for an unpack, a pack and a bundle.

use std::io::{self, Read, Write};

use blake3::{Hash, Hasher};

/// What was copied: the digest and the length of its bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct HashedCopy {
    pub(super) digest: Hash,
    pub(super) len: u64,
}

/// Which side of a copy failed, so a full disk is not blamed on the file being read.
#[derive(Debug)]
pub(super) enum CopyError {
    Read(io::Error),
    Write(io::Error),
}

/// Copy `source` into `sink`, 64 KiB at a time, an interrupted read tried again, as `io::copy`
/// does.
pub(super) fn copy_hashed(
    source: &mut dyn Read,
    sink: &mut dyn Write,
) -> Result<HashedCopy, CopyError> {
    let mut hasher = Hasher::new();
    let mut buffer = vec![0u8; 1 << 16];
    let mut len = 0;
    loop {
        let read = match source.read(&mut buffer) {
            Ok(0) => break,
            Ok(read) => read,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(CopyError::Read(error)),
        };
        hasher.update(&buffer[..read]);
        sink.write_all(&buffer[..read]).map_err(CopyError::Write)?;
        len += read as u64;
    }
    Ok(HashedCopy {
        digest: hasher.finalize(),
        len,
    })
}

#[cfg(test)]
pub(crate) mod test_internals {
    use std::io::{self, Read, Write};

    /// Takes or gives `left` bytes, then fails; each second read is interrupted first.
    #[derive(Debug)]
    pub(crate) struct FailsAfter {
        pub(crate) left: usize,
        pub(crate) interrupted: bool,
    }

    impl Read for FailsAfter {
        fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
            self.interrupted = !self.interrupted;
            if self.interrupted {
                return Err(io::ErrorKind::Interrupted.into());
            }
            if self.left == 0 {
                return Err(io::Error::other("the source failed"));
            }
            let len = self.left.min(buffer.len());
            buffer[..len].fill(b'x');
            self.left -= len;
            Ok(len)
        }
    }

    impl Write for FailsAfter {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            if self.left == 0 {
                return Err(io::Error::other("the sink failed"));
            }
            let len = self.left.min(bytes.len());
            self.left -= len;
            Ok(len)
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use std::io::{self, Read as _};

    use crate::core::document_file::resources::hashed_copy::test_internals::FailsAfter;
    use crate::core::document_file::resources::hashed_copy::{CopyError, HashedCopy, copy_hashed};

    #[test]
    fn a_copy_hashes_what_it_reads_and_names_the_side_that_failed() {
        let failing = || FailsAfter {
            left: 3,
            interrupted: false,
        };
        let mut copied = Vec::new();
        // Interrupted before each read, and ended before the failure.
        let copy = copy_hashed(&mut failing().take(3), &mut copied).unwrap();
        assert_eq!(copied, b"xxx");
        assert_eq!(
            copy,
            HashedCopy {
                digest: blake3::hash(b"xxx"),
                len: 3
            }
        );
        assert!(matches!(
            copy_hashed(&mut failing(), &mut io::sink()),
            Err(CopyError::Read(_))
        ));
        assert!(matches!(
            copy_hashed(&mut &b"four"[..], &mut failing()),
            Err(CopyError::Write(_))
        ));
    }
}
