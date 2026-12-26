// SPDX-License-Identifier: GPL-3.0-only

//! Settings, shortcuts and startup choices in windows that show spaces of more than one profile.

use super::*;
use crate::profiles::Profiles;
use crate::storage::Paths;
use crate::tab::TabSection;
use elaris_core::context::ProfileId;
use elaris_core::keybindings::Chord;
use elaris_core::settings::Settings;
use elaris_ui::Mods;
use std::sync::Arc;

/// Two profiles, and a window on a space of the default one that also has a space of the other.
struct Desk {
    root: tempfile::TempDir,
    host: Arc<Profiles>,
    state: AppState,
    work: ProfileId,
    personal: elaris_session::spaces::SpaceId,
    office: elaris_session::spaces::SpaceId,
}

impl Desk {
    fn new() -> Self {
        let root = tempfile::tempdir().unwrap();
        let host = crate::profiles::host(Paths::for_profile_root(root.path())).unwrap();
        let work = host.create("Work").unwrap();
        let mut state = AppState::new(None);
        state.represent_profile(work.raw()).unwrap();
        let personal = state.browser.active_space();
        let office = state
            .browser
            .create_space("Office", None, None, work)
            .unwrap();
        state.switch_space(personal, &mut Tx::default());
        state.follow_space_profile();
        assert_eq!(state.window_profile(), ProfileId::DEFAULT);
        Self {
            root,
            host,
            state,
            work,
            personal,
            office,
        }
    }

    fn show(&mut self, space: elaris_session::spaces::SpaceId) {
        self.state.switch_space(space, &mut Tx::default());
        self.state.follow_space_profile();
    }

    fn settings(&self, profile: ProfileId) -> Settings {
        let services = self.host.services(profile).unwrap();
        services.shared().settings(Settings::default()).0
    }

    fn change_settings(&self, profile: ProfileId, change: impl FnOnce(&mut Settings)) {
        let mut settings = self.settings(profile);
        change(&mut settings);
        let services = self.host.services(profile).unwrap();
        services.shared().publish_settings(&settings);
    }

    /// What `profile`'s configuration file says once every change is written.
    fn config(&self, profile: ProfileId) -> String {
        let services = self.host.services(profile).unwrap();
        services.storage().flush_on_close().unwrap();
        std::fs::read_to_string(&services.paths().config_file).unwrap_or_default()
    }
}

impl Drop for Desk {
    fn drop(&mut self) {
        crate::app::unregister_window(self.state.window_id);
    }
}

fn undo_last_toast(state: &mut AppState) {
    let toast = state.toasts.shown.last().unwrap().id;
    crate::toast::Toasts::run_action(state, toast, &mut Tx::default());
}

#[test]
fn undoing_a_removed_link_rule_restores_it_to_the_profile_it_came_from() {
    let mut desk = Desk::new();
    let rules = [
        ("reports.invalid".to_owned(), "Office".to_owned()),
        ("*".to_owned(), String::new()),
    ];
    desk.state.settings.link_routes = rules.to_vec();
    desk.state.persist_routes();
    desk.state
        .remove_route("reports.invalid", &mut Tx::default());
    desk.show(desk.office);

    undo_last_toast(&mut desk.state);

    assert!(desk.state.settings.link_routes.is_empty());
    assert!(desk.settings(desk.work).link_routes.is_empty());
    assert_eq!(desk.settings(ProfileId::DEFAULT).link_routes, rules);
    assert!(!desk.config(desk.work).contains("reports.invalid"));
    assert!(desk.config(ProfileId::DEFAULT).contains("reports.invalid"));
    desk.show(desk.personal);
    assert_eq!(desk.state.settings.link_routes, rules);
}

