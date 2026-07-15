//! Bounded, externally capturable summary of Praxis's public authority.
//!
//! This is not cryptographic authenticity: Praxis supplies the HTTP records.
//! The heads make ordering or content mutation visible after capture, while
//! retained typed values let the terminal proof preserve reviewable evidence.

use judy_praxis::{
    DeleteDeploymentResponse, DeploymentDetail, PraxisEvent, ReconcileResult, ResourceStatus,
};
use serde::{Deserialize, Serialize};

const MAX_EVENTS: usize = 4_096;
const EVENT_DOMAIN: &[u8] = b"judy-alpha1-praxis-event-chain-v1\0";
const TERMINAL_DOMAIN: &[u8] = b"judy-alpha1-praxis-terminal-summary-v1\0";

/// Captured public events and the terminal observations that close this run.
#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct PraxisAuthoritySummary {
    pub(super) events: Vec<PraxisEvent>,
    pub(super) event_head: String,
    pub(super) terminal_count: u64,
    pub(super) terminal: PraxisTerminalFacts,
    pub(super) terminal_head: String,
}

/// Exact public lifecycle values bound by the terminal head.
#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct PraxisTerminalFacts {
    pub(super) ready_deployment: DeploymentDetail,
    pub(super) ready_resource: ResourceStatus,
    pub(super) reconcile: ReconcileResult,
    pub(super) delete_acknowledgement: DeleteDeploymentResponse,
    pub(super) deleted_deployment: DeploymentDetail,
}

/// Mutable bounded collector used only during one live lifecycle.
#[derive(Debug, Default)]
pub(super) struct PraxisEventCollector {
    events: Vec<PraxisEvent>,
}

impl PraxisEventCollector {
    pub(super) fn append(&mut self, page: &[PraxisEvent]) -> Result<(), String> {
        if self.events.len().saturating_add(page.len()) > MAX_EVENTS {
            return Err(format!(
                "Praxis event capture exceeded the {MAX_EVENTS}-event Alpha bound"
            ));
        }
        self.events.extend_from_slice(page);
        Ok(())
    }

    pub(super) fn finish(
        self,
        terminal_count: u64,
        terminal: PraxisTerminalFacts,
    ) -> Result<PraxisAuthoritySummary, String> {
        if usize::try_from(terminal_count).ok() != Some(self.events.len()) {
            return Err(
                "Praxis Count did not equal the retained contiguous event prefix".to_owned()
            );
        }
        let event_head = event_head(&self.events)?;
        let terminal_head = terminal_head(&event_head, terminal_count, &terminal)?;
        Ok(PraxisAuthoritySummary {
            events: self.events,
            event_head,
            terminal_count,
            terminal,
            terminal_head,
        })
    }
}

impl PraxisAuthoritySummary {
    /// Recompute sequence, event content, Count horizon, and terminal facts.
    pub(super) fn validate(&self) -> Result<(), String> {
        for (index, event) in self.events.iter().enumerate() {
            let expected = u64::try_from(index)
                .ok()
                .and_then(|value| value.checked_add(1))
                .ok_or("Praxis event sequence overflowed")?;
            if event.sequence != expected {
                return Err(
                    "retained Praxis events are not one contiguous authority prefix".to_owned()
                );
            }
        }
        if usize::try_from(self.terminal_count).ok() != Some(self.events.len())
            || event_head(&self.events)? != self.event_head
            || terminal_head(&self.event_head, self.terminal_count, &self.terminal)?
                != self.terminal_head
        {
            return Err("Praxis authority head differs from retained public facts".to_owned());
        }
        Ok(())
    }
}

fn event_head(events: &[PraxisEvent]) -> Result<String, String> {
    let mut head = blake3::hash(EVENT_DOMAIN);
    for event in events {
        let canonical = serde_json::to_vec(&event.event)
            .map_err(|error| format!("could not encode captured Praxis event: {error}"))?;
        let mut hasher = blake3::Hasher::new();
        hasher.update(EVENT_DOMAIN);
        hasher.update(head.as_bytes());
        hasher.update(blake3::hash(event.sequence.to_string().as_bytes()).as_bytes());
        hasher.update(blake3::hash(&canonical).as_bytes());
        head = hasher.finalize();
    }
    Ok(head.to_hex().to_string())
}

fn terminal_head(
    event_head: &str,
    count: u64,
    facts: &PraxisTerminalFacts,
) -> Result<String, String> {
    let facts = serde_json::to_vec(facts)
        .map_err(|error| format!("could not encode Praxis terminal facts: {error}"))?;
    let mut hasher = blake3::Hasher::new();
    hasher.update(TERMINAL_DOMAIN);
    hasher.update(blake3::hash(event_head.as_bytes()).as_bytes());
    hasher.update(blake3::hash(count.to_string().as_bytes()).as_bytes());
    hasher.update(blake3::hash(&facts).as_bytes());
    Ok(hasher.finalize().to_hex().to_string())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn events() -> Vec<PraxisEvent> {
        vec![
            PraxisEvent { sequence: 1, event: json!({"type":"started","data":{"a":1}}) },
            PraxisEvent { sequence: 2, event: json!({"type":"ready","data":{"b":2}}) },
        ]
    }

    fn terminal(status: &str) -> PraxisTerminalFacts {
        let detail = DeploymentDetail {
            key: "alpha".to_owned(),
            status: "Complete".to_owned(),
            workspace: String::new(),
            template_path: "inline://template.cue".to_owned(),
            resources: Vec::new(),
            error: String::new(),
            error_code: String::new(),
            resource_errors: std::collections::BTreeMap::new(),
            created_at: "2026-01-01T00:00:00Z".to_owned(),
            updated_at: "2026-01-01T00:00:01Z".to_owned(),
        };
        PraxisTerminalFacts {
            ready_deployment: detail.clone(),
            ready_resource: ResourceStatus {
                status: "Ready".to_owned(),
                mode: "Managed".to_owned(),
                generation: 1,
                error: String::new(),
            },
            reconcile: ReconcileResult {
                drift: false,
                correcting: false,
                error: String::new(),
                conditions: Vec::new(),
            },
            delete_acknowledgement: DeleteDeploymentResponse {
                deployment_key: "alpha".to_owned(),
                status: "Deleting".to_owned(),
            },
            deleted_deployment: DeploymentDetail { status: status.to_owned(), ..detail },
        }
    }

    #[test]
    fn ordering_content_or_terminal_mutation_is_detected() {
        let mut collector = PraxisEventCollector::default();
        collector.append(&events()).expect("events should append");
        let summary = collector.finish(2, terminal("Deleted")).expect("summary should close");
        assert!(summary.validate().is_ok());

        let mut reordered = summary.clone();
        reordered.events.swap(0, 1);
        assert!(reordered.validate().is_err());
        let mut changed = summary.clone();
        changed.events[1].event["data"]["b"] = json!(3);
        assert!(changed.validate().is_err());
        let mut terminal_changed = summary;
        terminal_changed.terminal.deleted_deployment.status = "Failed".to_owned();
        assert!(terminal_changed.validate().is_err());
    }

    #[test]
    fn count_mismatch_cannot_close() {
        let mut collector = PraxisEventCollector::default();
        collector.append(&events()).expect("events should append");
        assert!(collector.finish(3, terminal("Deleted")).is_err());
    }
}
