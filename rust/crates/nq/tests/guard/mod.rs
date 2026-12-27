//! A child of a test that does not outlive it: killed when dropped, also
//! while the test panics.

use std::ops::{Deref, DerefMut};
use std::process::Child;

pub struct Guard(Child);

pub trait Guarded {
    fn guarded(self) -> Guard;
}

impl Guarded for Child {
    fn guarded(self) -> Guard {
        Guard(self)
    }
}

impl Deref for Guard {
    type Target = Child;

    fn deref(&self) -> &Child {
        &self.0
    }
}

impl DerefMut for Guard {
    fn deref_mut(&mut self) -> &mut Child {
        &mut self.0
    }
}

impl Drop for Guard {
    fn drop(&mut self) {
        // One that has ended is waited for all the same.
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}
