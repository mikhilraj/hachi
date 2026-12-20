//! Poll a Unix input stream while checking for a disconnected stdout peer.

use std::fs::File;
use std::io;
#[cfg(target_vendor = "apple")]
use std::io::Write;
use std::os::fd::{AsFd, AsRawFd};
#[cfg(target_vendor = "apple")]
use std::sync::Mutex;

/// Duplicate stdin so that buffering can happen above, rather than below, the readiness poll.
pub fn open_stdin() -> io::Result<File> {
    io::stdin().as_fd().try_clone_to_owned().map(File::from)
}

/// A pipe or socket whose peer can disappear while the caller waits for input.
pub struct StdoutMonitor(OutputKind);

impl StdoutMonitor {
    /// Ordinary files and terminals need no disconnect monitor.
    pub fn open() -> io::Result<Option<Self>> {
        Ok(OutputKind::open()?.map(Self))
    }

    /// Stream sockets on Apple platforms require writes coordinated with the
    /// monitor so backpressure is distinguishable from a closed reader.
    #[cfg(target_vendor = "apple")]
    pub fn stream(&self) -> Option<impl Write + Send + '_> {
        match &self.0 {
            OutputKind::Stream(stream) => Some(stream),
            OutputKind::Poll => None,
        }
    }

    fn poll_stdout(&self) -> bool {
        // A Darwin socket's read-side EOF would wake every poll during drain.
        matches!(self.0, OutputKind::Poll) || !cfg!(target_vendor = "apple")
    }
}

/// Input readiness includes hangup. Only a read can confirm EOF.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StdioEvents {
    pub input_ready: bool,
    pub output_disconnected: bool,
}

/// Wait once. After EOF callers may pass no input while draining outstanding output.
pub fn poll_stdio(
    input: Option<&File>,
    output: Option<&StdoutMonitor>,
    timeout_ms: u16,
) -> io::Result<StdioEvents> {
    let mut fds = [
        input_descriptor(input),
        libc::pollfd {
            fd: if output.is_some_and(StdoutMonitor::poll_stdout) {
                libc::STDOUT_FILENO
            } else {
                -1
            },
            events: libc::POLLERR | libc::POLLHUP,
            revents: 0,
        },
    ];
    poll(&mut fds, timeout_ms)?;
    Ok(StdioEvents {
        input_ready: fds[0].revents != 0,
        output_disconnected: output.is_some_and(|out| out.0.disconnected(fds[1].revents)),
    })
}

/// Wait only for input, without a disconnected output descriptor waking the poll.
pub fn poll_input(input: &File, timeout_ms: u16) -> io::Result<bool> {
    let mut fds = [input_descriptor(Some(input))];
    poll(&mut fds, timeout_ms)?;
    Ok(fds[0].revents != 0)
}

fn input_descriptor(input: Option<&File>) -> libc::pollfd {
    libc::pollfd {
        fd: input.map_or(-1, AsRawFd::as_raw_fd),
        events: libc::POLLIN,
        revents: 0,
    }
}

