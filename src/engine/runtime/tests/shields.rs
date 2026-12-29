// SPDX-License-Identifier: GPL-3.0-only

use super::*;
use crate::shields::{Service, Window};
use elaris_core::paths::Paths;
use elaris_core::profiles::ProfileRegistry;
use elaris_core::settings::ContentBlocking;
use std::fmt::Write;
use std::fs;
use std::os::unix::fs::{DirBuilderExt, MetadataExt};

/// Run the two launches in fresh processes so neither can use a live session's snapshot.
#[test]
#[ignore = "requires Ladybird and its helpers"]
fn shields_first_load() {
    const FIXTURE: &str = "ELARIS_TEST_SHIELDS_ROOT";
    let Some(root) = std::env::var_os(FIXTURE) else {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("profile");
        let lists = root.join("Shields");
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&lists)
            .unwrap();
        let mut rules = String::new();
        for index in 0..200_000 {
            writeln!(rules, "||ads{index}.example^$third-party").unwrap();
            if index % 4 == 0 {
                writeln!(rules, "site{index}.example##.ad{index}").unwrap();
            }
        }
        let header =
            serde_json::json!({"name":"test","subscription":false,"bytes":rules.len(),"skipped":0});
        fs::write(lists.join("list-test.rules"), format!("{header}\n{rules}")).unwrap();
        for launch in ["cold", "warm"] {
            let status = std::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "shields_first_load",
                    "--ignored",
                    "--nocapture",
                    "--test-threads=1",
                ])
                .env(FIXTURE, &root)
                .env("ELARIS_TEST_SHIELDS_LAUNCH", launch)
                .status()
                .unwrap();
            assert!(status.success());
        }
        return;
    };
    let registry = ProfileRegistry::open(Paths::for_profile_root(Path::new(&root))).unwrap();
    let lease = Arc::new(registry.acquire(ProfileId::DEFAULT).unwrap());
    let cache = lease.paths().application_dir.join("Shields/compiled");
    let previous = fs::metadata(&cache).ok().map(|meta| meta.ino());
    let service = Service::default();
    let mut config = ContentBlocking {
        lists: Default::default(),
        custom_filters: "||127.0.0.1^$document".into(),
        ..Default::default()
    };
    let mut window = Window::default();
    let mut ready = || {
        let deadline = Instant::now() + Duration::from_secs(30);
        while !service.poll(&mut window, &mut Vec::new()) {
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(1));
        }
    };
    let start = Instant::now();
    service.configure(lease.clone(), &config, false);
    let (mut runtime, _) = Runtime::start(lease.paths().profile_dir.clone(), None).unwrap();
    ready();
    let policy = |config: &ContentBlocking| {
        Command::Shields(ContextKey::DEFAULT, service.policy(config, false))
    };
    let tab = TabId::next();
    assert!(runtime.apply(policy(&config)).is_none());
    let open = Instant::now();
    assert!(
        runtime
            .apply(Command::Open(
                tab,
                bitmap_surface(),
                ViewContext::DEFAULT,
                60.0.into(),
                0
            ))
            .is_none()
    );
    eprintln!(
        "startup {:?}, engine open {:?}",
        start.elapsed(),
        open.elapsed()
    );
    let load = |runtime: &mut Runtime, expected: &str| {
        let address = std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap();
        let url = format!("http://{address}/blocked");
        runtime
            .views
            .get_mut(&tab)
            .unwrap()
            .view
            .load(&url)
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(15);
        loop {
            assert!(Instant::now() < deadline);
            runtime
                .ladybird
                .wait(Some(Duration::from_millis(5)))
                .unwrap();
            for update in runtime.handle_events() {
                if let Update::Tab(_, TabUpdate::LoadError(message)) = update {
                    assert_eq!(message, expected);
                    return;
                }
            }
        }
    };
    load(&mut runtime, "Elaris Shields blocked this page.");
    let launch = std::env::var("ELARIS_TEST_SHIELDS_LAUNCH").unwrap();
    eprintln!("{launch} first blocked request {:?}", start.elapsed());
    let saved = |previous: Option<u64>| {
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            if let Ok(meta) = fs::metadata(&cache)
                && previous != Some(meta.ino())
            {
                return meta.ino();
            }
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(1));
        }
    };
    let snapshot = saved(None);
    if launch == "warm" {
        assert_eq!(
            previous,
            Some(snapshot),
            "unchanged rules should reuse the file"
        );
        config.custom_filters = "||other.example^".into();
        let refresh = Instant::now();
        service.configure(lease, &config, false);
        ready();
        let apply = Instant::now();
        assert!(runtime.apply(policy(&config)).is_none());
        eprintln!(
            "refresh {:?}, engine apply {:?}",
            refresh.elapsed(),
            apply.elapsed()
        );
        load(&mut runtime, "This page could not be loaded.");
        saved(Some(snapshot));
    }
    runtime.close();
}
