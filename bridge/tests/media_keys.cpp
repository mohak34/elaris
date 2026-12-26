// SPDX-License-Identifier: GPL-3.0-only

#include "../src/media_keys.h"

#include <cstdio>

int main() {
    using Action = Web::Bindings::MediaSessionAction;
    using Playback = Web::Bindings::MediaSessionPlaybackState;
    using Elaris::MediaCommand;
    WebView::MediaSessionCoordinator sessions;
    Elaris::MediaKeys keys;
    constexpr WebView::MediaSessionSource a{1, Web::PageId{1}};
    constexpr WebView::MediaSessionSource b{2, Web::PageId{2}};
    auto report = [&](auto source, Playback playback, u64 activation = 1) {
        WebView::NowPlayingState state;
        state.activation_counter = activation;
        state.playback_state = playback;
        state.supported_actions = {Action::Play, Action::Pause};
        sessions.update(source, state, {});
    };
    auto target = [&] {
        Optional<Elaris::MediaKeys::Target> selected;
        for (auto id : {a.view_id, b.view_id})
            keys.consider(selected, id, sessions.state_for_view(id));
        return selected;
    };
    unsigned actions = 0;
    auto expected = Action::Pause;
    sessions.on_action = [&](auto source, auto action, auto, auto, auto) {
        VERIFY(source == a);
        VERIFY(action == expected);
        ++actions;
    };

    report(a, Playback::Playing);
    report(b, Playback::Playing);
    report(b, Playback::Paused);
    VERIFY(sessions.now_playing_state()->playback_state == Playback::Paused);
    keys.handle(sessions, target(), MediaCommand::Play);
    VERIFY(actions == 0);
    keys.handle(sessions, target(), MediaCommand::Toggle);
    VERIFY(actions == 1);
    VERIFY(target()->playing);
    report(a, Playback::Paused);
    keys.handle(sessions, target(), MediaCommand::Pause);
    VERIFY(actions == 1);
    expected = Action::Play;
    keys.handle(sessions, target(), MediaCommand::Toggle);
    VERIFY(actions == 2);
    VERIFY(!target().has_value());

    report(a, Playback::Playing, 2);
    expected = Action::Pause;
    keys.handle(sessions, target(), MediaCommand::Pause);
    report(a, Playback::Paused, 2);
    keys.forget(b.view_id);
    VERIFY(target().has_value());
    keys.forget(a.view_id);
    VERIFY(!target().has_value());

    report(a, Playback::Playing, 3);
    keys.handle(sessions, target(), MediaCommand::Pause);
    report(a, Playback::Paused, 4);
    keys.handle(sessions, target(), MediaCommand::Play);
    VERIFY(actions == 4);

    report(a, Playback::Playing, 5);
    keys.handle(sessions, target(), MediaCommand::Toggle);
    report(a, Playback::Paused, 5);
    report(b, Playback::Playing, 2);
    VERIFY(!target()->playing);
    expected = Action::Play;
    keys.handle(sessions, target(), MediaCommand::Play);
    VERIFY(actions == 6);
    VERIFY(target()->session.view_id == b.view_id);

    auto state = sessions.state_for_view(b.view_id).release_value();
    state.title = String::from_utf8_without_validation("a\xed\xa0\x80\0b"sv.bytes());
    sessions.update(b, state, {});
    VERIFY(target()->display_title() == "a\xef\xbf\xbd\0b"sv);
    std::puts("Media keys: paused and resumed A, ignored manual pauses and replacement sessions");
}
