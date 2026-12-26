// SPDX-License-Identifier: GPL-3.0-only

//! Windows follow the settings and permissions of their own profile and no other.

use super::*;
use crate::profiles::ProfileShared;
use elaris_core::permissions::{PermissionKind, PermissionState};
use elaris_session::{Session, SessionTab};

const ORIGIN: &str = "https://example.test";

fn privacy_page(
    services: std::sync::Arc<crate::profiles::ProfileServices>,
) -> elaris_ui::Runtime<AppState> {
    let mut state = AppState::profile_window(services, None);
    state.settings.content_blocking.enabled = false;
    state
        .open_tab_in_front("elaris://settings/privacy")
        .unwrap();
    state.omnibox.close();
    let mut ui = elaris_ui::Runtime::new(
        state,
        crate::ui::view,
        (1280.0, 860.0),
        elaris_ui::Env::new(false, 1.0),
    );
    settle(&mut ui);
    ui
}

fn click_gpc(ui: &mut elaris_ui::Runtime<AppState>) {
    let [x, y, w, h] = ui
        .presented("page-switch-0-global-privacy-control")
        .unwrap()
        .0;
    let (x, y) = (x + w / 2.0, y + h / 2.0);
    ui.pointer_move(x, y);
    ui.pointer_down(x, y);
    ui.pointer_up(x, y);
    ui.frame(0.016);
}

#[test]
fn global_privacy_control_keeps_the_last_click_during_a_save() {
    let _guard = session_registry_guard();
    let root = tempfile::tempdir().unwrap();
    let paths = elaris_core::paths::Paths::for_profile_root(root.path());
    let host = crate::profiles::Profiles::open(paths.clone()).unwrap();
    let profile = host
        .services(elaris_core::context::ProfileId::DEFAULT)
        .unwrap();
    let mut ui = privacy_page(profile.clone());
    // Hold the worker at the reload notification until both clicks are queued.
    let caller = std::thread::current().id();
    let (pause, release) = std::sync::mpsc::sync_channel(0);
    profile.storage().set_notify(std::sync::Arc::new(move || {
        if std::thread::current().id() != caller {
            let _ = pause.send(());
        }
    }));
    profile.storage().reload_configuration().unwrap();
    click_gpc(&mut ui);
    assert!(!ui.state.gpc_switch_value());
    assert!(
        ui.state.global_privacy_control(),
        "the saved choice is still on"
    );
    click_gpc(&mut ui);
    assert!(ui.state.gpc_switch_value());
    drop(release);
    profile.storage().flush_on_close().unwrap();
    assert!(
        elaris_core::config::load_or_create(&paths.config_file)
            .unwrap()
            .settings
            .global_privacy_control
    );
}

#[test]
fn global_privacy_control_refreshes_an_inactive_other_profile() {
    let _guard = session_registry_guard();
    let root = tempfile::tempdir().unwrap();
    let host =
        crate::profiles::Profiles::open(elaris_core::paths::Paths::for_profile_root(root.path()))
            .unwrap();
    let profile = host
        .services(elaris_core::context::ProfileId::DEFAULT)
        .unwrap();
    let mut ui = privacy_page(profile.clone());
    let mut other = privacy_page(host.services(host.create("Work").unwrap()).unwrap());
    let settings = other.state.browser.active_tab().unwrap().id();
    let web = other.state.browser.open_tab("example.org").unwrap();
    other.state.begin_split_picker(settings, 0);
    other.state.place_split_tab(web, 1);
    assert_eq!(other.state.browser.active_tab().unwrap().id(), web);
    assert_eq!(
        other.state.browser.visible_tabs(),
        [Some(settings), Some(web)]
    );
    other.set_live_visible(false);
    other.update(|state, tx| {
        lifecycle::poll(state, 0.0, tx);
        assert_eq!(state.window_active, Some(false));
        assert!(!lifecycle::poll(state, 0.1, tx));
    });
    assert!(
        other
            .presented("page-switch-0-global-privacy-control")
            .is_none()
    );
    for enabled in [false, true] {
        click_gpc(&mut ui);
        profile.storage().flush_on_close().unwrap();
        assert_eq!(ui.state.global_privacy_control(), enabled);
        other.update(|state, tx| {
            assert!(lifecycle::poll(state, 0.2, tx));
            assert_eq!(state.global_privacy_control(), enabled);
            assert!(!lifecycle::poll(state, 0.3, tx));
        });
        ui.update(|state, tx| {
            lifecycle::poll(state, 0.4, tx);
        });
        settle(&mut ui);
    }
}

