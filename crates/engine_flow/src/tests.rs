use crate::GameState;

#[test]
fn state_changes_on_next_frame_and_enters_once() {
    let mut state = GameState::default();
    state.set("title");
    assert_eq!(state.get(), "", "set은 다음 프레임에");
    state.advance();
    assert!(state.just_entered("title"));
    state.advance();
    assert!(
        state.is("title") && !state.just_entered("title"),
        "들어온 프레임에만"
    );
    state.set("play");
    state.advance();
    assert_eq!((state.get(), state.previous()), ("play", "title"));
    state.set("play");
    state.advance();
    assert!(
        !state.just_entered("play"),
        "같은 상태로 다시 들어가지 않는다"
    );
}
