// SPDX-License-Identifier: GPL-3.0-only

use super::{
    Arc, CString, ContentBlocking, Job, Mutex, ProfileLease, Published, Rules, manager::Manager,
    mpsc,
};
use elaris_core::context::ProfileId;
use std::sync::OnceLock;
use std::time::Duration;

type State = Arc<Mutex<Published>>;

pub(super) fn publish(
    state: &State,
    status: String,
    manager: Option<&Manager>,
    rules: Option<Rules>,
    configured: bool,
) {
    let mut current = state.lock().unwrap();
    if configured {
        current.configuring -= 1;
    }
    current.status = status;
    if let Some(manager) = manager {
        current.lists = manager.lists();
    }
    if let Some(rules) = rules {
        if let Err(new) = current.rules.set(Ok(rules)) {
            current.rules = Arc::new(OnceLock::from(new));
        }
    } else if manager.is_none() && current.rules.get().is_none() {
        let _ = current.rules.set(Err("Cannot open filter lists"));
    }
    current.revision += 1;
    drop(current);
    crate::engine::wake_all_windows();
}

fn install(
    manager: &mut Manager,
    config: &ContentBlocking,
    state: &State,
    failed: usize,
    configured: bool,
) {
    let mut rules = manager.cached(&config.lists, config.aggressive);
    let mut skipped = manager.skipped();
    if !config.custom_filters.trim().is_empty() {
        match elaris_core::shields::prepare_rules(&config.custom_filters) {
            Ok(manual) => {
                rules.push('\n');
                rules.push_str(&manual.rules);
                skipped += manual.skipped;
            }
            Err(_) => skipped += config.custom_filters.lines().count(),
        }
    }
    let mut status = if failed > 0 {
        format!("{failed} updates failed. Using saved copies where available.")
    } else if rules.trim().is_empty() {
        "No active rules".into()
    } else {
        format!(
            "{} rules · Updates daily",
            rules.lines().filter(|l| !l.is_empty()).count()
        )
    };
    if skipped != 0 {
        status.push_str(&format!(" · {skipped} unsupported lines skipped"));
    }
    let previous = state.lock().unwrap().rules.clone();
    let changed = previous
        .get()
        .and_then(|r| r.as_ref().ok())
        .is_none_or(|old| old.to_bytes() != rules.as_bytes());
    if changed {
        manager.prepare(CString::new(rules).expect("validated rules"), |rules| {
            publish(state, status, Some(manager), Some(rules), configured);
        });
    } else {
        publish(state, status, Some(manager), None, configured);
    }
}

fn open(lease: &ProfileLease, private: bool) -> Result<Manager, String> {
    let paths = lease.paths();
    let root = paths.application_dir.join("Shields");
    if private {
        return Manager::read_only(&root);
    }
    let settings = paths.profile_dir.join("config/Settings.json");
    let lists = paths.profile_dir.join("data/ContentBlocking/Lists");
    Manager::open(
        &root,
        (lease.id() == ProfileId::DEFAULT).then_some((&settings, &lists)),
    )
}

fn finish_configuration(state: &State) {
    let mut current = state.lock().unwrap();
    current.configuring -= 1;
    current.revision += 1;
    drop(current);
    crate::engine::wake_all_windows();
}

pub(super) fn run(lease: Arc<ProfileLease>, receiver: mpsc::Receiver<Job>, state: State) {
    let mut pending = None;
    let mut current = None;
    let mut config = ContentBlocking::default();
    let mut read_only = true;
    loop {
        let next = pending
            .take()
            .map(Ok)
            .unwrap_or_else(|| receiver.recv_timeout(Duration::from_secs(3600)));
        let configured = matches!(next, Ok(Job::Configure(..)));
        let mut force = false;
        let mut rebuild = true;
        let mutation = match next {
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
            Err(mpsc::RecvTimeoutError::Timeout) => {
                rebuild = false;
                None
            }
            Ok(Job::Configure(mut new, private)) => {
                if private && !read_only {
                    finish_configuration(&state);
                    continue;
                }
                new.disabled_sites.clear();
                rebuild = current.is_none() || new != config || (read_only && !private);
                config = new;
                if current.is_none() || (read_only && !private) {
                    read_only = private;
                    match open(&lease, private) {
                        Ok(manager) => current = Some(manager),
                        Err(_) => {
                            current = None;
                            publish(&state, "Cannot open filter lists".into(), None, None, true);
                            continue;
                        }
                    }
                }
                None
            }
            #[cfg(all(test, feature = "ladybird-bridge"))]
            Ok(Job::Barrier(done)) => {
                let _ = done.send(());
                continue;
            }
            Ok(Job::Refresh) => {
                force = true;
                rebuild = false;
                None
            }
            Ok(job) => Some(job),
        };
        let Some(manager) = current.as_mut() else {
            continue;
        };
        if let Some(job) = mutation {
            if read_only {
                continue;
            }
            publish(&state, "Updating filter lists…".into(), None, None, false);
            let result = match job {
                Job::Subscribe(url) => manager.subscribe(&url),
                Job::Import(name, rules) => manager.import(&name, &rules),
                Job::Remove(id) => manager.remove(&id),
                Job::Update(id) => manager.update(&id),
                _ => unreachable!(),
            };
            if let Err(error) = result {
                publish(&state, error, None, None, false);
                continue;
            }
        }
        if rebuild {
            install(manager, &config, &state, 0, configured);
        } else if configured {
            finish_configuration(&state);
        }
        if !config.enabled || read_only {
            continue;
        }
        if force {
            publish(&state, "Checking for updates…".into(), None, None, false);
        }
        let mut closed = false;
        let result = manager.refresh(&config.lists, config.aggressive, force, || {
            match receiver.try_recv() {
                Ok(job) => pending = Some(job),
                Err(mpsc::TryRecvError::Disconnected) => closed = true,
                Err(mpsc::TryRecvError::Empty) => {}
            }
            closed || pending.is_some()
        });
        if closed {
            break;
        }
        if result.changed || result.failed != 0 || force {
            install(manager, &config, &state, result.failed, false);
        }
    }
}