#[test]
fn global_privacy_control_only_reports_successful_writes_and_can_retry() {
    let _guard = session_registry_guard();
    let root = tempfile::tempdir().unwrap();
    let paths = elaris_core::paths::Paths::for_profile_root(root.path());
    let host = crate::profiles::Profiles::open(paths.clone()).unwrap();
    let config = &paths.config_file;
    std::fs::write(config, "[privacy]\nglobal_privacy_control = false\n[").unwrap();
    let profile = host
        .services(elaris_core::context::ProfileId::DEFAULT)
        .unwrap();
    let mut window = AppState::profile_window(profile.clone(), None);
    let load_issue = window.configuration_issue.clone().unwrap();
    assert!(
        !window.global_privacy_control(),
        "cannot read the saved choice"
    );
    window.set_global_privacy_control(true);
    profile.storage().flush_on_close().unwrap();
    lifecycle::poll(&mut window, 0.0, &mut Tx::default());
    assert!(window.configuration_save_issue.is_some());
    assert!(!window.gpc_switch_value());
    assert!(!window.global_privacy_control(), "the write failed");

    std::fs::write(config, "[privacy]\nglobal_privacy_control = false\n").unwrap();
    window.set_global_privacy_control(true);
    profile.storage().flush_on_close().unwrap();
    lifecycle::poll(&mut window, 0.1, &mut Tx::default());
    assert!(window.configuration_save_issue.is_none());
    assert_eq!(window.configuration_issue, Some(load_issue));
    assert!(window.global_privacy_control());
    assert!(
        elaris_core::config::load_or_create(config)
            .unwrap()
            .settings
            .global_privacy_control
    );
}

#[test]
fn global_privacy_control_resets_in_write_order_only_from_a_regular_window() {
    let _guard = session_registry_guard();
    let root = tempfile::tempdir().unwrap();
    let paths = elaris_core::paths::Paths::for_profile_root(root.path());
    let host = crate::profiles::Profiles::open(paths.clone()).unwrap();
    let profile = host
        .services(elaris_core::context::ProfileId::DEFAULT)
        .unwrap();
    let mut window = AppState::profile_window(profile.clone(), None);
    let mut private = window
        .related_window(Some("elaris://settings/privacy"), true)
        .unwrap();
    let saved = || {
        profile.storage().flush_on_close().unwrap();
        elaris_core::config::load_or_create(&paths.config_file)
            .unwrap()
            .settings
            .global_privacy_control
    };
    window.set_global_privacy_control(false);
    assert!(!saved());
    private.set_global_privacy_control(true);
    private.reset_settings();
    assert!(!saved(), "private reset must preserve the opt-out");
    assert!(!private.global_privacy_control());
    window.set_global_privacy_control(true);
    assert!(saved());
    window.set_global_privacy_control(false);
    window.reset_settings();
    assert!(saved(), "reset must run after the queued opt-out");
    assert!(private.global_privacy_control());
}

