use serde::{Deserialize, Serialize};

/// One recorded kernel or app event kept in the in-memory ring.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct EventRecord {
    pub kind: String,
    pub detail: String,
    pub timestamp_ns: u64,
}

/// Sent by the crash catcher inside a protected machine to the trigger service.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct TriggerRequest {
    pub signal: i32,
    pub pid: u32,
    pub exe: String,
    pub timestamp_unix: u64,
    pub events: Vec<EventRecord>,
}

/// Returned by the trigger service after resolving the caller's machine via WhoIs.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct WhoIsResponse {
    pub machine_id: String,
}

/// Sent by the trigger service to guardiand after the WhoIs check.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CrashReport {
    pub machine_id: String,
    pub signal: i32,
    pub pid: u32,
    pub exe: String,
    pub timestamp_unix: u64,
    pub events: Vec<EventRecord>,
}
