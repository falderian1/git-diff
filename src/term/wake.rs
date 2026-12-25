//! A self-pipe that lets worker threads wake a blocked event loop.
//!
//! The UI thread waits in `poll(2)` on stdin and this pipe at the same time.
//! Background reads and writes drop one byte into the pipe when they finish,
//! so the next frame does not wait for a timeout to notice.

use std::io;
use std::os::fd::RawFd;
use std::sync::Arc;

struct Inner {
    read_fd: RawFd,
    write_fd: RawFd,
}

impl Drop for Inner {
    fn drop(&mut self) {
        if self.read_fd >= 0 {
            unsafe { libc::close(self.read_fd) };
        }
        if self.write_fd >= 0 {
            unsafe { libc::close(self.write_fd) };
        }
    }
}

#[derive(Clone)]
pub struct Waker {
    inner: Arc<Inner>,
}

impl Waker {
    pub fn new() -> io::Result<Self> {
        let mut fds = [-1 as RawFd; 2];
        if unsafe { libc::pipe(fds.as_mut_ptr()) } != 0 {
            return Err(io::Error::last_os_error());
        }
        for fd in fds {
            unsafe {
                let flags = libc::fcntl(fd, libc::F_GETFL);
                if flags >= 0 {
                    libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK);
                }
                let fd_flags = libc::fcntl(fd, libc::F_GETFD);
                if fd_flags >= 0 {
                    libc::fcntl(fd, libc::F_SETFD, fd_flags | libc::FD_CLOEXEC);
                }
            }
        }
        Ok(Self {
            inner: Arc::new(Inner {
                read_fd: fds[0],
                write_fd: fds[1],
            }),
        })
    }

    pub fn disabled() -> Self {
        Self {
            inner: Arc::new(Inner {
                read_fd: -1,
                write_fd: -1,
            }),
        }
    }

    pub fn read_fd(&self) -> RawFd {
        self.inner.read_fd
    }

    /// Wake the waiter. Non-blocking and safe to call from any thread; a full
    /// pipe already means a wake is pending, so a failed write is fine.
    pub fn notify(&self) {
        if self.inner.write_fd < 0 {
            return;
        }
        let byte = 1u8;
        unsafe {
            libc::write(self.inner.write_fd, (&byte as *const u8).cast(), 1);
        }
    }

    /// Empty the pipe after `poll` reported it readable.
    pub fn drain(&self) {
        if self.inner.read_fd < 0 {
            return;
        }
        let mut buf = [0u8; 64];
        loop {
            let n = unsafe {
                libc::read(
                    self.inner.read_fd,
                    buf.as_mut_ptr().cast(),
                    buf.len() as libc::size_t,
                )
            };
            if n <= 0 {
                break;
            }
        }
    }
}
