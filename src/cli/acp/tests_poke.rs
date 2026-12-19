use super::super::poke::exchange_poke_control;
use super::*;

#[test]
fn poke_slash_command_parses_with_optional_argument() {
    assert_eq!(
        parse_acp_slash_command("/poke").unwrap().unwrap(),
        AcpSlashCommand::Poke(None)
    );
    assert_eq!(
        parse_acp_slash_command("/poke on").unwrap().unwrap(),
        AcpSlashCommand::Poke(Some("on".to_string()))
    );
    assert!(parse_acp_slash_command("/pokefoo").is_none());
    assert!(parse_acp_slash_command("poke").is_none());
    assert!(parse_acp_slash_command(" /poke").is_none());
}

#[tokio::test]
async fn exchange_poke_control_returns_matching_result() {
    let (client, peer) = tokio::net::UnixStream::pair().unwrap();
    let (reader, writer) = client.into_split();
    let session = DaemonSession::new("session".into(), reader, writer, 1);
    let (peer_reader, mut peer_writer) = peer.into_split();
    tokio::spawn(async move {
        let mut reader = BufReader::new(peer_reader);
        let mut line = String::new();
        reader.read_line(&mut line).await.unwrap();
        let event = ServerEvent::RuntimeCommandResult {
            id: 1,
            command: "poke".into(),
            data: json!({"started": false}),
            message: "poke is off".into(),
        };
        let mut json = serde_json::to_string(&event).unwrap();
        json.push('\n');
        peer_writer.write_all(json.as_bytes()).await.unwrap();
    });
    let (id, data, message) = tokio::time::timeout(
        std::time::Duration::from_secs(1),
        exchange_poke_control(&session, Some("off".into())),
    )
    .await
    .expect("result must arrive")
    .unwrap();
    assert_eq!(id, 1);
    assert_eq!(data, json!({"started": false}));
    assert_eq!(message, "poke is off");
}

#[cfg(unix)]
#[tokio::test]
async fn exchange_poke_control_bails_on_error() {
    let (client, peer) = tokio::net::UnixStream::pair().unwrap();
    let (reader, writer) = client.into_split();
    let session = DaemonSession::new("session".into(), reader, writer, 1);
    let (peer_reader, mut peer_writer) = peer.into_split();
    tokio::spawn(async move {
        let mut reader = BufReader::new(peer_reader);
        let mut line = String::new();
        reader.read_line(&mut line).await.unwrap();
        let event = ServerEvent::Error {
            id: 1,
            message: "loop not running".into(),
            retry_after_secs: None,
        };
        let mut json = serde_json::to_string(&event).unwrap();
        json.push('\n');
        peer_writer.write_all(json.as_bytes()).await.unwrap();
    });
    let result = tokio::time::timeout(
        std::time::Duration::from_secs(1),
        exchange_poke_control(&session, Some("status".into())),
    )
    .await
    .expect("error must arrive");
    assert!(result.is_err());
    assert!(format!("{:#}", result.unwrap_err()).contains("loop not running"));
}