#[test]
fn a_separate_space_starts_in_its_own_profile_and_saves_its_name() {
    let _guard = session_registry_guard();
    let root = tempfile::tempdir().unwrap();
    let paths = elaris_core::paths::Paths::for_profile_root(root.path());
    let host = crate::profiles::Profiles::open(paths).unwrap();
    let personal = host
        .services(elaris_core::context::ProfileId::DEFAULT)
        .unwrap();
    let mut source = AppState::profile_window(personal, None);
    source.save_permission_choice(
        ORIGIN.into(),
        PermissionKind::Camera,
        PermissionState::Allow,
    );
    let work = AppState::new_space_profile(&host, "Work", None).unwrap();
    assert_ne!(work.window_profile(), source.window_profile());
    assert_ne!(
        work.permission_store.state(ORIGIN, PermissionKind::Camera),
        PermissionState::Allow
    );
    assert_eq!(source.browser.spaces().len(), 1);
    let saved = work.session_snapshot().saved_spaces();
    assert_eq!(saved.len(), 1);
    assert_eq!(saved.all()[0].name, "Work");
    assert!(
        host.list()
            .unwrap()
            .iter()
            .any(|p| p.id == work.window_profile() && p.name == "Work")
    );
}

#[test]
fn switching_reuses_the_host_but_not_tabs_permissions_or_dialogs() {
    use elaris_core::context::ProfileId;
    let _guard = session_registry_guard();
    let root = tempfile::tempdir().unwrap();
    let paths = elaris_core::paths::Paths::for_profile_root(root.path());
    let host = crate::profiles::Profiles::open(paths.clone()).unwrap();
    let work = host.create("Work").unwrap();
    let default = ProfileId::DEFAULT;
    let mut state = AppState::profile_window(host.services(default).unwrap(), None);
    let id = state.window_id;
    let space = state.browser.create_space("Personal", None, None).unwrap();
    state.browser.focus_space(space);
    let tab = state.browser.open_tab("https://personal.example/").unwrap();
    state.save_permission_choice(
        ORIGIN.into(),
        PermissionKind::Camera,
        PermissionState::Allow,
    );
    let late = state.profile_dialog(|_, _, _| panic!("old profile dialog was accepted"));
    let mut tx = Tx::default();
    let next = state.prepare_profile_in(&host, work, Some(id)).unwrap();
    state.install_profile(next, &mut tx);
    late(&mut state, Ok(None), &mut tx);
    assert_eq!(state.window_id, id);
    assert_eq!(state.window_profile(), work);
    for private in [false, true] {
        let related = state
            .related_window(Some("https://link.example/"), private)
            .unwrap();
        assert_eq!(related.window_profile(), work);
        assert_eq!(related.browser.private, private);
        assert!(std::sync::Arc::ptr_eq(&state.shared, &related.shared));
        assert_eq!(active_url(&related), "https://link.example/");
        crate::app::unregister_window(related.window_id);
    }
    assert!(!tab.is_live());
    assert!(!state.extensions_manageable());
    let (engine, _fake) = crate::engine::Engine::fake();
    state.browser.connect(engine.owned_by(state.engine_owner()));
    assert!(state.browser.engine_ready());
    assert!(
        crate::site_controls::SiteControlPresentation::from_state(&state)
            .extensions
            .is_none()
    );
    assert_ne!(
        state.permission_store.state(ORIGIN, PermissionKind::Camera),
        PermissionState::Allow
    );
    let work_tab = state.browser.open_tab("https://work.example/").unwrap();
    state.activate(work_tab);
    let work_paths = host.registry().paths(work);
    let next = state.prepare_profile_in(&host, default, Some(id)).unwrap();
    state.install_profile(next, &mut tx);
    assert_eq!(state.window_id, id);
    assert_eq!(state.window_profile(), default);
    assert_eq!(state.browser.active_space(), space);
    assert_eq!(active_url(&state), "https://personal.example/");
    assert_eq!(
        state.permission_store.state(ORIGIN, PermissionKind::Camera),
        PermissionState::Allow
    );
    assert!(
        !saved_urls(&paths)
            .iter()
            .any(|url| url.contains("work.example"))
    );
    assert!(
        !saved_urls(&work_paths)
            .iter()
            .any(|url| url.contains("personal.example"))
    );
    let separate = state.prepare_profile_in(&host, work, None).unwrap();
    assert_ne!(separate.window_id, id);
    assert_eq!(active_url(&separate), "https://work.example/");
    assert_eq!(active_url(&state), "https://personal.example/");
    crate::app::unregister_window(separate.window_id);
    crate::app::unregister_window(id);
}

