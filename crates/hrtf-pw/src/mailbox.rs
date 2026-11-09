//! Single-slot lock-free hand-over of a boxed value between two threads.
//!
//! `put` and `take` are one atomic operation each: wait-free, no allocation, no lock,
//! no syscall. The box is allocated and freed only on the non-RT side: the RT thread
//! takes a new engine from one mailbox and puts the old one into another, and the
//! setup thread frees it there.

use std::ptr;
use std::sync::atomic::{AtomicPtr, Ordering};

pub struct Mailbox<T> {
    slot: AtomicPtr<T>,
}

// The mailbox owns at most one `T` and moves it between threads.
unsafe impl<T: Send> Send for Mailbox<T> {}
unsafe impl<T: Send> Sync for Mailbox<T> {}

impl<T> Default for Mailbox<T> {
    fn default() -> Self {
        Mailbox {
            slot: AtomicPtr::new(ptr::null_mut()),
        }
    }
}

impl<T> Mailbox<T> {
    /// Deposit `v` if the slot is empty; gives it back otherwise.
    pub fn put(&self, v: Box<T>) -> Result<(), Box<T>> {
        let p = Box::into_raw(v);
        match self
            .slot
            .compare_exchange(ptr::null_mut(), p, Ordering::AcqRel, Ordering::Acquire)
        {
            Ok(_) => Ok(()),
            // SAFETY: `p` came from Box::into_raw above and was not published.
            Err(_) => Err(unsafe { Box::from_raw(p) }),
        }
    }

    /// Remove the value, if any.
    pub fn take(&self) -> Option<Box<T>> {
        let p = self.slot.swap(ptr::null_mut(), Ordering::AcqRel);
        if p.is_null() {
            None
        } else {
            // SAFETY: every non-null pointer in the slot came from Box::into_raw in
            // `put`, and the swap gave this thread exclusive ownership of it.
            Some(unsafe { Box::from_raw(p) })
        }
    }

    pub fn is_empty(&self) -> bool {
        self.slot.load(Ordering::Acquire).is_null()
    }
}

impl<T> Drop for Mailbox<T> {
    fn drop(&mut self) {
        drop(self.take());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    #[test]
    fn put_take() {
        let m = Mailbox::default();
        assert!(m.is_empty());
        m.put(Box::new(1)).unwrap();
        assert_eq!(*m.put(Box::new(2)).unwrap_err(), 2);
        assert_eq!(*m.take().unwrap(), 1);
        assert!(m.take().is_none());
    }

    #[test]
    fn cross_thread_no_loss() {
        let m = Arc::new(Mailbox::<u64>::default());
        let m2 = Arc::clone(&m);
        let n = 20_000u64;
        let t = std::thread::spawn(move || {
            let mut sum = 0u64;
            let mut got = 0;
            while got < n {
                if let Some(v) = m2.take() {
                    sum += *v;
                    got += 1;
                }
            }
            sum
        });
        for i in 0..n {
            let mut v = Box::new(i);
            loop {
                match m.put(v) {
                    Ok(()) => break,
                    Err(b) => v = b,
                }
            }
        }
        assert_eq!(t.join().unwrap(), n * (n - 1) / 2);
    }
}
