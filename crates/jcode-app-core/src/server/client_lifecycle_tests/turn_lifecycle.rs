use super::*;

#[tokio::test]
async fn client_initiated_turn_fans_out_stream_and_terminal_events_to_live_attachments() {
    let _guard = crate::storage::lock_test_env();
    let _runtime = IsolatedRuntimeDir::new();
    let session_id = "session_live_attachment_fanout";

    let provider: Arc<dyn Provider> = Arc::new(FanoutStreamProvider);
    let registry = Registry::new(Arc::clone(&provider)).await;
    let mut session = crate::session::Session::create_with_id(session_id.to_string(), None, None);
    session.model = Some("fanout-stream".to_string());
    let agent = Arc::new(Mutex::new(Agent::new_with_session(
        provider, registry, session, None,
    )));

    let (origin_tx, mut origin_rx) = mpsc::unbounded_channel::<ServerEvent>();
    let (attached_tx, mut attached_rx) = mpsc::unbounded_channel::<ServerEvent>();
    let swarm_members = Arc::new(RwLock::new(HashMap::from([(
        session_id.to_string(),
        SwarmMember {
            session_id: session_id.to_string(),
            event_tx: origin_tx.clone(),
            event_txs: HashMap::from([("origin".to_string(), origin_tx.clone())]),
            working_dir: None,
            swarm_id: None,
            swarm_enabled: false,
            status: "ready".to_string(),
            detail: None,
            task_label: None,
            friendly_name: None,
            report_back_to_session_id: None,
            latest_completion_report: None,
            role: "agent".to_string(),
            joined_at: Instant::now(),
            last_status_change: Instant::now(),
            is_headless: false,
            output_tail: None,
            todo_progress: None,
            todo_items: Vec::new(),
            runtime: crate::protocol::SwarmMemberRuntime::default(),
        },
    )])));
    let swarms_by_id = Arc::new(RwLock::new(HashMap::new()));
    let event_history = Arc::new(RwLock::new(std::collections::VecDeque::new()));
    let event_counter = Arc::new(std::sync::atomic::AtomicU64::new(0));
    let (swarm_event_tx, _) = broadcast::channel(8);
    let (processing_done_tx, mut processing_done_rx) = mpsc::unbounded_channel();
    let mut client_is_processing = false;
    let mut processing_message_id = None;
    let mut processing_session_id = None;
    let mut processing_task = None;

    start_processing_message(
        &SessionAgents::default(),
        None,
        ProcessingMessage {
            inline_html: false,
            jarvis_voice: false,
            id: 479,
            content: "stream to every attachment".to_string(),
            images: Vec::new(),
            system_reminder: None,
            active_skill: None,
            server_failover: false,
        },
        session_id,
        &mut ProcessingState {
            client_is_processing: &mut client_is_processing,
            message_id: &mut processing_message_id,
            session_id: &mut processing_session_id,
            task: &mut processing_task,
        },
        &agent,
        &origin_tx,
        &processing_done_tx,
        Vec::new(),
        &SwarmStatusRefs {
            members: &swarm_members,
            swarms_by_id: &swarms_by_id,
            event_history: &event_history,
            event_counter: &event_counter,
            event_tx: &swarm_event_tx,
        },
    )
    .await;

    loop {
        let event = tokio::time::timeout(Duration::from_secs(2), recv_turn_payload(&mut origin_rx))
            .await
            .expect("origin should receive the initial stream event promptly")
            .expect("origin event channel should remain open");
        if matches!(event, ServerEvent::TextDelta { ref text } if text == "before attach") {
            break;
        }
    }

    crate::server::register_session_event_sender(
        &swarm_members,
        session_id,
        "attached",
        attached_tx,
    )
    .await;

    for rx in [&mut origin_rx, &mut attached_rx] {
        let mut saw_post_attach_delta = false;
        let mut saw_message_end = false;
        let mut saw_done = false;
        while !saw_post_attach_delta || !saw_message_end || !saw_done {
            let event = tokio::time::timeout(Duration::from_secs(2), recv_turn_payload(rx))
                .await
                .expect("attachment should receive streamed event promptly")
                .expect("attachment event channel should remain open");
            saw_post_attach_delta |= matches!(
                event,
                ServerEvent::TextDelta { ref text } if text == "after attach"
            );
            if matches!(event, ServerEvent::MessageEnd { .. }) {
                assert!(!saw_done, "MessageEnd must precede the terminal Done event");
                saw_message_end = true;
            }
            saw_done |= matches!(event, ServerEvent::Done { id: 479 });
        }
    }

    let (done_id, result, _, _, _) =
        tokio::time::timeout(Duration::from_secs(2), processing_done_rx.recv())
            .await
            .expect("processing should complete promptly")
            .expect("processing completion channel should remain open");
    assert_eq!(done_id, 479);
    result.expect("turn should complete successfully");

    if let Some(handle) = processing_task.take() {
        handle.await.expect("processing task join");
    }
}