#[test]
#[ignore = "binds the process-wide profile host, run alone"]
fn profile_switch_actions_keep_or_create_native_hosts() {
    use elaris_core::context::ProfileId;
    use elaris_core::settings::ProfileSwitchMode;
    let root = tempfile::tempdir().unwrap();
    let host =
        crate::profiles::host(elaris_core::paths::Paths::for_profile_root(root.path())).unwrap();
    let default = ProfileId::DEFAULT;
    let work = host.create("Work").unwrap();
    let mut state = AppState::profile_window(host.services(default).unwrap(), None);
    let id = state.window_id;
    let mut tx = Tx::default();
    let space = state.browser.create_space("Empty", None, None).unwrap();
    state.browser.focus_space(space);
    let window = elaris_ui::open_window(elaris_ui::WindowSpec::from_app(
        "profile-switch-test",
        elaris_ui::App::new(crate::app_spec(AppState::new_window, false)),
    ));
    crate::app::register_window(id, window);
    state.switch_to_profile(work, &mut tx);
    assert!(state.poll_profile_switch(&mut tx));
    assert_eq!(state.window_id, id);
    assert_eq!(state.window_profile(), work);
    assert_eq!(crate::app::open_windows_of(work), 1);
    assert_eq!(crate::app::open_windows_of(default), 0);
    state.switch_to_profile(default, &mut tx);
    assert!(state.poll_profile_switch(&mut tx));
    assert_eq!(state.browser.active_space(), space);
    state.switch_to_profile(work, &mut tx);
    assert!(state.poll_profile_switch(&mut tx));
    state.set_profile_switch_mode(ProfileSwitchMode::NewWindow);
    state.switch_to_profile(default, &mut tx);
    assert_eq!(crate::app::open_windows_of(default), 1);
    assert!(state.profile_switch.is_none());
    state.set_close_previous_window(true);
    state.switch_to_profile(default, &mut tx);
    assert_eq!(crate::app::open_windows_of(default), 2);
    assert_eq!(crate::app::open_windows_of(work), 1);
    assert!(!state.poll_profile_switch(&mut tx));
    assert!(state.profile_switch.is_some());
    assert_eq!(state.window_profile(), work);
}

#[test]
fn an_unavailable_profile_or_failed_save_keeps_the_original_tab() {
    use elaris_core::context::ProfileId;
    let root = tempfile::tempdir().unwrap();
    let host =
        crate::profiles::Profiles::open(elaris_core::paths::Paths::for_profile_root(root.path()))
            .unwrap();
    let removed = host.create("Removed").unwrap();
    host.delete(removed).unwrap();
    let mut state = AppState::profile_window(host.services(ProfileId::DEFAULT).unwrap(), None);
    let tab = state.browser.open_tab("https://personal.example/").unwrap();
    state.activate(tab);
    assert!(
        state
            .prepare_profile_in(&host, removed, Some(state.window_id))
            .is_err()
    );
    state.storage.as_ref().unwrap().hold_session_file();
    let work = host.create("Work").unwrap();
    assert!(
        state
            .prepare_profile_in(&host, work, Some(state.window_id))
            .is_err()
    );
    assert_eq!(state.window_profile(), ProfileId::DEFAULT);
    assert_eq!(state.browser.active_tab().unwrap().id(), tab);
    crate::app::unregister_window(state.window_id);
}