#[cfg(unix)]
#[tokio::test]
async fn drain_queued_poke_commands_replays_in_fifo_order() {
    let (client, peer) = tokio::net::UnixStream::pair().unwrap();
    let (reader, writer) = client.into_split();
    let session = Arc::new(DaemonSession::new("session".into(), reader, writer, 1));
    let (peer_reader, mut peer_writer) = peer.into_split();
    let seen = Arc::new(std::sync::Mutex::new(Vec::<Vec<String>>::new()));
    let seen_writer = Arc::clone(&seen);
    tokio::spawn(async move {
        let mut reader = BufReader::new(peer_reader);
        for id in [1u64, 2u64] {
            let mut line = String::new();
            reader.read_line(&mut line).await.unwrap();
            let request: Request = serde_json::from_str(&line).unwrap();
            let Request::RuntimeCommand { args, .. } = request else {
                panic!("expected poke runtime command");
            };
            seen_writer.lock().unwrap().push(args);
            let event = ServerEvent::RuntimeCommandResult {
                id,
                command: "poke".into(),
                data: json!({"started": false}),
                message: "ok".into(),
            };
            let mut json = serde_json::to_string(&event).unwrap();
            json.push('\n');
            peer_writer.write_all(json.as_bytes()).await.unwrap();
        }
    });
    let runtime = AcpRuntime::new(AcpProfile::Standard, ProviderChoice::Claude, None, None);
    session
        .queued_poke_commands
        .lock()
        .await
        .push_back((json!(1), Some("off".into())));
    session
        .queued_poke_commands
        .lock()
        .await
        .push_back((json!(2), Some("on".into())));
    // Simulate the turn's cleanup releasing ownership before the drain.
    session.prompt_running.store(false, Ordering::SeqCst);

    tokio::time::timeout(std::time::Duration::from_secs(1), async {
        Box::pin(runtime.drain_queued_poke_commands(&session)).await
    })
    .await
    .expect("drain must finish")
    .unwrap();

    let seen = seen.lock().unwrap();
    assert_eq!(
        *seen,
        vec![vec!["off".to_string()], vec!["on".to_string()]],
        "queued poke controls must replay in arrival order"
    );
    assert!(session.queued_poke_commands.lock().await.is_empty());
    assert!(!session.prompt_running.load(Ordering::SeqCst));
}

#[cfg(unix)]
#[tokio::test]
async fn drain_queued_poke_commands_does_not_steal_ownership() {
    let (client, _peer) = tokio::net::UnixStream::pair().unwrap();
    let (reader, writer) = client.into_split();
    let session = Arc::new(DaemonSession::new("session".into(), reader, writer, 1));
    let runtime = AcpRuntime::new(AcpProfile::Standard, ProviderChoice::Claude, None, None);

    session.prompt_running.store(true, Ordering::SeqCst);
    session
        .queued_poke_commands
        .lock()
        .await
        .push_back((json!(7), Some("status".into())));

    tokio::time::timeout(std::time::Duration::from_secs(1), async {
        Box::pin(runtime.drain_queued_poke_commands(&session)).await
    })
    .await
    .expect("drain must finish")
    .unwrap();

    let queue = session.queued_poke_commands.lock().await;
    assert_eq!(queue.front(), Some(&(json!(7), Some("status".into()))));
    assert!(session.prompt_running.load(Ordering::SeqCst));
}

#[cfg(unix)]
#[tokio::test]
async fn drain_queued_poke_commands_leaves_foreign_claims_alone() {
    let (client, _peer) = tokio::net::UnixStream::pair().unwrap();
    let (reader, writer) = client.into_split();
    let session = Arc::new(DaemonSession::new("session".into(), reader, writer, 1));
    let runtime = AcpRuntime::new(AcpProfile::Standard, ProviderChoice::Claude, None, None);

    // A foreign prompt claimed the reader after this turn released it.
    session.prompt_running.store(true, Ordering::SeqCst);
    tokio::time::timeout(std::time::Duration::from_secs(1), async {
        Box::pin(runtime.drain_queued_poke_commands(&session)).await
    })
    .await
    .expect("drain must finish")
    .unwrap();
    // The drain saw an empty queue; it must not release the other prompt's claim.
    assert!(session.prompt_running.load(Ordering::SeqCst));
}

