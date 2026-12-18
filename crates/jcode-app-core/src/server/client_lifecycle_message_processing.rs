use super::{Agent, ServerEvent};
use anyhow::Result;
#[cfg(test)]
use std::sync::Arc;
#[cfg(test)]
use tokio::sync::Mutex;
use tokio::sync::mpsc;

/// Process a message and stream events (mpsc channel - per-client).
#[cfg(test)]
pub(in crate::server) async fn process_message_streaming_mpsc(
    agent: Arc<Mutex<Agent>>,
    content: &str,
    images: Vec<(String, String)>,
    system_reminder: Option<String>,
    event_tx: mpsc::UnboundedSender<ServerEvent>,
) -> Result<()> {
    let mut agent = agent.lock().await;
    let lease = agent.claim_server_turn()?;
    process_reserved_message_streaming_mpsc(
        &mut agent,
        &lease,
        content,
        images,
        system_reminder,
        event_tx,
    )
    .await
}

/// Execute only with this runtime's non-cloneable turn reservation.
pub(in crate::server) async fn process_reserved_message_streaming_mpsc(
    agent: &mut Agent,
    lease: &crate::agent::TurnLease,
    content: &str,
    images: Vec<(String, String)>,
    system_reminder: Option<String>,
    event_tx: mpsc::UnboundedSender<ServerEvent>,
) -> Result<()> {
    process_reserved_message_with_role(
        agent,
        lease,
        content,
        images,
        system_reminder,
        event_tx,
        None,
    )
    .await
}

pub(in crate::server) async fn process_reserved_message_with_role(
    agent: &mut Agent,
    lease: &crate::agent::TurnLease,
    content: &str,
    images: Vec<(String, String)>,
    system_reminder: Option<String>,
    event_tx: mpsc::UnboundedSender<ServerEvent>,
    display_role: Option<crate::session::StoredDisplayRole>,
) -> Result<()> {
    agent.validate_server_turn(lease)?;
    let session_id = agent.session_id().to_string();
    let result = agent
        .run_reserved_streaming_mpsc(
            lease,
            content,
            images,
            system_reminder,
            event_tx,
            display_role,
        )
        .await;
    if result.is_ok() {
        crate::runtime_memory_log::emit_event(
            crate::runtime_memory_log::RuntimeMemoryLogEvent::new(
                "turn_completed",
                "message_turn_finished",
            )
            .with_session_id(session_id)
            .force_attribution(),
        );
        crate::process_memory::release_retained_heap_debounced(
            "server_turn_completed",
            std::time::Duration::from_secs(30),
        );
    }
    result
}