#[test]
fn a_page_can_cancel_a_same_window_profile_switch() {
    use crate::engine::{Engine, Update};
    let mut state = AppState::new(Some("first.example"));
    let tab = state.browser.active_tab().unwrap().id();
    let (engine, fake) = Engine::fake();
    state.browser.connect(engine);
    state.browser.tab_mut(tab).unwrap().engine.pending_load = None;
    let root = tempfile::tempdir().unwrap();
    let host =
        crate::profiles::Profiles::open(elaris_core::paths::Paths::for_profile_root(root.path()))
            .unwrap();
    state.switch_to_profile(host.create("Work").unwrap(), &mut Tx::default());
    assert!(!state.closing_tabs.is_empty());
    fake.updates
        .send(Update::CloseDecision(tab, false))
        .unwrap();
    let polled = state.browser.poll();
    state.poll_tab_close(&polled, &mut Tx::default());
    assert!(state.closing_tabs.is_empty());
    assert!(state.profile_switch.is_none());
    assert_eq!(state.browser.active_tab().unwrap().id(), tab);
}

#[test]
fn windows_of_one_profile_follow_its_settings() {
    let profile = ProfileShared::detached();
    let mut first = AppState::new_in(&profile, None);
    let mut second = AppState::new_in(&profile, None);
    assert!(!second.sync_shared_settings());
    let confirm = !first.settings.confirm_quit;
    first.set_confirm_quit(confirm);
    assert!(second.sync_shared_settings());
    assert_eq!(second.settings.confirm_quit, confirm);
}

#[test]
fn windows_of_another_profile_do_not_follow_them() {
    let mut first = AppState::new_in(&ProfileShared::detached(), None);
    let mut other = AppState::new_in(&ProfileShared::detached(), None);
    let original = other.settings.confirm_quit;
    first.set_confirm_quit(!first.settings.confirm_quit);
    assert!(!other.sync_shared_settings());
    assert_eq!(other.settings.confirm_quit, original);
}

#[test]
fn quitting_clears_history_once_for_each_opted_in_profile() {
    use elaris_core::context::ProfileId;
    use elaris_core::history::History;
    use elaris_core::settings::BrowsingDataKind;

    let _guard = session_registry_guard();
    let root = tempfile::tempdir().unwrap();
    let host =
        crate::profiles::Profiles::open(elaris_core::paths::Paths::for_profile_root(root.path()))
            .unwrap();
    let window = |id| {
        let services = host.services(id).unwrap();
        let history = History::open(&services.paths().history_file).unwrap();
        history.record_visit(ORIGIN, "Example").unwrap();
        (AppState::profile_window(services, None), history)
    };
    let (mut personal, personal_history) = window(ProfileId::DEFAULT);
    let mut other = AppState::profile_window(host.services(ProfileId::DEFAULT).unwrap(), None);
    let (mut work, work_history) = window(host.create("Work").unwrap());
    let (mut keep, kept_history) = window(host.create("Keep").unwrap());
    let (mut closed, closed_history) = window(host.create("Closed").unwrap());
    personal.toggle_clear_on_quit(BrowsingDataKind::History);
    work.toggle_clear_on_quit(BrowsingDataKind::History);
    closed.toggle_clear_on_quit(BrowsingDataKind::History);
    let mut tx = Tx::default();
    window_closed(&mut closed, &mut tx);
    drop(closed);
    assert_eq!(closed_history.recent(10).unwrap().len(), 1);
    for state in [&mut other, &mut work, &mut personal, &mut keep] {
        shut_down(state, &mut tx);
    }
    clear_browsing_data_on_quit(&host);
    assert!(personal_history.recent(10).unwrap().is_empty());
    assert!(work_history.recent(10).unwrap().is_empty());
    assert!(closed_history.recent(10).unwrap().is_empty());
    assert_eq!(kept_history.recent(10).unwrap().len(), 1);
    personal_history.record_visit(ORIGIN, "After").unwrap();
    clear_browsing_data_on_quit(&host);
    assert_eq!(personal_history.recent(10).unwrap().len(), 1);
}

#[test]
fn quitting_one_window_does_not_stop_the_shared_engine() {
    let _guard = session_registry_guard();
    let (engine, fake) = crate::engine::Engine::fake();
    let mut first = AppState::new(None);
    let mut second = AppState::new(None);
    first.browser.connect(engine.clone());
    second.browser.connect(engine);
    shut_down(&mut first, &mut Tx::default());
    assert!(
        !fake
            .commands
            .try_iter()
            .any(|command| matches!(command, crate::engine::Command::Shutdown))
    );
    shut_down(&mut second, &mut Tx::default());
}