#[test]
fn drafts_and_filters_of_one_profiles_settings_stay_out_of_the_next() {
    let mut desk = Desk::new();
    let state = &mut desk.state;
    state.site_filter.replace_text("example.com");
    state.route_editor.open = true;
    state.route_editor.input.replace_text("reports.invalid");
    state.search_engine_form.name.replace_text("Intranet");
    state.keyword_form.input.replace_text("in");
    state.toggle_recording(crate::shortcuts::Shortcut::DuplicateTab);
    state.settings_reset_confirm = true;

    desk.show(desk.office);

    let state = &desk.state;
    assert_eq!(state.window_profile(), desk.work);
    assert_eq!(state.site_filter.text, "");
    assert!(!state.route_editor.open);
    assert_eq!(state.route_editor.input.text, "");
    assert_eq!(state.search_engine_form.name.text, "");
    assert_eq!(state.keyword_form.input.text, "");
    assert_eq!(state.shortcut_recorder.recording, None);
    assert!(!state.settings_reset_confirm);
}

#[test]
fn the_startup_choice_is_one_setting_whichever_profile_is_on_screen() {
    let mut desk = Desk::new();
    desk.show(desk.office);

    desk.state.set_startup(StartupMode::BlankWindow);

    assert_eq!(
        desk.settings(ProfileId::DEFAULT).startup,
        StartupMode::BlankWindow
    );
    assert_eq!(
        desk.settings(desk.work).startup,
        StartupMode::RestoreSession
    );
    assert!(desk.config(ProfileId::DEFAULT).contains("mode = \"blank\""));
    assert!(!desk.config(desk.work).contains("mode = \"blank\""));
    desk.show(desk.personal);
    assert_eq!(desk.state.settings.startup, StartupMode::BlankWindow);
    // Choosing what another profile's own file happens to say still changes it.
    desk.show(desk.office);
    desk.state.set_startup(StartupMode::RestoreSession);
    assert_eq!(
        desk.settings(ProfileId::DEFAULT).startup,
        StartupMode::RestoreSession
    );
}

#[test]
fn extra_windows_restore_by_the_app_wide_startup_choice() {
    let mut desk = Desk::new();
    let mut saved = AppState::new(Some("https://page.example/"));
    let pin = saved.browser.open_tab("https://pin.example/").unwrap();
    saved
        .browser
        .move_tab_to(pin, TabSection::Pinned, 0)
        .unwrap();
    let session = saved.session_snapshot();
    crate::app::unregister_window(saved.window_id);
    desk.show(desk.office);
    for (app, work, tabs) in [
        (StartupMode::RestoreSession, StartupMode::BlankWindow, 2),
        (StartupMode::BlankWindow, StartupMode::RestoreSession, 1),
    ] {
        desk.change_settings(ProfileId::DEFAULT, |settings| settings.startup = app);
        desk.change_settings(desk.work, |settings| settings.startup = work);
        let window = desk.state.new_window_from_session(session.clone()).unwrap();
        let sections: Vec<_> = window
            .browser
            .tabs()
            .iter()
            .map(|tab| tab.section())
            .collect();
        assert!(sections.contains(&TabSection::Pinned));
        assert_eq!(sections.len(), tabs, "{app:?}");
        crate::app::unregister_window(window.window_id);
    }
}

fn press_h(state: &mut AppState) {
    let event = KeyEvent {
        key: Key::Command('h'),
        mods: Mods {
            cmd: true,
            ..Mods::default()
        },
    };
    assert!(crate::shortcuts::on_key(state, &event, &mut Tx::default()));
}

fn urls(state: &AppState) -> Vec<&str> {
    state
        .browser
        .tabs()
        .iter()
        .map(|tab| tab.url.as_str())
        .collect()
}