#[tokio::test]
async fn turn_publication_reserves_runtime_until_aborted_or_finished_queue_drains() {
    let _guard = crate::storage::lock_test_env();
    let _env = IsolatedReloadRecoveryEnv::new();
    let provider: Arc<dyn Provider> = Arc::new(CompleteImmediatelyProvider);
    let registry = Registry::new(Arc::clone(&provider)).await;
    let mut agent = Agent::new(provider, registry);
    let initial_messages = agent.message_count();
    let reserved = agent.claim_server_turn().unwrap();
    let (output, _) = mpsc::unbounded_channel();
    assert!(agent.run_once("forbidden direct turn").await.is_err());
    assert!(agent.run_once_capture("forbidden capture").await.is_err());
    assert!(
        agent
            .run_once_streaming_mpsc("forbidden stream", Vec::new(), None, output)
            .await
            .is_err()
    );
    assert_eq!(
        agent.message_count(),
        initial_messages,
        "rejected entries must not touch transcript"
    );
    drop(reserved);
    for abort in [false, true] {
        let members = Arc::new(RwLock::new(HashMap::new()));
        // Block delivery so the forbidden handoff is deterministic.
        let blocked_delivery = members.write().await;
        let (tx, mut rx) = mpsc::unbounded_channel();
        let lease = agent.claim_server_turn().unwrap();
        let events = super::super::state::TurnEventChannel::new(
            agent.session_id().into(),
            Arc::clone(&members),
            tx,
            &lease,
        );
        let retained_sender = events.sender();
        let (ready_tx, ready_rx) = tokio::sync::oneshot::channel();
        let producer = tokio::spawn(async move {
            events
                .sender()
                .send(ServerEvent::TextDelta {
                    text: "old output".into(),
                })
                .unwrap();
            events.sender().send(ServerEvent::Done { id: 7 }).unwrap();
            ready_tx.send(()).unwrap();
            if abort {
                std::future::pending::<()>().await;
            }
            events.finish().await;
            drop(lease);
        });
        ready_rx.await.unwrap();
        if abort {
            producer.abort();
            assert!(producer.await.unwrap_err().is_cancelled());
        } else {
            // Drop the handle, not the task. Normal finalization must also
            // remain reserved while the publication queue is blocked.
            drop(producer);
        }
        assert!(
            agent.claim_server_turn().is_err(),
            "queue still owns the old turn"
        );
        assert!(rx.try_recv().is_err());
        drop(blocked_delivery);
        assert!(matches!(
            rx.recv().await,
            Some(ServerEvent::TurnStarted { .. })
        ));
        assert!(
            matches!(rx.recv().await, Some(ServerEvent::TurnEvent { event, .. })
            if matches!(&*event, ServerEvent::TextDelta { text } if text == "old output"))
        );
        assert!(
            matches!(rx.recv().await, Some(ServerEvent::TurnEvent { event, .. })
            if matches!(*event, ServerEvent::Done { id: 7 }))
        );
        let next = tokio::time::timeout(Duration::from_secs(2), async {
            loop {
                if let Ok(lease) = agent.claim_server_turn() {
                    break lease;
                }
                tokio::task::yield_now().await;
            }
        })
        .await
        .expect("drained queue releases the runtime");
        assert!(
            retained_sender.send(ServerEvent::Done { id: 7 }).is_err(),
            "late producer clones cannot inject terminals into the new turn"
        );
        assert!(rx.try_recv().is_err());
        drop(next);
    }
}