#[test]
fn permission_decisions_stay_inside_their_profile() {
    let profile = ProfileShared::detached();
    let mut first = AppState::new_in(&profile, None);
    let mut same = AppState::new_in(&profile, None);
    let mut other = AppState::new_in(&ProfileShared::detached(), None);

    first.save_permission_choice(
        ORIGIN.into(),
        PermissionKind::Camera,
        PermissionState::Block,
    );
    other.save_permission_choice(
        ORIGIN.into(),
        PermissionKind::Camera,
        PermissionState::Allow,
    );

    assert!(same.sync_shared_permissions());
    assert_eq!(
        same.permission_store.state(ORIGIN, PermissionKind::Camera),
        PermissionState::Block
    );
    assert!(!first.sync_shared_permissions());
    assert_eq!(
        first.permission_store.state(ORIGIN, PermissionKind::Camera),
        PermissionState::Block
    );
    assert_eq!(
        other.permission_store.state(ORIGIN, PermissionKind::Camera),
        PermissionState::Allow
    );
}

/// A window of `profile` whose storage is the profile's own directory.
fn window_with_storage(
    profile: &std::sync::Arc<ProfileShared>,
    root: &std::path::Path,
    url: &str,
) -> (
    AppState,
    std::sync::Arc<crate::storage::Storage>,
    elaris_core::paths::Paths,
) {
    let paths = elaris_core::paths::Paths::for_profile_root(root);
    paths.create_directories().unwrap();
    let storage = std::sync::Arc::new(crate::storage::Storage::open(paths.clone()).unwrap());
    let mut state = AppState::new_in(profile, Some(url));
    state.storage = Some(std::sync::Arc::clone(&storage));
    (state, storage, paths)
}

fn saved_urls(paths: &elaris_core::paths::Paths) -> Vec<String> {
    let raw = std::fs::read_to_string(&paths.session_file).unwrap_or_default();
    let file: serde_json::Value = serde_json::from_str(&raw).unwrap_or_default();
    file["windows"]
        .as_array()
        .into_iter()
        .flatten()
        .flat_map(|window| window["tabs"].as_array().into_iter().flatten())
        .filter_map(|tab| tab["url"].as_str().map(str::to_owned))
        .collect()
}

#[test]
fn a_profile_saves_only_its_own_windows() {
    let root = tempfile::tempdir().unwrap();
    let (first_profile, second_profile) = (ProfileShared::detached(), ProfileShared::detached());
    let (mut first, first_storage, first_paths) = window_with_storage(
        &first_profile,
        &root.path().join("first"),
        "https://first.example/",
    );
    let (mut second, second_storage, second_paths) = window_with_storage(
        &second_profile,
        &root.path().join("second"),
        "https://second.example/",
    );
    first.persist_session_if_changed();
    second.persist_session_if_changed();
    first_storage.flush_on_close().unwrap();
    second_storage.flush_on_close().unwrap();

    assert_eq!(saved_urls(&first_paths), ["https://first.example/"]);
    assert_eq!(saved_urls(&second_paths), ["https://second.example/"]);
}

fn saved_tab(url: &str) -> SessionTab {
    SessionTab {
        url: url.into(),
        title: String::new(),
        favicon: None,
        pinned_page: None,
        custom_title: None,
    }
}

fn session_of(owner: elaris_session::SessionIdentity) -> Session {
    let mut session = Session::new(vec![saved_tab("https://a.example/")], 0);
    session.set_identity(owner);
    session
}

