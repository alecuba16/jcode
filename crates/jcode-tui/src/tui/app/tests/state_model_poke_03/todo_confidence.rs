#[test]
fn test_todo_completion_gate_detects_abrupt_confidence_increase() {
    let summary = super::commands::todo_confidence_summary(&[crate::todo::TodoItem {
        status: "completed".to_string(),
        priority: "high".to_string(),
        confidence: Some(crate::todo::ConfidenceState::Speculative),
        completion_confidence: Some(crate::todo::ConfidenceState::Verified),
        waiting_reason: None,
        requires_user_auth: None,
        waiting_on: Vec::new(),
        confidence_history: vec![
            crate::todo::ConfidenceState::Speculative,
            crate::todo::ConfidenceState::Verified,
        ],
        ..Default::default()
    }]);

    assert_eq!(
        summary.completion_average,
        Some(crate::todo::ConfidenceState::Verified)
    );
    assert!(!summary.completion_confidence_needs_validation);
    assert!(summary.confidence_spike_detected);
    assert!(summary.needs_more_work);
}

#[test]
fn test_todo_completion_gate_allows_evidence_backed_confidence_steps() {
    let summary = super::commands::todo_confidence_summary(&[crate::todo::TodoItem {
        status: "completed".to_string(),
        priority: "high".to_string(),
        confidence: Some(crate::todo::ConfidenceState::Verified),
        completion_confidence: Some(crate::todo::ConfidenceState::Verified),
        waiting_reason: None,
        requires_user_auth: None,
        waiting_on: Vec::new(),
        confidence_history: vec![
            crate::todo::ConfidenceState::Speculative,
            crate::todo::ConfidenceState::Plausible,
            crate::todo::ConfidenceState::Validated,
            crate::todo::ConfidenceState::Verified,
        ],
        ..Default::default()
    }]);

    assert_eq!(
        summary.completion_average,
        Some(crate::todo::ConfidenceState::Verified)
    );
    assert!(!summary.completion_confidence_needs_validation);
    assert!(!summary.confidence_spike_detected);
    assert!(!summary.needs_more_work);
}

#[test]
fn test_finish_turn_challenges_confidence_spike_once() {
    with_temp_jcode_home(|| {
        write_test_config("[features]\ntodo_gate_digest = true\n");
        let mut app = create_test_app();
        crate::todo::save_todos(
            &app.session.id,
            &[crate::todo::TodoItem {
                id: "todo-1".to_string(),
                content: "Validate provider result".to_string(),
                status: "completed".to_string(),
                priority: "high".to_string(),
                confidence: Some(crate::todo::ConfidenceState::Verified),
                completion_confidence: Some(crate::todo::ConfidenceState::Verified),
                waiting_reason: None,
                requires_user_auth: None,
                waiting_on: Vec::new(),
                confidence_history: vec![
                    crate::todo::ConfidenceState::Speculative,
                    crate::todo::ConfidenceState::Verified,
                ],
                ..Default::default()
            }],
        )
        .expect("save todos");

        crate::todo::save_goals(
            &app.session.id,
            &[crate::todo::TodoGoal {
                delivery_state: Some(crate::todo::DeliveryState::Delivered),
                autonomy: Some(crate::todo::Autonomy::NecessaryFollowthrough),
                iteration_maturity: Some(crate::todo::IterationMaturity::OutcomeReached),
                feedback_loop_relevance: Some(crate::todo::FeedbackLoopRelevance::Representative),
                feedback_loop_coverage: Some(crate::todo::FeedbackLoopCoverage::MainPaths),
                feedback_loop_traceability: Some(crate::todo::FeedbackLoopTraceability::Complete),
                ..Default::default()
            }],
        )
        .expect("save passing goal");

        app.auto_poke_incomplete_todos = true;
        app.is_processing = true;
        super::local::finish_turn(&mut app);

        assert!(app.auto_poke_incomplete_todos);
        assert!(app.todo_confidence_spike_challenged);
        assert!(app.pending_queued_dispatch);
        assert_eq!(app.queued_messages.len(), 1);
        assert!(
            app.queued_messages[0]
                .starts_with(crate::todo::TODO_CONFIDENCE_SPIKE_CONTINUATION_MESSAGE)
        );
        assert!(
            app.display_messages()
                .iter()
                .any(|msg| { msg.content.contains("Double-checking confidence jumps") })
        );

        app.queued_messages.clear();
        app.pending_queued_dispatch = false;
        app.is_processing = true;
        super::local::finish_turn(&mut app);

        assert!(app.auto_poke_incomplete_todos);
        assert!(app.todo_confidence_spike_challenged);
        assert!(app.pending_queued_dispatch);
        assert_eq!(
            app.queued_messages,
            vec![crate::todo::TODO_FINAL_RESPONSE_CONTINUATION_MESSAGE.to_string()]
        );

        // Finishing the synthetic final-response turn must not challenge the
        // same unchanged confidence history again.
        app.queued_messages.clear();
        app.pending_queued_dispatch = false;
        app.is_processing = true;
        super::local::finish_turn(&mut app);

        assert!(app.auto_poke_incomplete_todos);
        assert!(app.todo_confidence_spike_challenged);
        assert!(!app.pending_queued_dispatch);
        assert!(app.queued_messages.is_empty());
        assert_eq!(
            app.display_messages()
                .iter()
                .filter(|message| message.content.contains("All todos done"))
                .count(),
            0
        );
    });
}

#[test]
fn test_todo_confidence_summary_hidden_queue_is_not_user_prompt() {
    let summary =
        "All todos are done. Todo confidence summary:\n- Weighted completion confidence: 94%."
            .to_string();

    let (user_messages, reminder, display_system_messages) =
        super::helpers::partition_queued_messages(Vec::new(), vec![summary.clone()]);

    assert!(user_messages.is_empty());
    assert!(display_system_messages.is_empty());
    assert_eq!(reminder.as_deref(), Some(summary.as_str()));
}

#[test]
fn test_finish_turn_without_auto_poke_does_not_queue_confidence_summary() {
    with_temp_jcode_home(|| {
        let mut app = create_test_app();
        crate::todo::save_todos(
            &app.session.id,
            &[crate::todo::TodoItem {
                lane_after: None,
                lane_owner: None,
                stage: None,
                details: None,
                group: None,
                id: "todo-1".to_string(),
                content: "Done without poke".to_string(),
                status: "completed".to_string(),
                priority: "high".to_string(),
                blocked_by: Vec::new(),
                assigned_to: None,
                confidence: Some(crate::todo::ConfidenceState::Plausible),
                completion_confidence: Some(crate::todo::ConfidenceState::Plausible),
                confidence_history: Vec::new(),
                waiting_reason: None,
                requires_user_auth: None,
                waiting_on: Vec::new(),
            }],
        )
        .expect("save todos");

        app.auto_poke_incomplete_todos = false;
        app.is_processing = true;
        super::local::finish_turn(&mut app);

        assert!(!app.pending_queued_dispatch);
        assert!(app.queued_messages().is_empty());
        assert!(
            !app.display_messages()
                .iter()
                .any(|msg| msg.content.contains("confidence summary"))
        );
    });
}
