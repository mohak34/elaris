// SPDX-License-Identifier: GPL-3.0-only

#pragma once

#include <LibWebView/MediaSessionCoordinator.h>

#include "media_controls.h"

namespace Elaris {

class MediaKeys {
  public:
    struct Session {
        u64 view_id;
        u64 activation;
    };
    struct Target {
        Session session;
        String title;
        bool playing;

        // A MediaMetadata DOMString can contain unpaired UTF-16 surrogates encoded as WTF-8.
        String display_title() const {
            return String::from_wtf8_with_replacement_character(title.bytes_as_string_view());
        }
    };

    void forget(u64 view_id) {
        if (m_paused.has_value() && m_paused->view_id == view_id)
            m_paused.clear();
    }

    // Ladybird's global session can be a manually paused tab. Only resume the activation we paused;
    // otherwise take the first playing view in tab creation order, independent of keyboard focus.
    void consider(Optional<Target>& target, u64 view_id, Optional<WebView::NowPlayingState> const& state) {
        using Playback = Web::Bindings::MediaSessionPlaybackState;
        if (!state.has_value() || state->playback_state == Playback::None) {
            forget(view_id);
            return;
        }
        bool playing = state->playback_state == Playback::Playing;
        if (m_paused.has_value() && m_paused->view_id == view_id) {
            if (m_paused->activation != state->activation_counter || (playing && m_paused->confirmed))
                m_paused.clear();
            else if (!playing) {
                m_paused->confirmed = true;
                target = Target{*m_paused, state->title, false};
                return;
            }
        }
        if (playing && !target.has_value())
            target = Target{{view_id, state->activation_counter}, state->title, true};
    }

    void handle(WebView::MediaSessionCoordinator& sessions, Optional<Target> const& target, MediaCommand command) {
        using Action = Web::Bindings::MediaSessionAction;
        if (!target.has_value())
            return;
        if (target->playing && command != MediaCommand::Play) {
            m_paused = Pause{target->session};
            sessions.handle_action_for_view(target->session.view_id, Action::Pause);
        } else if (!target->playing && command != MediaCommand::Pause) {
            m_paused.clear();
            sessions.handle_action_for_view(target->session.view_id, Action::Play);
        }
    }

    bool update_now_playing(Optional<Target> const& target) {
        Optional<NowPlaying> next;
        if (target.has_value())
            next = NowPlaying{target->title, target->playing};
        if (next == m_now_playing)
            return false;
        m_now_playing = AK::move(next);
        return true;
    }

  private:
    // Playback can still report Playing while the pause is in flight.
    struct Pause : Session {
        bool confirmed{};
    };
    Optional<Pause> m_paused;

    struct NowPlaying {
        String title;
        bool playing;
        bool operator==(NowPlaying const&) const = default;
    };
    Optional<NowPlaying> m_now_playing;
};

} // namespace Elaris