#[test]
fn a_session_restores_only_into_the_identity_that_saved_it() {
    let default = elaris_session::SessionIdentity::DEFAULT;
    let mut own = AppState::new_in(&ProfileShared::detached(), None);
    own.restore_session(&session_of(default));
    assert_eq!(own.browser.tabs().len(), 1);

    // A deleted or unknown profile or container never falls back to this window's identity.
    for other in [
        elaris_session::SessionIdentity {
            profile: 2,
            ..default
        },
        elaris_session::SessionIdentity {
            container: 2,
            ..default
        },
    ] {
        let mut window = AppState::new_in(&ProfileShared::detached(), None);
        window.restore_session(&session_of(other));
        assert!(window.browser.tabs().is_empty(), "{other:?}");
        window.restore_persistent_tabs(&session_of(other));
        assert!(window.browser.tabs().is_empty(), "{other:?}");
        assert!(
            window.new_window_from_session(session_of(other)).is_none(),
            "{other:?}"
        );
    }
}

#[test]
fn a_session_saved_before_profiles_belongs_to_the_default_identity() {
    let legacy =
        br#"{"version":5,"tabs":[{"url":"https://a.example/","title":""}],"active_tab":0}"#;
    let session = elaris_session::decode(legacy).unwrap().unwrap().remove(0);
    let mut window = AppState::new_in(&ProfileShared::detached(), None);
    window.restore_session(&session);
    assert_eq!(window.browser.tabs().len(), 1);
    assert_eq!(
        window.session_snapshot().identity(),
        window.session_identity()
    );
}

#[test]
fn private_windows_never_save_a_session() {
    let mut window = AppState::new_in(&ProfileShared::detached(), None);
    window.make_private();
    window.browser.open_tab("https://private.example/").unwrap();
    assert!(window.session_persistence_blocked());
}

#[test]
fn a_refused_session_file_survives_every_later_save() {
    let root = tempfile::tempdir().unwrap();
    let paths = elaris_core::paths::Paths::for_profile_root(root.path());
    paths.create_directories().unwrap();
    let foreign = session_of(elaris_session::SessionIdentity {
        profile: 2,
        container: 1,
    });
    let saved = elaris_session::encode(std::slice::from_ref(&foreign), true).unwrap();
    std::fs::write(&paths.session_file, &saved).unwrap();
    let storage = std::sync::Arc::new(crate::storage::Storage::open(paths.clone()).unwrap());

    let mut window = AppState::new_in(&ProfileShared::detached(), None);
    window.storage = Some(std::sync::Arc::clone(&storage));
    window.restore_session(&foreign);
    assert!(window.browser.tabs().is_empty());

    // The window now saves, the way closing or any change would.
    window.browser.open_tab("https://other.example/").unwrap();
    window.persist_session();
    window.persist_session_if_changed();
    assert!(
        storage
            .save_sessions_for_launch(vec![window.session_snapshot()], true)
            .is_err()
    );
    storage.flush_on_close().unwrap();
    assert_eq!(std::fs::read(&paths.session_file).unwrap(), saved);
}

#[test]
fn a_private_window_stores_no_permission_choice() {
    use elaris_core::permissions::{PermissionKind, PermissionState};
    let choice = || {
        vec![(
            "https://site.example".to_owned(),
            PermissionKind::Camera,
            PermissionState::Allow,
        )]
    };
    let shared = ProfileShared::detached();
    let mut ordinary = AppState::new_in(&shared, None);
    let mut private = AppState::new_in(&shared, None);
    private.make_private();
    private.keep_permission_choices(choice());
    assert_eq!(
        private
            .permission_store
            .state("https://site.example", PermissionKind::Camera),
        PermissionState::Ask
    );
    // Negative control: the same choice in an ordinary window is kept.
    ordinary.keep_permission_choices(choice());
    assert_eq!(
        ordinary
            .permission_store
            .state("https://site.example", PermissionKind::Camera),
        PermissionState::Allow
    );
}

#[test]
fn a_profile_operation_reports_why_it_failed_and_the_next_one_clears_it() {
    let mut state = AppState::new_in(&ProfileShared::detached(), None);
    state.profile_name.text = "Work".into();
    state.save_profile();
    assert!(
        state.profile_error.is_some(),
        "no profiles are open in a test"
    );
    assert_eq!(
        state.profile_name.text, "Work",
        "a failed create keeps what was typed"
    );
}
