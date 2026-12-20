//! Worker admission, registered request IDs, cancellation and cleanup.
use crate::request::{is_valid_request_id, jsonrpc_error};
use shared_kernel_domain::error::HachiError;
#[cfg(unix)]
use shared_platform_infrastructure::stdio::StdoutMonitor;
use shared_serialization_infrastructure::serde_json::Value;
use std::collections::{HashMap, HashSet};
#[cfg(unix)]
use std::io;
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
};

/// Most tool calls that may run at once. One more is refused with a JSON-RPC error instead of
/// starting another thread. A batch that runs tools counts as one slot and executes its members
/// one after another.
pub const MAX_IN_FLIGHT: usize = 8;
pub(super) type CancelFlags = HashMap<Value, Arc<AtomicBool>>;

#[derive(Default)]
pub(super) struct InFlight {
    pub(super) active: Mutex<Active>,
    #[cfg(unix)]
    pub(super) stdout: Option<StdoutMonitor>,
}

#[derive(Default)]
pub(super) struct Active {
    pub(super) workers: usize,
    pub(super) writing: usize,
    pub(super) flags: CancelFlags,
    pub(super) failed: Option<HachiError>,
}

impl Active {
    #[cfg(unix)]
    pub(super) fn broken_pipe(&mut self) {
        self.fail(HachiError::io("stdout", io::ErrorKind::BrokenPipe.into()));
    }

    pub(super) fn cancel_all(&self) {
        for flag in self.flags.values() {
            flag.store(true, Ordering::SeqCst);
        }
    }

    pub(super) fn fail(&mut self, err: HachiError) {
        self.failed.get_or_insert(err);
        self.cancel_all();
    }
}

impl InFlight {
    pub(super) fn active(&self) -> std::sync::MutexGuard<'_, Active> {
        self.active.lock().unwrap_or_else(|err| err.into_inner())
    }

    pub(super) fn try_acquire(
        &self,
        msg: &Value,
        runs_tool: bool,
    ) -> std::result::Result<Option<FlightGuard<'_>>, Value> {
        let mut active = self.active();
        if active.failed.is_some() {
            return Ok(None);
        }
        let mut seen = HashSet::new();
        for id in request_ids(msg) {
            if active.flags.contains_key(id) || !seen.insert(id) {
                return Err(jsonrpc_error(
                    id.clone(),
                    -32600,
                    "invalid request: duplicate request ID in flight or in this batch",
                ));
            }
        }
        if !runs_tool || active.workers >= MAX_IN_FLIGHT {
            return Ok(None);
        }
        let flags: CancelFlags = seen
            .into_iter()
            .map(|id| (id.clone(), Arc::new(AtomicBool::new(false))))
            .collect();
        active.flags.extend(flags.clone());
        active.workers += 1;
        Ok(Some(FlightGuard {
            hub: self,
            flags,
            writing: false,
        }))
    }

    pub(super) fn cancel_id(&self, id: &Value) {
        if let Some(flag) = self.active().flags.get(id) {
            flag.store(true, Ordering::SeqCst);
        }
    }

    pub(super) fn take_error(&self) -> Option<HachiError> {
        self.active().failed.take()
    }
}

pub(super) struct FlightGuard<'a> {
    pub(super) hub: &'a InFlight,
    pub(super) flags: CancelFlags,
    writing: bool,
}

impl FlightGuard<'_> {
    /// Release request IDs as a unit while keeping the worker's slot until flush.
    pub(super) fn start_writing(&mut self) {
        {
            let mut active = self.hub.active();
            for id in std::mem::take(&mut self.flags).into_keys() {
                active.flags.remove(&id);
            }
            active.writing += 1;
        }
        self.writing = true;
    }
}

impl Drop for FlightGuard<'_> {
    fn drop(&mut self) {
        let mut active = self.hub.active();
        for id in self.flags.keys() {
            active.flags.remove(id);
        }
        active.workers -= 1;
        if self.writing {
            active.writing -= 1;
        }
    }
}

fn request_ids(msg: &Value) -> impl Iterator<Item = &Value> {
    msg.as_array()
        .map(Vec::as_slice)
        .unwrap_or_else(|| std::slice::from_ref(msg))
        .iter()
        .filter_map(|message| message.get("id").filter(|id| is_valid_request_id(id)))
}

pub(super) fn note_cancellations(hub: &InFlight, msg: &Value) {
    let apply = |message: &Value| {
        if message.get("jsonrpc").and_then(Value::as_str) != Some("2.0")
            || message.get("id").is_some()
            || message.get("method").and_then(|method| method.as_str())
                != Some("notifications/cancelled")
        {
            return;
        }
        let Some(params) = message.get("params").and_then(Value::as_object) else {
            return;
        };
        let Some(id) = params.get("requestId").filter(|id| is_valid_request_id(id)) else {
            return;
        };
        hub.cancel_id(id);
    };
    match msg {
        Value::Array(items) => items.iter().for_each(apply),
        other => apply(other),
    }
}
