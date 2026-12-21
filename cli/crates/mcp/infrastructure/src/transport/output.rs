//! Serialize complete response frames under one lock after checking cancellations.
use super::{FlightGuard, InFlight};
use crate::MAX_RESPONSE_BYTES;
use crate::encoding::encode_response;
use shared_kernel_domain::error::{HachiError, Result};
use shared_serialization_infrastructure::serde_json::Value;
use std::io::Write;
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
};

pub(super) struct ResponseFrame {
    pub(super) batch: bool,
    pub(super) replies: Vec<(Vec<u8>, Option<Arc<AtomicBool>>)>,
}

impl ResponseFrame {
    pub(super) fn push(
        &mut self,
        resp: &Value,
        room: usize,
        flag: Option<&Arc<AtomicBool>>,
    ) -> usize {
        let bytes = encode_response(resp, room);
        let len = bytes.len();
        self.replies.push((bytes, flag.cloned()));
        len
    }

    pub(super) fn write_to(mut self, writer: &mut impl Write) -> Result<()> {
        // The caller holds the stdout lock. Recheck even replies that finished before
        // a slow sibling or before another writer released the lock.
        self.replies
            .retain(|(_, flag)| !flag.as_ref().is_some_and(|f| f.load(Ordering::SeqCst)));
        if self.replies.is_empty() {
            return Ok(());
        }
        for (index, (bytes, _)) in self.replies.iter().enumerate() {
            if self.batch {
                write_bytes(writer, if index == 0 { b"[" } else { b"," })?;
            }
            write_bytes(writer, bytes)?;
        }
        write_bytes(writer, if self.batch { b"]\n" } else { b"\n" })?;
        writer.flush().map_err(|e| HachiError::io("stdout", e))
    }
}

/// Stdout shared by the reader thread and tool workers. Each write is one complete frame.
pub(super) struct SharedWriter<'a, W> {
    pub(super) hub: &'a InFlight,
    pub(super) inner: Mutex<W>,
    #[cfg(test)]
    pub(super) before_lock: Option<std::sync::mpsc::Sender<()>>,
}

impl<W: Write> SharedWriter<'_, W> {
    pub(super) fn write_frame(
        &self,
        frame: ResponseFrame,
        guard: Option<&mut FlightGuard<'_>>,
    ) -> Result<()> {
        if frame.replies.is_empty() {
            return Ok(());
        }
        #[cfg(test)]
        if let Some(tx) = &self.before_lock {
            let _ = tx.send(());
        }
        let mut writer = self.inner.lock().unwrap_or_else(|err| err.into_inner());
        // While queued, IDs must still reject duplicates and receive cancellations.
        // Only a worker's final frame retires them, never a progress notification.
        if let Some(guard) = guard {
            guard.start_writing();
        }
        frame.write_to(&mut *writer)
    }
}

pub(super) fn emit<W: Write>(out: &SharedWriter<W>, resp: &Value) -> Result<()> {
    let mut frame = ResponseFrame {
        batch: false,
        replies: Vec::new(),
    };
    frame.push(resp, MAX_RESPONSE_BYTES, None);
    out.write_frame(frame, None)
}

fn write_bytes<W: Write>(writer: &mut W, bytes: &[u8]) -> Result<()> {
    writer
        .write_all(bytes)
        .map_err(|e| HachiError::io("stdout", e))
}
