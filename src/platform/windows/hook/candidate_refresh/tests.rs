use super::CandidateRefreshWake;

#[test]
fn refresh_burst_posts_one_wake_and_renders_the_latest_state() {
    let mut wake = CandidateRefreshWake::default();
    let mut posts = 0;
    let mut latest_state = "first";

    for state in ["first", "middle", "latest"] {
        latest_state = state;
        assert!(wake.request(|| {
            posts += 1;
            true
        }));
    }

    assert_eq!(posts, 1);
    assert!(wake.consume());
    let rendered_state = latest_state;
    assert_eq!(rendered_state, "latest");
    assert!(!wake.consume());
}

#[test]
fn refresh_requested_during_handling_can_queue_the_next_wake() {
    let mut wake = CandidateRefreshWake::default();
    let mut posts = 0;
    assert!(wake.request(|| {
        posts += 1;
        true
    }));

    // The WM_REFRESH handler consumes pending before refreshing the UI.
    assert!(wake.consume());
    assert!(wake.request(|| {
        posts += 1;
        true
    }));

    assert_eq!(posts, 2);
    assert!(wake.consume());
}

#[test]
fn failed_refresh_post_clears_pending_so_a_later_request_can_retry() {
    let mut wake = CandidateRefreshWake::default();
    assert!(!wake.request(|| false));
    assert!(!wake.pending);

    let mut posts = 0;
    assert!(wake.request(|| {
        posts += 1;
        true
    }));
    assert_eq!(posts, 1);
    assert!(wake.consume());
}