#[cfg(unix)]
#[tokio::test]
async fn enqueue_poke_control_coalesces_duplicate_args() {
    let (client, _peer) = tokio::net::UnixStream::pair().unwrap();
    let (reader, writer) = client.into_split();
    let session = Arc::new(DaemonSession::new("session".into(), reader, writer, 1));
    let (sink, output) = tokio::io::duplex(1 << 16);
    let mut output = BufReader::new(output);
    let mut runtime = AcpRuntime::new(AcpProfile::Standard, ProviderChoice::Claude, None, None);
    runtime.stdout = Arc::new(Mutex::new(Box::new(sink)));
    session.prompt_running.store(true, Ordering::SeqCst);

    assert!(
        runtime
            .enqueue_poke_control(&session, json!(1), Some("on".into()))
            .await
            .unwrap()
    );
    assert!(
        runtime
            .enqueue_poke_control(&session, json!(2), Some("on".into()))
            .await
            .unwrap()
    );

    let queue = session.queued_poke_commands.lock().await;
    assert_eq!(
        queue.len(),
        1,
        "duplicate poke args must coalesce to one entry"
    );
    assert_eq!(
        queue[0],
        (json!(2), Some("on".into())),
        "newest rpc id wins"
    );
    drop(queue);

    // The superseded request must get an immediate error response.
    let mut line = String::new();
    tokio::time::timeout(std::time::Duration::from_secs(1), async {
        use tokio::io::AsyncBufReadExt;
        output.read_line(&mut line).await.unwrap();
    })
    .await
    .expect("superseded poke must get a response");
    let response: serde_json::Value = serde_json::from_str(&line).unwrap();
    assert_eq!(response["id"], json!(1));
    assert!(response.get("error").is_some());
}

#[cfg(unix)]
#[tokio::test]
async fn enqueue_poke_control_caps_queue_size() {
    let (client, _peer) = tokio::net::UnixStream::pair().unwrap();
    let (reader, writer) = client.into_split();
    let session = Arc::new(DaemonSession::new("session".into(), reader, writer, 1));
    let (sink, output) = tokio::io::duplex(1 << 16);
    let mut output = BufReader::new(output);
    let mut runtime = AcpRuntime::new(AcpProfile::Standard, ProviderChoice::Claude, None, None);
    runtime.stdout = Arc::new(Mutex::new(Box::new(sink)));
    session.prompt_running.store(true, Ordering::SeqCst);

    for id in 1..=(POKE_QUEUE_CAP as u64 + 2) {
        let arg = Some(format!("arg{id}"));
        assert!(
            runtime
                .enqueue_poke_control(&session, json!(id), arg)
                .await
                .unwrap()
        );
    }

    let queue = session.queued_poke_commands.lock().await;
    assert_eq!(
        queue.len(),
        POKE_QUEUE_CAP,
        "queue must be capped instead of growing per poke"
    );
    assert_eq!(queue.front().unwrap().0, json!(1));
    drop(queue);

    // Overflow requests must get an immediate error response.
    let mut lines = String::new();
    tokio::time::timeout(std::time::Duration::from_secs(1), async {
        use tokio::io::AsyncBufReadExt;
        for _ in 0..2 {
            let mut line = String::new();
            output.read_line(&mut line).await.unwrap();
            lines.push_str(&line);
        }
    })
    .await
    .expect("overflowed pokes must get responses");
    for id in [POKE_QUEUE_CAP as u64 + 1, POKE_QUEUE_CAP as u64 + 2] {
        let found = lines
            .lines()
            .map(|line| serde_json::from_str::<serde_json::Value>(line).unwrap())
            .any(|response| response["id"] == json!(id) && response.get("error").is_some());
        assert!(found, "overflow poke {id} must get an error response");
    }
}

#[cfg(unix)]
mod poke_reconnect {
    use super::*;
    use std::future::Future;
    use tokio::net::UnixListener;
    use tokio::net::unix::{OwnedReadHalf, OwnedWriteHalf};

    const SESSION: &str = "session_poke_reconnect";

    struct FakeConn {
        reader: BufReader<OwnedReadHalf>,
        writer: OwnedWriteHalf,
        requests: Option<Arc<std::sync::Mutex<Vec<Request>>>>,
    }

    impl FakeConn {
        async fn accept(
            listener: &UnixListener,
            requests: Arc<std::sync::Mutex<Vec<Request>>>,
        ) -> Self {
            let (stream, _) = listener.accept().await.unwrap();
            let (reader, writer) = stream.into_split();
            Self {
                reader: BufReader::new(reader),
                writer,
                requests: Some(requests),
            }
        }

        /// Wrap an already-connected daemon end without a request recorder.
        fn from_stream(stream: tokio::net::UnixStream) -> Self {
            let (reader, writer) = stream.into_split();
            Self {
                reader: BufReader::new(reader),
                writer,
                requests: None,
            }
        }

