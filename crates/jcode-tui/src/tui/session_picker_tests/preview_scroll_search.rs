use super::*;

#[test]
fn test_preview_pane_shows_scrollbar_when_overflowing() {
    let session = make_session_with_many_turns("preview_scroll", 60);
    let mut picker = SessionPicker::new(vec![session]);
    picker.focus = PaneFocus::Preview;

    // Small height so the long preview overflows and needs a scrollbar.
    let text = buffer_text(&mut picker, 100, 16);
    assert!(
        contains_scrollbar_glyph(&text),
        "preview scrollbar glyph should render when content overflows:\n{text}"
    );
}

#[test]
fn test_session_list_shows_scrollbar_when_overflowing() {
    // Many sessions so the left list overflows a short viewport.
    let sessions: Vec<SessionInfo> = (0..40)
        .map(|i| {
            make_session(
                &format!("list_scroll_{i}"),
                &format!("s{i}"),
                false,
                SessionStatus::Closed,
            )
        })
        .collect();
    let mut picker = SessionPicker::new(sessions);
    picker.focus = PaneFocus::Sessions;

    let text = buffer_text(&mut picker, 100, 16);
    assert!(
        contains_scrollbar_glyph(&text),
        "session list scrollbar glyph should render when list overflows:\n{text}"
    );
}

#[test]
fn test_preview_sticky_prompt_header_appears_after_scrolling() {
    let session = make_session_with_many_turns("sticky_header", 60);
    let mut picker = SessionPicker::new(vec![session]);
    picker.focus = PaneFocus::Preview;

    // First render auto-scrolls to the bottom; the topmost prompts are off-screen,
    // so a dimmed "N› ..." sticky header should pin a prior prompt at the top of
    // the preview's content area.
    let w = 100u16;
    let h = 16u16;
    let backend = ratatui::backend::TestBackend::new(w, h);
    let mut terminal = ratatui::Terminal::new(backend).expect("test terminal");
    terminal
        .draw(|frame| picker.render(frame))
        .expect("render picker");
    let buffer = terminal.backend().buffer().clone();

    // Startup chrome scrolls away. The sticky previous prompt is the first row.
    let preview = picker.last_preview_area.expect("preview pane");
    let preview_inner_x = preview.x;
    let header_y = preview.y;
    let header_row: String = (preview_inner_x..preview.right().saturating_sub(1))
        .map(|x| buffer[(x, header_y)].symbol())
        .collect();
    assert!(
        header_row.contains('›'),
        "sticky prompt header should pin a numbered prompt at the top of the preview:\n\
         row={header_row:?}"
    );
    // The header marker is a prompt number followed by the chevron.
    assert!(
        header_row
            .trim_start()
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_digit()),
        "sticky header should begin flush left with a prompt number:\nrow={header_row:?}"
    );
}

#[test]
fn test_preview_sticky_prompt_header_survives_async_preview_load() {
    // Regression: when the selected session's transcript is still loading on a
    // background thread, the first render only shows a "Loading…" placeholder
    // (max_scroll == 0). The auto-scroll flag must NOT be consumed on that
    // placeholder frame; otherwise the populated transcript stays pinned at the
    // top and the sticky "previous prompt" header never appears (it only renders
    // when scrolled past a prompt). This reproduces the intermittent "/resume
    // sometimes doesn't show your last prompt at the top" bug.
    let mut session = make_session_with_many_turns("async_sticky", 60);
    let full_preview = std::mem::take(&mut session.messages_preview);
    session.first_user_prompt = full_preview.first().map(|m| m.content.clone());

    let mut picker = SessionPicker::new(vec![session.clone()]);
    picker.focus = PaneFocus::Preview;

    // Simulate an in-flight background load for the selected session: empty
    // preview + a pending load whose id matches. Keep the sender alive so the
    // receiver reports `Empty` (still loading) rather than `Disconnected`.
    let (tx, rx) = std::sync::mpsc::channel::<Option<LoadedSessionPreview>>();
    picker.pending_preview_load = Some(PendingSessionPreviewLoad {
        session_id: "async_sticky".to_string(),
        receiver: rx,
    });

    let w = 100u16;
    let h = 16u16;
    let render = |picker: &mut SessionPicker| {
        let backend = ratatui::backend::TestBackend::new(w, h);
        let mut terminal = ratatui::Terminal::new(backend).expect("test terminal");
        terminal
            .draw(|frame| picker.render(frame))
            .expect("render picker");
        terminal.backend().buffer().clone()
    };

    // First frame: transcript still loading -> placeholder shown, auto-scroll
    // must remain armed.
    let _ = render(&mut picker);
    assert!(
        picker.auto_scroll_preview,
        "auto-scroll should stay armed while the preview is still loading"
    );

    // The initial session-list refresh can arrive while the transcript is
    // loading. It must preserve the pending bottom scroll for this selection.
    picker.reseed_grouped(Vec::new(), vec![session]);
    assert!(
        picker.auto_scroll_preview,
        "refresh must preserve the pending jump to the transcript bottom"
    );

    // The background load completes: deliver the real transcript exactly the way
    // `poll_preview_load` would (drop the channel + populate the preview).
    drop(tx);
    picker.pending_preview_load = None;
    picker.apply_session_preview(
        "async_sticky",
        LoadedSessionPreview {
            messages: full_preview,
            extras: PreviewExtras::default(),
            search: None,
            model: None,
            provider_key: None,
        },
    );

    // Second frame: now that content is present we snap to the bottom and the
    // top prompts scroll off-screen, so the sticky header should pin a prompt.
    let buffer = render(&mut picker);
    assert!(
        picker.scroll_offset > 0,
        "preview should auto-scroll to the bottom once content loads, got {}",
        picker.scroll_offset
    );

    assert!(picker.preview_max_scroll > 0);
    assert_eq!(
        picker.scroll_offset, picker.preview_max_scroll,
        "loaded transcript must open at the exact bottom"
    );
    assert!(!picker.auto_scroll_preview);

    // Subsequent refreshes must not pull a user who scrolled back to the bottom.
    assert!(picker.scroll_preview_up(3));
    let user_offset = picker.scroll_offset;
    let loaded_session = picker.selected_session().unwrap().clone();
    picker.reseed_grouped(Vec::new(), vec![loaded_session]);
    let _ = render(&mut picker);
    assert_eq!(picker.scroll_offset, user_offset);
    assert!(!picker.auto_scroll_preview);

    let preview = picker.last_preview_area.expect("preview pane");
    let preview_inner_x = preview.x;
    let header_y = preview.y;
    let header_row: String = (preview_inner_x..preview.right().saturating_sub(1))
        .map(|x| buffer[(x, header_y)].symbol())
        .collect();
    assert!(
        header_row.contains('›'),
        "sticky prompt header should appear after an async preview load:\n\
         row={header_row:?}"
    );
    assert!(
        header_row
            .trim_start()
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_digit()),
        "sticky header should begin with a prompt number:\nrow={header_row:?}"
    );
}

