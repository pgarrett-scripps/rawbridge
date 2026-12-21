//! Copies everything the process writes to stderr into a buffer, while still passing it to
//! the real stderr unchanged (Unix: fd 2 is redirected through a pipe and a forwarding
//! thread). Elsewhere [`StderrTee::start`] returns `None` and the report falls back to the
//! console's stderr tap.

#[cfg(unix)]
pub use unix::StderrTee;

#[cfg(not(unix))]
pub struct StderrTee;

#[cfg(not(unix))]
impl StderrTee {
    pub fn start() -> Option<Self> {
        None
    }
    pub fn take(&mut self) -> Vec<u8> {
        Vec::new()
    }
    pub fn finish(self) -> Vec<u8> {
        Vec::new()
    }
}

#[cfg(unix)]
mod unix {
    use std::io::Write;
    use std::sync::{Arc, Condvar, Mutex};
    use std::thread::JoinHandle;
    use std::time::Duration;

    /// Start of the in-band sync marker; followed by 20 decimal digits and `MARK_END`.
    const MARK: &[u8] = b"\x1b[msc-report-sync:";
    const DIGITS: usize = 20;
    const MARK_END: u8 = b']';
    const MARK_LEN: usize = MARK.len() + DIGITS + 1;

    #[derive(Default)]
    struct Shared {
        captured: Vec<u8>,
        synced: u64,
        closed: bool,
    }

    /// The running tee. Call [`StderrTee::finish`] before the process exits so that every byte
    /// reaches the real stderr.
    pub struct StderrTee {
        saved: libc::c_int,
        seq: u64,
        shared: Arc<(Mutex<Shared>, Condvar)>,
        thread: Option<JoinHandle<()>>,
    }

    fn write_fd(fd: libc::c_int, mut data: &[u8]) {
        while !data.is_empty() {
            // SAFETY: writing from a valid slice to an fd we own.
            let n = unsafe { libc::write(fd, data.as_ptr().cast(), data.len()) };
            if n < 0 {
                if std::io::Error::last_os_error().kind() == std::io::ErrorKind::Interrupted {
                    continue;
                }
                return; // stderr closed: drop, as the console does
            }
            data = &data[n as usize..];
        }
    }

    /// Longest suffix of `buf` that is a proper prefix of [`MARK`].
    fn partial_mark_suffix(buf: &[u8]) -> usize {
        (1..MARK.len().min(buf.len() + 1))
            .rev()
            .find(|&k| buf[buf.len() - k..] == MARK[..k])
            .unwrap_or(0)
    }

    fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
        hay.windows(needle.len()).position(|w| w == needle)
    }

    fn forward(saved: libc::c_int, read_fd: libc::c_int, shared: &(Mutex<Shared>, Condvar)) {
        let (lock, cv) = shared;
        let mut pending: Vec<u8> = Vec::new();
        let mut buf = vec![0u8; 64 * 1024];
        loop {
            // SAFETY: reading into a valid buffer from the pipe we own.
            let n = unsafe { libc::read(read_fd, buf.as_mut_ptr().cast(), buf.len()) };
            if n < 0 {
                if std::io::Error::last_os_error().kind() == std::io::ErrorKind::Interrupted {
                    continue;
                }
                break;
            }
            if n == 0 {
                break;
            }
            pending.extend_from_slice(&buf[..n as usize]);
            loop {
                match find(&pending, MARK) {
                    Some(i) if pending.len() >= i + MARK_LEN => {
                        let text = &pending[..i];
                        write_fd(saved, text);
                        let digits = &pending[i + MARK.len()..i + MARK.len() + DIGITS];
                        let seq = std::str::from_utf8(digits)
                            .ok()
                            .and_then(|d| d.parse::<u64>().ok());
                        let mut g = lock.lock().unwrap_or_else(|e| e.into_inner());
                        g.captured.extend_from_slice(text);
                        if let Some(seq) = seq
                            && pending[i + MARK_LEN - 1] == MARK_END
                        {
                            g.synced = g.synced.max(seq);
                        }
                        drop(g);
                        cv.notify_all();
                        pending.drain(..i + MARK_LEN);
                    }
                    Some(i) => {
                        // marker not complete yet: pass on what precedes it
                        let text: Vec<u8> = pending.drain(..i).collect();
                        write_fd(saved, &text);
                        lock.lock()
                            .unwrap_or_else(|e| e.into_inner())
                            .captured
                            .extend_from_slice(&text);
                        break;
                    }
                    None => {
                        let keep = partial_mark_suffix(&pending);
                        let text: Vec<u8> = pending.drain(..pending.len() - keep).collect();
                        write_fd(saved, &text);
                        lock.lock()
                            .unwrap_or_else(|e| e.into_inner())
                            .captured
                            .extend_from_slice(&text);
                        break;
                    }
                }
            }
        }
        write_fd(saved, &pending);
        let mut g = lock.lock().unwrap_or_else(|e| e.into_inner());
        g.captured.extend_from_slice(&pending);
        g.closed = true;
        drop(g);
        cv.notify_all();
        // SAFETY: closing the read end we own.
        unsafe { libc::close(read_fd) };
    }

    impl StderrTee {
        /// Redirects fd 2 through the tee. `None` if a system call fails (nothing changed).
        pub fn start() -> Option<Self> {
            let _ = std::io::stderr().flush();
            let mut fds = [0 as libc::c_int; 2];
            // SAFETY: plain fd syscalls; every failure path closes what it opened.
            unsafe {
                if libc::pipe(fds.as_mut_ptr()) != 0 {
                    return None;
                }
                let saved = libc::dup(2);
                if saved < 0 {
                    libc::close(fds[0]);
                    libc::close(fds[1]);
                    return None;
                }
                if libc::dup2(fds[1], 2) < 0 {
                    libc::close(fds[0]);
                    libc::close(fds[1]);
                    libc::close(saved);
                    return None;
                }
                libc::close(fds[1]);
                let shared = Arc::new((Mutex::new(Shared::default()), Condvar::new()));
                let s2 = shared.clone();
                let read_fd = fds[0];
                let thread = std::thread::Builder::new()
                    .name("msc-report-stderr".to_string())
                    .spawn(move || forward(saved, read_fd, &s2));
                let Ok(thread) = thread else {
                    libc::dup2(saved, 2);
                    libc::close(saved);
                    libc::close(read_fd);
                    return None;
                };
                Some(StderrTee {
                    saved,
                    seq: 0,
                    shared,
                    thread: Some(thread),
                })
            }
        }

        /// Everything written to stderr since the last call (waits until the forwarding
        /// thread has caught up).
        pub fn take(&mut self) -> Vec<u8> {
            self.seq += 1;
            let mark = {
                let mut m = MARK.to_vec();
                m.extend_from_slice(format!("{:0w$}", self.seq, w = DIGITS).as_bytes());
                m.push(MARK_END);
                m
            };
            {
                // hold the std lock so no other Rust writer interleaves with the marker
                let mut err = std::io::stderr().lock();
                let _ = err.flush();
                write_fd(2, &mark);
            }
            let (lock, cv) = &*self.shared;
            let mut g = lock.lock().unwrap_or_else(|e| e.into_inner());
            while g.synced < self.seq && !g.closed {
                let (ng, timeout) = cv
                    .wait_timeout(g, Duration::from_secs(10))
                    .unwrap_or_else(|e| e.into_inner());
                g = ng;
                if timeout.timed_out() {
                    break;
                }
            }
            std::mem::take(&mut g.captured)
        }

        /// Restores fd 2, drains the pipe and returns what was not yet taken.
        pub fn finish(mut self) -> Vec<u8> {
            let rest = self.take();
            let _ = std::io::stderr().flush();
            // SAFETY: restoring the saved fd closes the pipe's only write end.
            unsafe {
                libc::dup2(self.saved, 2);
            }
            if let Some(t) = self.thread.take() {
                let _ = t.join();
            }
            // SAFETY: the forwarding thread has exited; the saved copy is no longer used.
            unsafe {
                libc::close(self.saved);
            }
            let (lock, _) = &*self.shared;
            let mut tail = rest;
            tail.extend(std::mem::take(
                &mut lock.lock().unwrap_or_else(|e| e.into_inner()).captured,
            ));
            tail
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn partial_suffix() {
            assert_eq!(partial_mark_suffix(b"abc"), 0);
            assert_eq!(partial_mark_suffix(b"abc\x1b"), 1);
            assert_eq!(partial_mark_suffix(b"abc\x1b[msc"), 5);
            assert_eq!(partial_mark_suffix(b""), 0);
        }
    }
}
