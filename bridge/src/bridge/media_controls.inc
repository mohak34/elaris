static void forget_media_session([[maybe_unused]] ElarisLadybirdView& handle) {
#if defined(AK_OS_MACOS)
    handle.bridge->media_keys.forget(handle.view->view_id());
    if (handle.playback.has_value())
        handle.bridge->playback_dirty = true;
#endif
}

#if defined(AK_OS_MACOS)
// A command can arrive between playback syncs. Read the live sessions before dispatching it.
static void media_command(ElarisLadybird& bridge, Elaris::MediaCommand command) {
    auto& sessions = s_application->media_session_coordinator();
    Optional<Elaris::MediaKeys::Target> target;
    for (auto* handle : bridge.views) {
        auto id = handle->view->view_id();
        bridge.media_keys.consider(sessions, target, id, sessions.state_for_view(id));
    }
    bridge.media_keys.handle(sessions, target, command);
}

static void update_now_playing(ElarisLadybird& bridge, Optional<Elaris::MediaKeys::Target> const& target) {
    if (!bridge.media_controls || !bridge.media_keys.update_now_playing(target))
        return;
    if (!target.has_value()) {
        bridge.media_controls->clear_now_playing();
        return;
    }
    bridge.media_controls->set_now_playing(target->display_title(), target->playing);
}
#endif