        async fn read(&mut self) -> Request {
            let mut line = String::new();
            self.reader.read_line(&mut line).await.unwrap();
            let request: Request = serde_json::from_str(&line).unwrap();
            if let Some(requests) = &self.requests {
                requests.lock().unwrap().push(request.clone());
            }
            request
        }

        async fn write(&mut self, event: Value) {
            self.writer
                .write_all(format!("{event}\n").as_bytes())
                .await
                .unwrap();
        }

        /// Answer the subscription a reattaching ACP session sends, then
        /// hand back the connection for scripted exchanges.
        async fn accept_reattach(
            listener: &UnixListener,
            requests: Arc<std::sync::Mutex<Vec<Request>>>,
        ) -> Self {
            let mut conn = Self::accept(listener, requests).await;
            let Request::Subscribe {
                id,
                target_session_id,
                ..
            } = conn.read().await
            else {
                panic!("expected a reattach subscription");
            };
            assert_eq!(target_session_id.as_deref(), Some(SESSION));
            conn.write(json!({
                "type": "history", "id": id, "session_id": SESSION,
                "messages": [], "provider_model": "reattached-model",
            }))
            .await;
            conn.write(json!({"type": "done", "id": id})).await;
            conn
        }

        /// Serve one poke runtime command with `data`/`message`.
        async fn serve_poke(&mut self, data: Value, message: &str) {
            let Request::RuntimeCommand { id, .. } = self.read().await else {
                panic!("expected a poke runtime command");
            };
            self.write(json!({
                "type": "runtime_command_result", "id": id,
                "command": "poke", "data": data, "message": message,
            }))
            .await;
        }

        /// Consume the `Cancel` request `session/cancel` writes to the daemon
        /// while the exchange owns the reader.
        async fn serve_cancel_ack(&mut self) {
            let Request::Cancel { .. } = self.read().await else {
                panic!("expected the cancel request");
            };
        }
    }

    struct Harness {
        runtime: AcpRuntime,
        listener: UnixListener,
        output: BufReader<tokio::io::DuplexStream>,
        _dir: tempfile::TempDir,
    }

    impl Harness {
        fn new() -> Self {
            let dir = tempfile::tempdir().unwrap();
            let socket = dir.path().join("daemon.sock");
            let listener = UnixListener::bind(&socket).unwrap();
            let (sink, output) = tokio::io::duplex(1 << 16);
            let mut runtime =
                AcpRuntime::new(AcpProfile::Standard, ProviderChoice::Claude, None, None);
            runtime.socket_override = Some(socket);
            runtime.stdout = Arc::new(Mutex::new(Box::new(sink)));
            Self {
                runtime,
                listener,
                output: BufReader::new(output),
                _dir: dir,
            }
        }

        /// A registered ACP session plus the daemon end of its connection,
        /// already wrapped as a FakeConn.
        async fn session(&self) -> (Arc<DaemonSession>, FakeConn) {
            let (connected, conn) = tokio::join!(
                self.runtime.connect_daemon(),
                listener_accept(&self.listener),
            );
            let (reader, writer) = connected.unwrap();
            let session = Arc::new(
                DaemonSession::new(SESSION.to_string(), reader, writer, 2)
                    .with_working_dir(PathBuf::from("/acp-test")),
            );
            self.runtime
                .sessions
                .lock()
                .await
                .insert(SESSION.into(), Arc::clone(&session));
            let conn = FakeConn::from_stream(conn);
            (session, conn)
        }

        /// Run `/poke <arg>` as if dispatched from run_prompt, with the
        /// prompt-ownership claim handle_session_prompt takes.
        async fn poke(
            &self,
            session: &Arc<DaemonSession>,
            rpc_id: u64,
            arg: Option<&str>,
        ) -> Result<()> {
            session.prompt_running.store(true, Ordering::SeqCst);
            self.runtime
                .run_poke_command(json!(rpc_id), Arc::clone(session), arg.map(str::to_string))
                .await
        }

