//! Overwrite secret bytes before their memory is released.
//!
//! This shortens how long a password or passphrase stays in freed memory. It
//! cannot reach copies made by the kernel, the HTTP stack or swap.

use std::io;
use std::sync::atomic::{Ordering, compiler_fence};

/// A crash must not write a password or passphrase to disk.
pub fn keep_out_of_core_dumps() {
    let none = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    // SAFETY: setrlimit reads one live rlimit. Lowering a limit is always allowed.
    unsafe { libc::setrlimit(libc::RLIMIT_CORE, &raw const none) };
}

/// Zero every byte of the allocation, including spare capacity.
pub(crate) fn wipe(bytes: &mut Vec<u8>) {
    let start = bytes.as_mut_ptr();
    for i in 0..bytes.capacity() {
        // SAFETY: `i` is within the Vec's allocation; volatile keeps the store.
        unsafe { std::ptr::write_volatile(start.add(i), 0) };
    }
    compiler_fence(Ordering::SeqCst);
}

/// A buffer that may hold a secret and is wiped when dropped. It must not grow
/// after it holds one, since growing would release an unwiped copy.
pub(crate) struct Wiped(pub(crate) Vec<u8>);

impl Wiped {
    pub(crate) fn with_capacity(capacity: usize) -> Self {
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
pub(crate) struct Count(pub(crate) usize);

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
        wipe(&mut bytes);
        assert_eq!(bytes, [0; 6]);
        // SAFETY: the allocation holds 16 initialized-by-wipe bytes.
        let spare = unsafe { std::slice::from_raw_parts(bytes.as_ptr(), bytes.capacity()) };
        assert!(spare.iter().all(|&b| b == 0));
    }

    #[test]
    fn counting_keeps_nothing() {
        let mut count = Count::default();
        serde_json::to_writer(&mut count, &"passphrase").unwrap();
        assert_eq!(count.0, 12);
    }
}