#[test]
fn preview_render_cache_is_reused_across_scroll_and_rebuilt_on_selection_change() {
    // The preview pane caches its fully-wrapped content keyed by a content hash
    // and pane geometry, so scrolling reuses the cache instead of re-rendering
    // and re-wrapping every line. Navigating to another session must invalidate
    // it (different content hash).
    let a = make_session_with_many_turns("cache_a", 60);
    let b = make_session_with_many_turns("cache_b", 60);
    let mut picker = SessionPicker::new(vec![a, b]);
    picker.focus = PaneFocus::Preview;

    let w = 100u16;
    let h = 16u16;
    let render = |picker: &mut SessionPicker| {
        let backend = ratatui::backend::TestBackend::new(w, h);
        let mut terminal = ratatui::Terminal::new(backend).expect("test terminal");
        terminal
            .draw(|frame| picker.render(frame))
            .expect("render picker");
    };

    // First render builds the cache for the selected session.
    render(&mut picker);
    let key_after_build = picker
        .preview_cache
        .as_ref()
        .map(|c| c.key.clone())
        .expect("preview cache built on first render");
    let wrapped_len = picker
        .preview_cache
        .as_ref()
        .map(|c| c.wrapped_lines.len())
        .unwrap();
    assert!(wrapped_len > h as usize, "preview should overflow viewport");

    // Scrolling several times must not change the cache key (content unchanged):
    // the cache is reused and only the scroll offset + visible slice move.
    for _ in 0..5 {
        picker.scroll_preview_up(1);
        render(&mut picker);
        let key_now = picker
            .preview_cache
            .as_ref()
            .map(|c| c.key.clone())
            .unwrap();
        assert!(
            key_now == key_after_build,
            "scrolling must reuse the cached wrapped preview"
        );
    }

    // Navigating to a different session changes the content hash, so the cache
    // is rebuilt for the new selection.
    picker.next();
    render(&mut picker);
    let key_after_nav = picker
        .preview_cache
        .as_ref()
        .map(|c| c.key.clone())
        .unwrap();
    assert!(
        key_after_nav != key_after_build,
        "selecting a different session must invalidate the preview cache"
    );
}

#[test]
fn preview_visible_slice_matches_scroll_position() {
    // The renderer materializes only the visible window of wrapped lines. Confirm
    // that scrolling actually changes what is drawn (i.e. the slice tracks the
    // scroll offset rather than always showing the bottom).
    let session = make_session_with_many_turns("slice", 60);
    let mut picker = SessionPicker::new(vec![session]);
    picker.focus = PaneFocus::Preview;

    let w = 100u16;
    let h = 16u16;
    let render_text = |picker: &mut SessionPicker| -> String { buffer_text(picker, w, h) };

    // First render auto-scrolls to the bottom.
    let bottom = render_text(&mut picker);
    let bottom_scroll = picker.scroll_offset;
    assert!(bottom_scroll > 0, "long preview should be scrolled down");

    // Scroll to the very top; the rendered content must differ from the bottom.
    picker.scroll_preview_up(bottom_scroll);
    let top = render_text(&mut picker);
    assert_eq!(picker.scroll_offset, 0);
    assert_ne!(
        top, bottom,
        "scrolling to the top should render different content than the bottom"
    );
}