        async fn next_output(&mut self) -> Value {
            let mut line = String::new();
            self.output.read_line(&mut line).await.unwrap();
            serde_json::from_str(&line).unwrap()
        }
    }

    async fn listener_accept(listener: &UnixListener) -> tokio::net::UnixStream {
        listener.accept().await.unwrap().0
    }

    async fn timed<T>(future: impl Future<Output = T>) -> T {
        tokio::time::timeout(std::time::Duration::from_secs(10), future)
            .await
            .expect("poke reconnect test timed out")
    }

    async fn expect_reattach_update(output: &mut BufReader<tokio::io::DuplexStream>) {
        let mut line = String::new();
        timed(async {
            use tokio::io::AsyncBufReadExt;
            output.read_line(&mut line).await.unwrap();
        })
        .await;
        let update: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(
            update["params"]["update"]["sessionUpdate"], "config_option_update",
            "expected the reattach's config option update first, got: {update}"
        );
    }

    #[tokio::test]
    async fn poke_status_on_dead_idle_socket_reattaches_and_retries() {
        let mut harness = Harness::new();
        let (session, first) = harness.session().await;
        // The daemon restarts while the session is idle: its socket end closes.
        drop(first);

        let requests = Arc::new(std::sync::Mutex::new(Vec::new()));
        let daemon = async {
            let mut conn =
                FakeConn::accept_reattach(&harness.listener, Arc::clone(&requests)).await;
            conn.serve_poke(json!({"started": false}), "poke is on, no turn in flight")
                .await;
            conn
        };
        let (result, _conn) =
            timed(async { tokio::join!(harness.poke(&session, 7, Some("status")), daemon) }).await;
        result.expect("/poke status after a daemon restart must reattach and succeed");

        expect_reattach_update(&mut harness.output).await;
        let notification = timed(harness.next_output()).await;
        assert_eq!(notification["method"], "session/update");
        assert_eq!(
            notification["params"]["update"]["content"]["text"],
            "poke is on, no turn in flight"
        );
        let response = timed(harness.next_output()).await;
        assert_eq!(response["id"], 7);
        assert_eq!(response["result"]["stopReason"], "end_turn");
        assert!(!session.prompt_running.load(Ordering::SeqCst));

        // The retried control ran on the reattached connection: subscribe
        // plus exactly one poke runtime command.
        let requests = requests.lock().unwrap();
        assert_eq!(
            requests.len(),
            2,
            "requests seen by the daemon: {requests:?}"
        );
        assert!(matches!(requests[0], Request::Subscribe { .. }));
        assert!(matches!(requests[1], Request::RuntimeCommand { .. }));
    }

    /// A bare `/poke` can start a follow-up turn on the daemon side before the
    /// connection drops, so after a reconnect it must never be resent: the
    /// client gets the original failure and keeps the reattached session.
    #[tokio::test]
    async fn bare_poke_on_dead_socket_reattaches_but_never_resends() {
        let mut harness = Harness::new();
        let (session, first) = harness.session().await;
        drop(first);

        let requests = Arc::new(std::sync::Mutex::new(Vec::new()));
        let daemon = async {
            let mut conn =
                FakeConn::accept_reattach(&harness.listener, Arc::clone(&requests)).await;
            // Nothing else is served: any resent poke would hang the test.
            conn
        };
        let (result, _conn) =
            timed(async { tokio::join!(harness.poke(&session, 7, None), daemon) }).await;
        result.expect("the poke error path must reply, not propagate");

        expect_reattach_update(&mut harness.output).await;
        let response = timed(harness.next_output()).await;
        assert_eq!(response["id"], 7);
        let error = response["error"]["message"].as_str().unwrap_or("");
        assert!(
            error.to_ascii_lowercase().contains("disconnected")
                || error.to_ascii_lowercase().contains("broken pipe"),
            "expected the original disconnect failure, got: {error}"
        );
        assert!(!session.prompt_running.load(Ordering::SeqCst));

        // The reattached connection saw only the subscription: the bare poke
        // was never resent.
        let requests = requests.lock().unwrap();
        assert_eq!(
            requests.len(),
            1,
            "bare /poke must not be resent after a reconnect, saw: {requests:?}"
        );
        assert!(matches!(requests[0], Request::Subscribe { .. }));
    }