fn poll(fds: &mut [libc::pollfd], timeout_ms: u16) -> io::Result<()> {
    // SAFETY: fds is a slice of initialized entries for the duration of the call.
    if unsafe {
        libc::poll(
            fds.as_mut_ptr(),
            fds.len() as libc::nfds_t,
            timeout_ms.into(),
        )
    } < 0
    {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

enum OutputKind {
    Poll,
    #[cfg(target_vendor = "apple")]
    Stream(DarwinStream),
    #[cfg(not(target_vendor = "apple"))]
    Stream,
}

fn socket_int(file: &std::fs::File, option: libc::c_int) -> io::Result<libc::c_int> {
    let mut value: libc::c_int = 0;
    let mut len = size_of_val(&value) as libc::socklen_t;
    // SAFETY: the supplied buffer holds one int for the duration of the call.
    if unsafe {
        libc::getsockopt(
            file.as_raw_fd(),
            libc::SOL_SOCKET,
            option,
            (&raw mut value).cast(),
            &mut len,
        )
    } < 0
    {
        return Err(io::Error::last_os_error());
    }
    Ok(value)
}

impl OutputKind {
    fn open() -> io::Result<Option<Self>> {
        use std::os::unix::fs::FileTypeExt;

        let file = std::fs::File::from(io::stdout().as_fd().try_clone_to_owned()?);
        let kind = file.metadata()?.file_type();
        if !kind.is_socket() {
            return Ok(kind.is_fifo().then_some(Self::Poll));
        }

        // A zero-byte send would deliver a real message on a datagram or seqpacket socket.
        if socket_int(&file, libc::SO_TYPE)? != libc::SOCK_STREAM {
            return Ok(Some(Self::Poll));
        }
        #[cfg(target_vendor = "apple")]
        return Ok(Some(Self::Stream(DarwinStream::new(file)?)));
        #[cfg(not(target_vendor = "apple"))]
        Ok(Some(Self::Stream))
    }

    fn disconnected(&self, events: libc::c_short) -> bool {
        if events & (libc::POLLERR | libc::POLLNVAL) != 0 {
            return true;
        }
        match self {
            Self::Poll => events & libc::POLLHUP != 0,
            #[cfg(target_vendor = "apple")]
            Self::Stream(stream) => stream.write_capacity(&stream.lock_queue()).is_err(),
            #[cfg(not(target_vendor = "apple"))]
            Self::Stream => {
                // A peer can close its reader without causing POLLHUP on Linux.
                // SAFETY: send reads no bytes and cannot block or raise SIGPIPE.
                let sent = unsafe {
                    libc::send(
                        libc::STDOUT_FILENO,
                        b"".as_ptr().cast(),
                        0,
                        libc::MSG_DONTWAIT | libc::MSG_NOSIGNAL,
                    )
                };
                sent < 0
                    && !matches!(
                        io::Error::last_os_error().kind(),
                        io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted
                    )
            }
        }
    }
}

// Darwin Unix streams silently discard writes after peer SHUT_RD. Both that
// shutdown and ordinary backpressure suppress EVFILT_WRITE without EV_EOF.
#[cfg(target_vendor = "apple")]
struct DarwinStream {
    file: std::fs::File,
    queue: Mutex<std::os::fd::OwnedFd>,
    // A second kqueue, so a writer can block for room without the queue lock
    // that the disconnect check needs.
    waiter: std::os::fd::OwnedFd,
    local: bool,
}

#[cfg(target_vendor = "apple")]
impl DarwinStream {
    fn new(file: std::fs::File) -> io::Result<Self> {
        use std::os::fd::{FromRawFd, OwnedFd};

        // SAFETY: sockaddr is plain data. Only the family of the address is needed.
        let mut addr: libc::sockaddr = unsafe { std::mem::zeroed() };
        let mut len = size_of_val(&addr) as libc::socklen_t;
        // SAFETY: getsockname truncates the address to the supplied buffer size.
        if unsafe { libc::getsockname(file.as_raw_fd(), &mut addr, &mut len) } < 0 {
            return Err(io::Error::last_os_error());
        }
        let local = i32::from(addr.sa_family) == libc::AF_UNIX;
        if local {
            let low: libc::c_int = 1;
            // SAFETY: SO_SNDLOWAT reads one int for the duration of the call.
            if unsafe {
                libc::setsockopt(
                    file.as_raw_fd(),
                    libc::SOL_SOCKET,
                    libc::SO_SNDLOWAT,
                    (&raw const low).cast(),
                    size_of_val(&low) as libc::socklen_t,
                )
            } < 0
            {
                return Err(io::Error::last_os_error());
            }
        }
        let kqueue = || {
            // SAFETY: kqueue takes no arguments and returns a new descriptor on success.
            let fd = unsafe { libc::kqueue() };
            if fd < 0 {
                return Err(io::Error::last_os_error());
            }
            // SAFETY: take sole ownership of the descriptor just created.
            Ok(unsafe { OwnedFd::from_raw_fd(fd) })
        };
        Ok(Self {
            file,
            queue: Mutex::new(kqueue()?),
            waiter: kqueue()?,
            local,
        })
    }

    fn lock_queue(&self) -> std::sync::MutexGuard<'_, std::os::fd::OwnedFd> {
        self.queue.lock().unwrap_or_else(|e| e.into_inner())
    }

    // Serialize the empty-queue check and second kevent with all local writes.
    // A reader can drain the queue between observations, restoring writability.
    fn write_capacity(&self, queue: &std::os::fd::OwnedFd) -> io::Result<usize> {
        let room = self.write_event(queue, 0)?;
        #[cfg(target_os = "macos")]
        if room == 0 && self.local && self.send_buffer_empty() {
            let room = self.write_event(queue, 0)?;
            if room == 0 {
                return Err(io::ErrorKind::BrokenPipe.into());
            }
            return Ok(room);
        }
        Ok(room)
    }

    #[cfg(target_os = "macos")]
    fn send_buffer_empty(&self) -> bool {
        let fd = self.file.as_raw_fd();
        // A zero-byte send succeeds even on SHUT_RD, but refreshes the sender's
        // accounting after the peer discarded unread data. SO_NWRITE stays zero
        // even for a full Unix stream because the bytes live on the peer.
        // SAFETY: this is a stream socket and send reads no bytes.
        if unsafe {
            libc::send(
                fd,
                b"".as_ptr().cast(),
                0,
                libc::MSG_DONTWAIT | libc::MSG_NOSIGNAL,
            )
        } < 0
        {
            return false;
        }

        // macOS sys/proc_info.h: socket_fdinfo.psi.soi_snd.sbi_hiwat is the
        // remaining byte allowance. SO_SNDBUF includes the bytes still queued.
        // libc exposes proc_pidfdinfo but not this structure. Only accept the
        // known ABI and treat unavailable accounting as backpressure.
        const PROC_PIDFDSOCKETINFO: libc::c_int = 3;
        const SOCKET_FDINFO_SIZE: usize = 792;
        const SND_HIWAT: usize = 236;
        let mut info = [0i32; SOCKET_FDINFO_SIZE / 4];
        // SAFETY: info is a writable buffer of exactly the supplied byte size.
        let n = unsafe {
            libc::proc_pidfdinfo(
                libc::getpid(),
                fd,
                PROC_PIDFDSOCKETINFO,
                info.as_mut_ptr().cast(),
                SOCKET_FDINFO_SIZE as libc::c_int,
            )
        };
        n == SOCKET_FDINFO_SIZE as libc::c_int
            && socket_int(&self.file, libc::SO_SNDBUF)
                .is_ok_and(|total| total > 0 && info[SND_HIWAT / 4] == total)
    }

    /// Report the room for a write, waiting up to `wait_ms` for some. Zero means none yet.
    fn write_event(
        &self,
        queue: &std::os::fd::OwnedFd,
        wait_ms: libc::c_long,
    ) -> io::Result<usize> {
        let change = libc::kevent {
            ident: self.file.as_raw_fd() as usize,
            filter: libc::EVFILT_WRITE,
            flags: libc::EV_ADD,
            fflags: 0,
            data: 0,
            udata: std::ptr::null_mut(),
        };
        let timeout = libc::timespec {
            tv_sec: 0,
            tv_nsec: wait_ms * 1_000_000,
        };
        loop {
            let mut event = change;
            // SAFETY: both event buffers and the timeout live through kevent.
            let n = unsafe { libc::kevent(queue.as_raw_fd(), &change, 1, &mut event, 1, &timeout) };
            if n < 0 {
                let err = io::Error::last_os_error();
                if err.kind() == io::ErrorKind::Interrupted {
                    continue;
                }
                return Err(err);
            }
            if n == 0 {
                return Ok(0);
            }
            if event.flags & (libc::EV_EOF | libc::EV_ERROR) != 0 {
                return Err(io::ErrorKind::BrokenPipe.into());
            }
            return Ok(event.data.max(0) as usize);
        }
    }
}

#[cfg(target_vendor = "apple")]
impl Write for &DarwinStream {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if !self.local || bytes.is_empty() {
            return (&self.file).write(bytes);
        }
        loop {
            let queue = self.lock_queue();
            let room = self.write_capacity(&queue)?;
            if room != 0 {
                return (&self.file).write(&bytes[..bytes.len().min(room)]);
            }
            drop(queue);
            // A reader that makes room wakes this wait. A peer SHUT_RD never does,
            // so the timeout returns to the full check above.
            self.write_event(&self.waiter, 50)?;
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        (&self.file).flush()
    }
}

#[cfg(test)]
mod tests {
    use std::io::{Read, Write};
    use std::os::fd::OwnedFd;
    use std::os::unix::net::UnixStream;

    use super::*;

    #[test]
    fn a_hangup_wakes_the_reader_without_discarding_queued_input() {
        let (reader, mut peer) = UnixStream::pair().expect("socket pair");
        let mut file = File::from(OwnedFd::from(reader));
        assert!(!poll_input(&file, 0).expect("idle"));
        peer.write_all(b"x").expect("send");
        drop(peer);
        let events = poll_stdio(Some(&file), None, 100).expect("poll");
        assert!(events.input_ready);
        assert!(!events.output_disconnected);
        let mut byte = [0];
        file.read_exact(&mut byte).expect("queued byte");
        assert_eq!(&byte, b"x");
        assert!(poll_input(&file, 100).expect("hangup"));
        assert_eq!(file.read(&mut byte).expect("EOF"), 0);
        assert!(!poll_stdio(None, None, 0).expect("draining").input_ready);
    }
}
