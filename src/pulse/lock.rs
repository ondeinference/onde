//! Exclusive locks on the queue's lock files. A lock lasts until its file is
//! closed, including when the process dies.
//!
//! Unix goes to `flock` directly, because `std::fs::File::lock` is missing on
//! some of the targets we ship.

use std::fs::File;
use std::io;

/// Wait for the lock.
pub(crate) fn lock(file: &File) -> io::Result<()> {
    #[cfg(unix)]
    {
        use rustix::fs::{flock, FlockOperation};
        Ok(flock(file, FlockOperation::LockExclusive)?)
    }
    #[cfg(not(unix))]
    {
        file.lock()
    }
}

/// Take the lock, or fail at once if someone else holds it.
pub(crate) fn try_lock(file: &File) -> io::Result<()> {
    #[cfg(unix)]
    {
        use rustix::fs::{flock, FlockOperation};
        Ok(flock(file, FlockOperation::NonBlockingLockExclusive)?)
    }
    #[cfg(not(unix))]
    {
        Ok(file.try_lock()?)
    }
}