    /// A `session/cancel` that arrives while the poke exchange owns the reader
    /// must be honoured: the daemon already saw the cancel, so the follow-up
    /// turn reports cancelled instead of being streamed to the client.
    #[tokio::test]
    async fn cancel_during_poke_exchange_is_honoured() {
        let mut harness = Harness::new();
        let (session, mut conn) = harness.session().await;

        let daemon = async {
            let Request::RuntimeCommand { id, .. } = conn.read().await else {
                panic!("expected a poke runtime command");
            };
            // The cancel lands while the exchange owns the reader.
            harness
                .runtime
                .handle_session_cancel(JsonRpcMessage {
                    id: None,
                    method: Some("session/cancel".into()),
                    params: json!({"sessionId": SESSION}),
                    result: None,
                    error: None,
                })
                .await
                .unwrap();
            // The daemon answers the control and starts the follow-up turn.
            conn.write(json!({
                "type": "runtime_command_result", "id": id,
                "command": "poke", "data": {"started": true},
                "message": "continuing now",
            }))
            .await;
            conn.serve_cancel_ack().await;
            conn
        };
        let (result, mut conn) =
            timed(async { tokio::join!(harness.poke(&session, 7, None), daemon) }).await;
        result.expect("a cancelled poke follow-up must complete, not fail");

        let notification = timed(harness.next_output()).await;
        assert_eq!(notification["method"], "session/update");
        let response = timed(harness.next_output()).await;
        assert_eq!(response["id"], 7);
        assert_eq!(
            response["result"]["stopReason"], "cancelled",
            "a cancel during the exchange must be honoured, got: {response}"
        );
        assert!(!session.prompt_running.load(Ordering::SeqCst));

        // No follow-up turn events were streamed after the cancel.
        let mut line = String::new();
        assert!(
            tokio::time::timeout(
                std::time::Duration::from_millis(50),
                conn.reader.read_line(&mut line),
            )
            .await
            .is_err(),
            "unexpected data after cancel: {line}"
        );

        // The cancelled state must not poison the next prompt.
        let daemon = async {
            let Request::Message { id, content, .. } = conn.read().await else {
                panic!("expected the next prompt");
            };
            assert_eq!(content, "hello");
            conn.write(json!({"type": "ack", "id": id})).await;
            conn.write(json!({"type": "done", "id": id})).await;
            conn
        };
        session.prompt_running.store(true, Ordering::SeqCst);
        let (result, _conn) = timed(async {
            tokio::join!(
                harness.runtime.run_prompt(
                    json!(8),
                    Arc::clone(&session),
                    "hello".into(),
                    vec![],
                    None,
                ),
                daemon
            )
        })
        .await;
        result.expect("cancellation must not poison the next prompt");
        let response = timed(harness.next_output()).await;
        assert_eq!(response["result"]["stopReason"], "end_turn");
    }

