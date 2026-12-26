#if defined(AK_OS_MACOS)
// Ladybird keeps the last activated session selected through a pause and remembers which elements it paused.
static void media_command(Elaris::MediaCommand command) {
    using Action = Web::Bindings::MediaSessionAction;
    using Playback = Web::Bindings::MediaSessionPlaybackState;
    auto& sessions = s_application->media_session_coordinator();
    auto const& state = sessions.now_playing_state();
    if (!state.has_value())
        return;
    if (state->playback_state == Playback::Playing && command != Elaris::MediaCommand::Play)
        sessions.handle_action(Action::Pause);
    else if (state->playback_state == Playback::Paused && command != Elaris::MediaCommand::Pause)
        sessions.handle_action(Action::Play);
}
#endif

static void update_now_playing(ElarisLadybird& bridge, Optional<WebView::NowPlayingState> const& state) {
#if defined(AK_OS_MACOS)
    if (!bridge.media_controls)
        return;
    using Playback = Web::Bindings::MediaSessionPlaybackState;
    if (!state.has_value() || state->playback_state == Playback::None) {
        bridge.media_controls->clear_now_playing();
        return;
    }
    bridge.media_controls->set_now_playing(state->title.to_byte_string().characters(),
                                           state->playback_state == Playback::Playing);
#else
    (void)bridge;
    (void)state;
#endif
}