#[test]
fn each_window_answers_to_the_shortcuts_of_the_profile_it_shows() {
    const HISTORY: &str = "elaris://history";
    let mut desk = Desk::new();
    desk.change_settings(desk.work, |settings| {
        settings
            .keybindings
            .insert("duplicate_tab".into(), vec![Chord::new('h', false, false)]);
    });
    let mut tx = Tx::default();
    let mut other = AppState::new_window();
    crate::app::on_window_focus(&mut desk.state, true, &mut tx);
    desk.show(desk.office);
    desk.state
        .browser
        .open_tab("https://work.example/")
        .unwrap();

    press_h(&mut desk.state);
    let work_tabs = |state: &AppState| {
        let urls = urls(state).into_iter();
        urls.filter(|url| *url == "https://work.example/").count()
    };
    assert_eq!(work_tabs(&desk.state), 2);
    assert!(!urls(&desk.state).contains(&HISTORY));

    // Windows that open or move to another profile behind it leave its keys alone.
    let built = AppState::new_window();
    other.follow_keybindings();
    press_h(&mut desk.state);
    assert_eq!(work_tabs(&desk.state), 3);

    crate::app::on_window_focus(&mut desk.state, false, &mut tx);
    crate::app::on_window_focus(&mut other, true, &mut tx);
    press_h(&mut other);
    assert!(urls(&other).contains(&HISTORY));
    desk.state.follow_keybindings();
    assert!(crate::shortcuts::installed().is_empty());

    // Back in the first window, its own keys return, and leave again with the space.
    crate::app::on_window_focus(&mut other, false, &mut tx);
    crate::app::on_window_focus(&mut desk.state, true, &mut tx);
    assert!(crate::shortcuts::installed().contains_key("duplicate_tab"));
    desk.show(desk.personal);
    press_h(&mut desk.state);
    assert!(urls(&desk.state).contains(&HISTORY));
    for window in [built.window_id, other.window_id] {
        crate::app::unregister_window(window);
    }
}

/// Any window of a launch may be the one that starts the engine, which happens after the others
/// have been taken from the first.
#[test]
fn every_window_of_a_launch_agrees_on_the_default_profiles_session_cookies() {
    let mut desk = Desk::new();
    let work = desk.work;
    let mut save = |profile: ProfileId, url: &str| {
        let space = if profile == work {
            desk.office
        } else {
            desk.personal
        };
        let state = &mut desk.state;
        state.switch_space(space, &mut Tx::default());
        let tab = state
            .browser
            .restore_tab_into(url, "", true, TabSection::Regular, space, profile)
            .unwrap();
        let session = state.session_snapshot();
        state.browser.close_tab(tab);
        session
    };
    let office = save(work, "https://work.example/");
    let home = save(ProfileId::DEFAULT, "https://home.example/");
    let paths = Paths::for_profile_root(desk.root.path());
    let root = std::mem::replace(&mut desk.root, tempfile::tempdir().unwrap());
    drop(desk);
    for (windows, mode, start, expected) in [
        (vec![&office, &home], "restore", None, true),
        (vec![&home, &office], "restore", None, true),
        (vec![&office], "restore", None, false),
        (vec![&office, &home], "blank", None, false),
        (
            vec![&office, &home],
            "restore",
            Some("https://link.example/"),
            false,
        ),
    ] {
        let windows: Vec<_> = windows.into_iter().cloned().collect();
        std::fs::write(
            &paths.session_file,
            elaris_session::encode(&windows, true).unwrap(),
        )
        .unwrap();
        std::fs::write(
            &paths.config_file,
            format!("[startup]\nmode = \"{mode}\"\n"),
        )
        .unwrap();
        let host = crate::profiles::host(paths.clone()).unwrap();
        let opened = AppState::launch(host.services(ProfileId::DEFAULT).unwrap(), start);
        // One the user opens before the engine is up asks for the same.
        let extra = AppState::new_window();
        for window in opened.iter().chain([&extra]) {
            assert_eq!(
                window.restores_default_cookies(),
                expected,
                "{mode} {start:?} {:?}",
                urls(window)
            );
        }
        for window in opened.into_iter().chain([extra]) {
            crate::app::unregister_window(window.window_id);
        }
    }
    drop(root);
}
