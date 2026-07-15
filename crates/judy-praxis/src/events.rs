//! Gap-detecting cursor reads from Praxis's durable deployment event store.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{AdapterError, PraxisClient, endpoint::path_segment};

/// One public Praxis `CloudEvent` paired with its deployment-local sequence.
#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PraxisEvent {
    /// Monotonic sequence assigned by Praxis's deployment event store.
    pub sequence: u64,
    /// `CloudEvent` record retained exactly for later normalization and evidence.
    pub event: Value,
}

/// One validated contiguous cursor page.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct EventBatch {
    events: Vec<PraxisEvent>,
    next_cursor: u64,
}

impl EventBatch {
    /// Contiguous events in authority order.
    #[must_use]
    pub fn events(&self) -> &[PraxisEvent] {
        &self.events
    }

    /// Last accepted sequence, or the caller cursor for an empty page.
    #[must_use]
    pub const fn next_cursor(&self) -> u64 {
        self.next_cursor
    }
}

impl PraxisClient {
    /// Read every event after `cursor` and require a contiguous sequence.
    ///
    /// This method does not persist or acknowledge the returned cursor. The
    /// Judy supervisor must commit normalized evidence and its source cursor in
    /// one authoritative operation before requesting the next page.
    ///
    /// # Errors
    ///
    /// Returns an unsafe-key, HTTP, projection, duplicate, ordering, or gap
    /// error. A missing sequence is never interpreted as retention or EOF.
    pub async fn list_events_since(
        &self,
        deployment_key: &str,
        cursor: u64,
    ) -> Result<EventBatch, AdapterError> {
        let key = path_segment(deployment_key)?;
        let events: Vec<PraxisEvent> =
            self.transport.post(&format!("/DeploymentEventStore/{key}/ListSince"), &cursor).await?;
        let mut expected =
            cursor.checked_add(1).ok_or(AdapterError::InvalidResponse("event cursor exhausted"))?;
        for event in &events {
            if event.sequence != expected {
                return Err(AdapterError::EventCursorGap { expected, observed: event.sequence });
            }
            if !event.event.is_object() {
                return Err(AdapterError::InvalidResponse("CloudEvent must be a JSON object"));
            }
            expected = expected
                .checked_add(1)
                .ok_or(AdapterError::InvalidResponse("event sequence exhausted"))?;
        }
        let next_cursor = events.last().map_or(cursor, |event| event.sequence);
        Ok(EventBatch { events, next_cursor })
    }

    /// Read Praxis's current durable event count for a terminal-horizon check.
    ///
    /// A contiguous page proves only the records it contains. Comparing its
    /// cursor with this independent public count prevents Judy from declaring a
    /// complete lifecycle while a later durable event was already present.
    ///
    /// # Errors
    ///
    /// Returns an unsafe-key, HTTP, or response-projection error.
    pub async fn event_count(&self, deployment_key: &str) -> Result<u64, AdapterError> {
        let key = path_segment(deployment_key)?;
        self.transport.post_void(&format!("/DeploymentEventStore/{key}/Count")).await
    }
}
