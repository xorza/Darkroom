//! [`Unallocatable`]: the memory a decode asks of the system, and the error of not getting it.

use bytemuck::Zeroable;

/// The system refused `stated` bytes a file's decode needs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("the image needs {stated} bytes, more memory than the system gives")]
pub struct Unallocatable {
    pub stated: u64,
}

/// `len` zeros for a plane a decode fills, their pages not yet written.
pub(crate) fn zeroed<T: Zeroable>(len: usize) -> Result<Vec<T>, Unallocatable> {
    bytemuck::try_zeroed_vec(len).map_err(|()| Unallocatable {
        stated: (len as u64).saturating_mul(size_of::<T>() as u64),
    })
}

#[cfg(test)]
mod tests {
    use crate::io::allocation::{self, Unallocatable};

    /// 2⁶⁰ samples of 4 bytes are 2⁶² bytes, past any address space, and 2⁶³ of them past what the
    /// count holds.
    #[test]
    fn memory_the_system_refuses_is_an_error() {
        assert_eq!(allocation::zeroed::<f32>(3), Ok(vec![0.0; 3]));
        assert_eq!(allocation::zeroed::<f32>(0), Ok(Vec::new()));
        for (len, stated) in [(1 << 60, 1 << 62), (1 << 63, u64::MAX)] {
            assert_eq!(
                allocation::zeroed::<f32>(len),
                Err(Unallocatable { stated })
            );
        }
    }
}
