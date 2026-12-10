use history::expansion::{HistoryChars, HistoryExpansionPolicy, get_history_event};
use history::{History, HistoryBackend, HistoryDirection::*, HistorySearchMatch, HistoryUndoEntry};

#[test]
fn backend_borrows_bytes_and_preserves_events_navigation_and_draft() {
    let mut history = History::new();
    history.stifle(3);
    let backend: &mut dyn HistoryBackend = &mut history;
    let older = b"old \xff\0a";
    let newest = b"new \xff\0a \xff\0A";
    let draft = b"draft \xfe";
    for line in [b"evicted".as_slice(), b"oldest", older, newest] {
        backend.push_bytes(line.to_vec());
    }
    assert_eq!(backend.len(), 3);
    assert_eq!(backend.event_base(), Some(2));
    assert!(backend.get_event_entry(1).is_none());
    assert!(std::ptr::eq(
        backend.get(2).unwrap(),
        backend.get_event_entry(4).unwrap()
    ));
    let policy = HistoryExpansionPolicy::default();
    for (expression, expected) in [(b"!4".as_slice(), newest.as_slice()), (b"!-2", older)] {
        let event = get_history_event(expression, backend, HistoryChars::parse("!^#"), &policy)
            .unwrap()
            .unwrap();
        assert_eq!(event.line, expected);
    }

    backend.reset_cursor();
    assert_eq!(
        backend.navigate_bytes(Previous, draft.to_vec()).as_deref(),
        Some(newest.as_slice())
    );
    assert_eq!(
        backend.history_search_bytes_with_case(b"\xff\0a", Previous, true),
        Some(HistorySearchMatch {
            entry_index: 2,
            byte_offset: 8,
            line_bytes: newest.to_vec()
        })
    );
    assert_eq!(
        backend
            .history_search_bytes_with_case(b"\xff\0a", Next, false)
            .unwrap()
            .byte_offset,
        4
    );
    assert!(
        backend
            .history_search_bytes_with_case(b"\xff\0x", Previous, false)
            .is_none()
    );
    assert_eq!(backend.current_index(), Some(2));

    let saved = backend.cursor_state();
    backend.reset_cursor();
    backend.enforce_max_len_preserving_position(Some(2));
    assert_eq!(backend.restore_cursor_state(saved), 1);
    assert_eq!(backend.current_index(), Some(1));
    assert_eq!(
        backend.navigate_bytes(Next, newest.to_vec()).as_deref(),
        Some(draft.as_slice())
    );

    assert_eq!(
        backend
            .search_prefix_backward_bytes_with_case(b"OLD", draft.to_vec(), true)
            .as_deref(),
        Some(older.as_slice())
    );
    backend.enforce_max_len_preserving_position(Some(1));
    assert_eq!(backend.current_index(), None);
    assert_eq!(
        backend
            .navigate_bytes(Previous, b"not the draft".to_vec())
            .as_deref(),
        Some(newest.as_slice())
    );
    assert_eq!(
        backend.navigate_bytes(Next, newest.to_vec()).as_deref(),
        Some(draft.as_slice())
    );
}

#[test]
fn backend_restores_undo_metadata_with_the_original_bytes() {
    let mut history = History::new();
    let original = b"x\xff\0";
    history.push_bytes(original.to_vec());
    assert!(history.add_time("#123"));
    let backend: &mut dyn HistoryBackend = &mut history;
    let undo = HistoryUndoEntry {
        start: 1,
        deleted: vec![0xfe],
        inserted: vec![0xff],
        undo_point: Some(2),
    };
    assert!(backend.set_undo_list(0, vec![undo.clone()]));
    assert!(backend.set_line_bytes(0, original.to_vec()));
    assert!(!backend.get(0).unwrap().modified);
    assert!(backend.set_line_bytes(0, b"y\xf0".to_vec()));
    let entry = backend.get(0).unwrap();
    assert!(entry.modified);
    assert_eq!(entry.undo_list.as_slice(), std::slice::from_ref(&undo));

    assert!(backend.set_undo_list(0, Vec::new()));
    assert!(backend.restore_line_and_undo(0, original.to_vec(), vec![undo.clone()], false));
    let entry = backend.get(0).unwrap();
    assert_eq!(entry.line_bytes, original);
    assert_eq!(entry.timestamp.as_deref(), Some(b"#123" as &[u8]));
    assert_eq!(entry.undo_list, [undo]);
    assert!(!entry.modified);
    assert_eq!(
        backend
            .history_search_bytes_with_case(b"\xff\0", Previous, false)
            .unwrap()
            .byte_offset,
        1
    );
}