#[tokio::test]
async fn terminal_done_then_immediate_message_reconciles_finished_turn() {
    let _guard = crate::storage::lock_test_env();
    let _env = IsolatedReloadRecoveryEnv::new();
    let session_id = "session_terminal_then_message";
    let provider: Arc<dyn Provider> = Arc::new(CompleteImmediatelyProvider);
    let registry = Registry::new(Arc::clone(&provider)).await;
    let mut session = crate::session::Session::create_with_id(session_id.into(), None, None);
    session.model = Some("complete-immediately".into());
    let agent = Arc::new(Mutex::new(Agent::new_with_session(
        provider, registry, session, None,
    )));
    let (event_tx, mut event_rx) = mpsc::unbounded_channel();
    let (done_tx, mut done_rx) = mpsc::unbounded_channel();
    let (request_tx, mut request_rx) = mpsc::unbounded_channel();
    let connections = Arc::new(RwLock::new(HashMap::new()));
    let members = Arc::new(RwLock::new(HashMap::new()));
    let swarms = Arc::new(RwLock::new(HashMap::new()));
    let history = Arc::new(RwLock::new(std::collections::VecDeque::new()));
    let counter = Arc::new(std::sync::atomic::AtomicU64::new(0));
    let (swarm_tx, _) = broadcast::channel(8);
    let swarm = SwarmStatusRefs {
        members: &members,
        swarms_by_id: &swarms,
        event_history: &history,
        event_counter: &counter,
        event_tx: &swarm_tx,
    };
    let mut processing = false;
    let mut message_id = None;
    let mut processing_session = None;
    let mut task = None;
    let mut state = ProcessingState {
        client_is_processing: &mut processing,
        message_id: &mut message_id,
        session_id: &mut processing_session,
        task: &mut task,
    };

    // Another connection has accepted a turn but has not spawned its provider
    // task yet. Connection-local flags are idle and the Agent mutex is free.
    // Only the runtime reservation can reject this competing acceptance.
    let sessions = SessionAgents::default();
    sessions
        .register_new(session_id.into(), agent.clone())
        .await
        .unwrap();
    let initial_messages = agent.lock().await.message_count();
    let other_connection = agent.lock().await.claim_server_turn().unwrap();
    start_processing_message(
        &sessions,
        None,
        ProcessingMessage {
            inline_html: false,
            jarvis_voice: false,
            id: 1,
            content: "must not enter transcript".into(),
            images: Vec::new(),
            system_reminder: None,
            active_skill: None,
            server_failover: false,
        },
        session_id,
        &mut state,
        &agent,
        &event_tx,
        &done_tx,
        Vec::new(),
        &swarm,
    )
    .await;
    assert!(matches!(event_rx.recv().await.unwrap(),
        ServerEvent::Error { id: 1, message, .. } if message == "Already processing a message"));
    assert!(!*state.client_is_processing);
    assert!(state.task.is_none());
    assert!(done_rx.try_recv().is_err());
    assert_eq!(agent.lock().await.message_count(), initial_messages);
    drop(other_connection);

    for (id, content) in [(1, "first turn"), (2, "acceptance back on laptop")] {
        request_tx
            .send(ProcessingMessage {
                inline_html: false,
                jarvis_voice: false,
                id,
                content: content.into(),
                images: Vec::new(),
                system_reminder: None,
                active_skill: None,
                server_failover: false,
            })
            .unwrap();
        // Force the real actor's worst-case ordering: after Done, both input
        // and completion are ready, but biased select chooses input first.
        let message = tokio::select! {
            biased;
            message = request_rx.recv() => message.unwrap(),
            _ = done_rx.recv() => panic!("input must win the biased select"),
        };
        if id == 2 {
            assert!(
                *state.client_is_processing,
                "old local state is still busy after Done"
            );
            assert_eq!(*state.message_id, Some(1));
        }
        reconcile_processing_completions(
            None,
            &mut done_rx,
            &mut state,
            "connection",
            &connections,
            &swarm,
        )
        .await;
        assert!(!*state.client_is_processing);
        assert!(state.message_id.is_none());
        assert!(state.session_id.is_none());
        assert!(state.task.is_none());
        start_processing_message(
            &sessions,
            None,
            message,
            session_id,
            &mut state,
            &agent,
            &event_tx,
            &done_tx,
            Vec::new(),
            &swarm,
        )
        .await;
        assert!(*state.client_is_processing);
        assert_eq!(*state.message_id, Some(id));

        if id == 2 {
            // Delayed duplicates, including errors, must not clear the new
            // turn's handle or session and must not emit duplicate terminals.
            let stale_owner = tokio::spawn(async {}).id();
            done_tx.send((2, Ok(()), None, stale_owner, None)).unwrap();
            done_tx
                .send((
                    2,
                    Err(anyhow::anyhow!("late error")),
                    None,
                    stale_owner,
                    None,
                ))
                .unwrap();
            reconcile_processing_completions(
                None,
                &mut done_rx,
                &mut state,
                "connection",
                &connections,
                &swarm,
            )
            .await;
            assert!(*state.client_is_processing);
            assert_eq!(*state.message_id, Some(2));
            assert_eq!(state.session_id.as_deref(), Some(session_id));
            assert!(state.task.is_some());
        }
        tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                match recv_turn_payload(&mut event_rx).await.unwrap() {
                    ServerEvent::Done { id: done_id } => {
                        assert_eq!(done_id, id, "no duplicate terminal from the previous turn");
                        break;
                    }
                    ServerEvent::Error { message, .. } => {
                        panic!("new turn was rejected: {message}")
                    }
                    _ => {}
                }
            }
        })
        .await
        .expect("each prompt must reach the provider and complete");
        // Deliberately do not poll completion here. The next Message must
        // reconcile it, rather than becoming a lost interleave.
    }
    reconcile_processing_completions(
        None,
        &mut done_rx,
        &mut state,
        "connection",
        &connections,
        &swarm,
    )
    .await;
    assert!(!*state.client_is_processing);
    assert!(
        sessions
            .last_turn_failure(session_id, &*agent.lock().await)
            .is_none()
    );
    let persisted = crate::session::Session::load(session_id).unwrap();
    for expected in ["first turn", "acceptance back on laptop"] {
        assert!(
            persisted.messages.iter().any(|message| {
                message.content.iter().any(
                    |block| matches!(block, ContentBlock::Text { text, .. } if text == expected),
                )
            }),
            "prompt must be persisted as a real model turn: {expected}"
        );
    }
}

