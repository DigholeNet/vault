// SPDX-License-Identifier: MIT
use super::*;

#[test]
fn mapping_lifecycle() {
    let start = tokio::time::Instant::now();
    let mut state = MappingState::default();
    state.update(true, start);
    assert!(!state.acquire_due(start, start));
    assert!(state.acquire_due(start + Duration::from_secs(2), start));
    state.record_announcement(40_000);

    state.update(false, start + Duration::from_secs(3));
    state.update(true, start + Duration::from_secs(10));
    assert!(!state.release_due(start + Duration::from_secs(100)));
    state.update(false, start + Duration::from_secs(11));
    assert!(!state.release_due(start + Duration::from_secs(40)));
    assert!(state.release_due(start + Duration::from_secs(41)));

    state.withdraw();
    assert!(state.should_announce(false));
    for remaining in [2, 1, 0] {
        state.record_announcement(0);
        assert_eq!(state.withdrawals_left, remaining);
        state.withdraw();
        assert_eq!(state.withdrawals_left, remaining);
    }
    assert!(!state.should_announce(false));

    state.update(true, start + Duration::from_secs(42));
    assert!(!state.acquire_due(start + Duration::from_secs(43), start));
    assert!(state.acquire_due(start + Duration::from_secs(44), start));
}