    /// Same guarantee for the queued drain path: a queued bare `/poke` that
    /// starts a turn while a cancel arrives mid-exchange replies cancelled.
    #[tokio::test]
    async fn cancel_during_queued_poke_exchange_is_honoured() {
        let mut harness = Harness::new();
        let (session, mut conn) = harness.session().await;
        let requests = Arc::new(std::sync::Mutex::new(Vec::new()));
        conn.requests = Some(Arc::clone(&requests));

        session
            .queued_poke_commands
            .lock()
            .await
            .push_back((json!(7), None));
        // Simulate the turn's cleanup releasing ownership before the drain.
        session.prompt_running.store(false, Ordering::SeqCst);

        let daemon = async {
            let Request::RuntimeCommand { id, .. } = conn.read().await else {
                panic!("expected a poke runtime command");
            };
            harness
                .runtime
                .handle_session_cancel(JsonRpcMessage {
                    id: None,
                    method: Some("session/cancel".into()),
                    params: json!({"sessionId": SESSION}),
                    result: None,
                    error: None,
                })
                .await
                .unwrap();
            conn.write(json!({
                "type": "runtime_command_result", "id": id,
                "command": "poke", "data": {"started": true},
                "message": "continuing now",
            }))
            .await;
            // The client's cancel reached the daemon; consume it so the
            // no-further-data check below sees only turn events.
            conn.serve_cancel_ack().await;
            conn
        };
        let (result, mut conn) = timed(async {
            tokio::join!(harness.runtime.drain_queued_poke_commands(&session), daemon)
        })
        .await;
        result.expect("the drain must settle the queued poke");

        let notification = timed(harness.next_output()).await;
        assert_eq!(notification["method"], "session/update");
        let response = timed(harness.next_output()).await;
        assert_eq!(response["id"], 7);
        assert_eq!(
            response["result"]["stopReason"], "cancelled",
            "a cancel during the queued exchange must be honoured, got: {response}"
        );
        assert!(!session.prompt_running.load(Ordering::SeqCst));
        assert!(session.queued_poke_commands.lock().await.is_empty());

        // No follow-up turn events were streamed after the cancel.
        let mut line = String::new();
        assert!(
            tokio::time::timeout(
                std::time::Duration::from_millis(50),
                conn.reader.read_line(&mut line),
            )
            .await
            .is_err(),
            "unexpected data after cancel: {line}"
        );
    }

    /// The started=false early return is unchanged: a mid-exchange cancel
    /// during a status exchange still lets the control complete, and the
    /// session is not poisoned for the next prompt.
    #[tokio::test]
    async fn cancel_during_status_exchange_leaves_session_usable() {
        let mut harness = Harness::new();
        let (session, mut conn) = harness.session().await;
        let requests = Arc::new(std::sync::Mutex::new(Vec::new()));
        conn.requests = Some(Arc::clone(&requests));

        let daemon = async {
            let Request::RuntimeCommand { .. } = conn.read().await else {
                panic!("expected a poke runtime command");
            };
            // The cancel lands while the exchange owns the prompt claim, so
            // handle_session_cancel forwards it to the daemon.
            harness
                .runtime
                .handle_session_cancel(JsonRpcMessage {
                    id: None,
                    method: Some("session/cancel".into()),
                    params: json!({"sessionId": SESSION}),
                    result: None,
                    error: None,
                })
                .await
                .unwrap();
            conn.serve_cancel_ack().await;
            conn.write(json!({
                "type": "runtime_command_result",
                "id": 2,
                "command": "poke",
                "data": {"started": false},
                "message": "poke is off",
            }))
            .await;
            conn
        };
        let (result, mut conn) =
            timed(async { tokio::join!(harness.poke(&session, 7, Some("status")), daemon) }).await;
        result.expect("the status exchange must complete");

        let _notification = timed(harness.next_output()).await;
        let response = timed(harness.next_output()).await;
        assert_eq!(response["id"], 7);
        assert_eq!(response["result"]["stopReason"], "end_turn");
        assert!(!session.prompt_running.load(Ordering::SeqCst));

        // The next prompt runs normally.
        let daemon = async {
            let Request::Message { id, content, .. } = conn.read().await else {
                panic!("expected the next prompt");
            };
            assert_eq!(content, "hello");
            conn.write(json!({"type": "ack", "id": id})).await;
            conn.write(json!({"type": "done", "id": id})).await;
            conn
        };
        session.prompt_running.store(true, Ordering::SeqCst);
        let (result, _conn) = timed(async {
            tokio::join!(
                harness.runtime.run_prompt(
                    json!(8),
                    Arc::clone(&session),
                    "hello".into(),
                    vec![],
                    None,
                ),
                daemon
            )
        })
        .await;
        result.expect("the next prompt must run normally");
        let response = timed(harness.next_output()).await;
        assert_eq!(response["result"]["stopReason"], "end_turn");
    }
}
