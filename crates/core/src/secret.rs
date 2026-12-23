//! Overwrite secret bytes before their memory is released.
//!
//! This shortens how long a password or passphrase stays in freed memory. It
//! cannot reach copies made by the kernel, the HTTP stack or swap.

use std::io;
use std::sync::atomic::{Ordering, compiler_fence};

/// Zero every byte of the allocation, including spare capacity.
pub fn wipe(bytes: &mut Vec<u8>) {
    // Up to the capacity, this never allocates.
    bytes.resize(bytes.capacity(), 0);
    for byte in bytes.iter_mut() {
        // SAFETY: a reference is valid for writes; volatile keeps the store.
        unsafe { std::ptr::write_volatile(byte, 0) };
    }
    compiler_fence(Ordering::SeqCst);
}

/// A buffer that may hold a secret and is wiped when dropped. It must not grow
/// after it holds one, since growing would release an unwiped copy.
pub struct Wiped(pub Vec<u8>);

impl Wiped {
    pub fn with_capacity(capacity: usize) -> Self {
        Self(Vec::with_capacity(capacity))
    }
}

impl Drop for Wiped {
    fn drop(&mut self) {
        wipe(&mut self.0);
    }
}

/// Counts serialized bytes without keeping them.
#[derive(Default)]
pub struct Count(pub usize);

impl io::Write for Count {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0 += buf.len();
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wiping_clears_the_contents_and_the_spare_capacity() {
        let mut bytes = Vec::with_capacity(16);
        bytes.extend_from_slice(b"secret");
        let allocation = bytes.as_ptr();
        wipe(&mut bytes);
        assert_eq!(bytes, [0; 16]);
        assert_eq!(bytes.as_ptr(), allocation);
    }

    #[test]
    fn counting_keeps_nothing() {
        let mut count = Count::default();
        serde_json::to_writer(&mut count, &"passphrase").unwrap();
        assert_eq!(count.0, 12);
    }
}