#[tokio::test]
async fn terminal_reconciliation_waits_for_terminal_enqueue_for_done_and_error() {
    let _guard = crate::storage::lock_test_env();
    let _env = IsolatedReloadRecoveryEnv::new();
    for failed in [false, true] {
        let (done_tx, mut done_rx) = mpsc::unbounded_channel();
        let (event_tx, mut event_rx) = mpsc::unbounded_channel();
        let (release_tx, release_rx) = tokio::sync::oneshot::channel();
        let mut task = Some(tokio::spawn(async move {
            let result = if failed {
                Err(anyhow::anyhow!("terminal test error"))
            } else {
                Ok(())
            };
            done_tx
                .send((7, result, None, tokio::task::id(), None))
                .unwrap();
            // Deterministically simulate preemption between the two sends.
            release_rx.await.unwrap();
            let terminal = if failed {
                ServerEvent::Error {
                    id: 7,
                    message: "terminal test error".into(),
                    retry_after_secs: Some(3),
                }
            } else {
                ServerEvent::Done { id: 7 }
            };
            event_tx.send(terminal).unwrap();
        }));
        let completion = done_rx.recv().await.unwrap();
        let mut processing = true;
        let mut message_id = Some(7);
        let mut session_id = Some("session_terminal_enqueue_gap".to_string());
        let mut state = ProcessingState {
            client_is_processing: &mut processing,
            message_id: &mut message_id,
            session_id: &mut session_id,
            task: &mut task,
        };
        let (disconnect_tx, _) = mpsc::unbounded_channel();
        let connections = Arc::new(RwLock::new(HashMap::from([(
            "connection".into(),
            ClientConnectionInfo {
                client_id: "connection".into(),
                session_id: "session_terminal_enqueue_gap".into(),
                client_instance_id: None,
                debug_client_id: None,
                connected_at: Instant::now(),
                last_seen: Instant::now(),
                is_processing: true,
                current_tool_name: Some("old tool".into()),
                terminal_env: Vec::new(),
                disconnect_tx,
            },
        )])));
        let members = Arc::new(RwLock::new(HashMap::new()));
        let swarms = Arc::new(RwLock::new(HashMap::new()));
        let history = Arc::new(RwLock::new(std::collections::VecDeque::new()));
        let counter = Arc::new(std::sync::atomic::AtomicU64::new(0));
        let (swarm_tx, _) = broadcast::channel(8);
        let swarm = SwarmStatusRefs {
            members: &members,
            swarms_by_id: &swarms,
            event_history: &history,
            event_counter: &counter,
            event_tx: &swarm_tx,
        };
        {
            let reconcile = reconcile_processing_completions(
                Some(completion),
                &mut done_rx,
                &mut state,
                "connection",
                &connections,
                &swarm,
            );
            tokio::pin!(reconcile);
            assert!(
                futures::poll!(&mut reconcile).is_pending(),
                "must not retire before terminal enqueue"
            );
            assert!(event_rx.try_recv().is_err());
            release_tx.send(()).unwrap();
            reconcile.await;
        }
        assert!(!*state.client_is_processing);
        assert!(state.message_id.is_none());
        assert!(state.session_id.is_none());
        assert!(state.task.is_none());
        let connections = connections.read().await;
        assert!(!connections["connection"].is_processing);
        assert!(connections["connection"].current_tool_name.is_none());
        let terminal = event_rx
            .try_recv()
            .expect("terminal is queued before new turn can start");
        if failed {
            assert!(matches!(
                terminal,
                ServerEvent::Error {
                    id: 7,
                    retry_after_secs: Some(3),
                    ..
                }
            ));
        } else {
            assert!(matches!(terminal, ServerEvent::Done { id: 7 }));
        }
        assert!(event_rx.try_recv().is_err(), "one terminal event only");
    }
}
