use noir_wallpaper::shm::BufferState;

#[test]
fn last_release_frees_the_buffer() {
    let s = BufferState::default();
    s.acquire();
    s.acquire();
    assert!(!s.release());
    assert!(s.release());
}

#[test]
fn a_buffer_never_attached_is_still_ours_to_destroy() {
    let s = BufferState::default();
    assert!(s.never_used());
    s.acquire();
    assert!(!s.never_used());
    // Released and destroyed on release: it must not be destroyed again.
    assert!(s.release());
    assert!(!s.never_used());
}

#[test]
fn extra_release_does_not_underflow() {
    let s = BufferState::default();
    assert!(s.release());
    s.acquire();
    assert!(s.release());
}
