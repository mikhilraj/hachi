//! Process stdio adapter and Unix disconnect monitoring.
#[cfg(unix)]
use super::serve_with_hub;
use super::{Endpoint, InFlight};
#[cfg(unix)]
use shared_kernel_domain::error::HachiError;
use shared_kernel_domain::error::Result;
#[cfg(unix)]
use shared_platform_infrastructure::stdio::{self, StdoutMonitor};
use std::io::{self, BufWriter};

/// Serve the MCP JSON-RPC 2.0 protocol over process `stdin` / `stdout`.
pub fn serve_stdio(server: &mut impl Endpoint) -> Result<()> {
    let writer = BufWriter::new(io::stdout());
    #[cfg(unix)]
    {
        let hub = InFlight {
            stdout: StdoutMonitor::open().map_err(|e| HachiError::io("stdout", e))?,
            ..InFlight::default()
        };
        // Buffer above the poll, so a complete buffered line never waits for more input.
        let file = stdio::open_stdin().map_err(|e| HachiError::io("stdin", e))?;
        let reader = io::BufReader::new(SessionInput { file, hub: &hub });
        #[cfg(target_vendor = "apple")]
        if let Some(stream) = hub.stdout.as_ref().and_then(StdoutMonitor::stream) {
            return serve_with_hub(server, reader, BufWriter::new(stream), &hub);
        }
        serve_with_hub(server, reader, writer, &hub)
    }
    #[cfg(not(unix))]
    super::serve_io(server, io::stdin().lock(), writer)
}

#[cfg(unix)]
struct SessionInput<'a> {
    file: std::fs::File,
    hub: &'a InFlight,
}

#[cfg(unix)]
pub(super) enum InputStatus {
    Waiting,
    Ready,
    CheckEof,
}

#[cfg(unix)]
impl io::Read for SessionInput<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        while !self.hub.has_failed() {
            match self.hub.poll_stdio(Some(&self.file)) {
                InputStatus::Waiting => continue,
                InputStatus::Ready => return self.file.read(buf),
                InputStatus::CheckEof => {
                    // A hangup can still have queued requests. Only an empty
                    // read confirms both ends closed while the server was idle.
                    if self.file.read(buf)? != 0 {
                        self.hub.active().broken_pipe();
                    }
                    return Ok(0);
                }
            }
        }
        Ok(0)
    }
}

impl InFlight {
    #[cfg(unix)]
    pub(super) fn poll_stdio(&self, stdin: Option<&std::fs::File>) -> InputStatus {
        match self.wait_for_input(stdin) {
            Ok(status) => status,
            Err(err) => {
                if err.kind() != io::ErrorKind::Interrupted {
                    self.active().fail(HachiError::io("stdio", err));
                }
                InputStatus::Waiting
            }
        }
    }

    #[cfg(unix)]
    fn wait_for_input(&self, stdin: Option<&std::fs::File>) -> io::Result<InputStatus> {
        let events = stdio::poll_stdio(stdin, self.stdout.as_ref(), 50)?;
        if events.output_disconnected {
            // At EOF let writes report their own errors. A client may already have
            // received the final newline while the worker is still in flush().
            let idle = {
                let active = self.active();
                active.workers == active.writing
            };
            // Only this thread starts tools, so none starts during the second poll.
            if idle {
                let Some(input) = stdin else {
                    return Ok(InputStatus::Waiting);
                };
                // A client that closes both ends can close stdout first. Give its
                // stdin a moment to follow before treating stdout as lost.
                if events.input_ready || stdio::poll_input(input, 25)? {
                    return Ok(InputStatus::CheckEof);
                }
            }
            self.active().broken_pipe();
            return Ok(InputStatus::Waiting);
        }
        Ok(if events.input_ready {
            InputStatus::Ready
        } else {
            InputStatus::Waiting
        })
    }

    #[cfg(unix)]
    pub(super) fn has_running_tools(&self) -> bool {
        let active = self.active();
        active.workers != active.writing && active.failed.is_none()
    }

    #[cfg(unix)]
    fn has_failed(&self) -> bool {
        self.active().failed.is_some()
    }
}
