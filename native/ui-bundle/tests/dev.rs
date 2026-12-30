//! The development server and a device, talking over a real socket.
#![cfg(feature = "cli")]

use std::path::Path;
use std::time::Duration;
use tavcode_ui_bundle::dev::{DevEvent, DevServer, DevTarget, ServerOptions};
use tavcode_ui_bundle::*;
use tempfile::TempDir;

fn copy(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.path().is_dir() { copy(&entry.path(), &target) } else { drop(std::fs::copy(entry.path(), target)) }
    }
}

fn bundle() -> TempDir {
    let dir = tempfile::tempdir().unwrap();
    copy(&Path::new(env!("CARGO_MANIFEST_DIR")).join("bundle"), dir.path());
    dir
}

fn set_radius(dir: &TempDir, value: &str) {
    let text = format!("{{\n  \"regular\": {{ \"radius\": {value} }}\n}}");
    std::fs::write(dir.path().join("components/composer.json"), text).unwrap();
}

async fn serve(dir: &TempDir, address: &str, code: Option<&str>) -> DevServer {
    let options = ServerOptions { address: address.parse().unwrap(), pairing_code: code.map(str::to_owned) };
    DevServer::start(dir.path(), options).await.unwrap()
}

fn device(dir: &TempDir) -> UiRuntime {
    let data_dir = dir.path().join("device");
    UiRuntime::start(UiConfig { data_dir, trusted_keys: Vec::new(), runtime: RuntimeInfo::current() })
}

fn follow(ui: &UiRuntime, server: &DevServer, code: Option<&str>) -> tokio::task::JoinHandle<UiError> {
    let target = DevTarget {
        url: format!("ws://{}", server.address),
        pairing_code: code.map(str::to_owned),
        device_name: "測試機".into(),
    };
    let ui = ui.clone();
    tokio::spawn(async move { ui.follow_dev(target).await })
}

async fn until(ui: &UiRuntime, what: &str, done: impl Fn(&UiState) -> bool) -> UiState {
    let mut changes = ui.subscribe();
    let wait = changes.wait_for(|state| done(state));
    tokio::time::timeout(Duration::from_secs(10), wait).await.expect(what).unwrap().clone()
}

async fn event(server: &mut DevServer, what: &str, wanted: impl Fn(&DevEvent) -> bool) -> DevEvent {
    let find = async {
        loop {
            let event = server.events.recv().await.expect(what);
            if wanted(&event) {
                return event;
            }
        }
    };
    tokio::time::timeout(Duration::from_secs(10), find).await.expect(what)
}

fn radius(state: &UiState) -> f32 {
    state.snapshot.components.composer.regular.radius
}

#[tokio::test(flavor = "multi_thread")]
async fn saves_reach_the_device_and_mistakes_do_not() {
    let (files, data) = (bundle(), tempfile::tempdir().unwrap());
    let mut server = serve(&files, "127.0.0.1:0", None).await;
    let ui = device(&data);
    let link = follow(&ui, &server, None);
    until(&ui, "first revision", |s| s.source == UiSource::Dev && s.dev == DevStatus::Connected).await;

    set_radius(&files, "40");
    until(&ui, "the change", |s| radius(s) == 40.0).await;
    event(&mut server, "applied", |e| matches!(e, DevEvent::Applied { revision: 2, .. })).await;

    set_radius(&files, "\"big\"");
    let state = until(&ui, "the mistake", |s| !s.problems.is_empty()).await;
    assert_eq!((radius(&state), state.snapshot.revision), (40.0, BundleFiles::embedded().meta.revision));
    assert_eq!((state.problems[0].file.as_str(), state.problems[0].line), ("components/composer.json", Some(2)));
    event(&mut server, "broken", |e| matches!(e, DevEvent::Broken { revision: 2, .. })).await;

    set_radius(&files, "40");
    until(&ui, "the repair", |s| s.problems.is_empty()).await;
    link.abort();
    let _ = link.await;
    ui.leave_dev();
    assert_eq!((radius(&ui.state()), ui.state().source, ui.state().dev), (31.0, UiSource::Builtin, DevStatus::Off));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_burst_of_saves_is_one_revision() {
    let files = bundle();
    let mut server = serve(&files, "127.0.0.1:0", None).await;
    event(&mut server, "first", |e| matches!(e, DevEvent::Published { revision: 1, .. })).await;
    for px in 10..20 {
        set_radius(&files, &px.to_string());
    }
    std::fs::write(files.path().join("tokens/spacing.json"), "{ \"xs\": 5 }").unwrap();
    let DevEvent::Published { revision, changed } =
        event(&mut server, "burst", |e| matches!(e, DevEvent::Published { .. })).await
    else {
        unreachable!()
    };
    assert_eq!((revision, changed), (2, vec!["components/composer.json".into(), "tokens/spacing.json".into()]));
    tokio::time::sleep(Duration::from_millis(400)).await;
    assert!(server.events.try_recv().is_err());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_device_that_was_away_gets_only_the_newest_state() {
    let (files, data) = (bundle(), tempfile::tempdir().unwrap());
    let server = serve(&files, "127.0.0.1:0", None).await;
    let address = server.address.to_string();
    let ui = device(&data);
    let _link = follow(&ui, &server, None);
    until(&ui, "connected", |s| s.source == UiSource::Dev).await;
    drop(server);
    let state = until(&ui, "disconnected", |s| s.dev == DevStatus::Connecting).await;
    assert_eq!(state.source, UiSource::Dev);

    set_radius(&files, "41");
    set_radius(&files, "42");
    let mut server = serve(&files, &address, None).await;
    until(&ui, "caught up", |s| radius(s) == 42.0 && s.dev == DevStatus::Connected).await;
    event(&mut server, "applied once", |e| matches!(e, DevEvent::Applied { revision: 1, .. })).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn other_computers_need_the_pairing_code() {
    let (files, data) = (bundle(), tempfile::tempdir().unwrap());
    // Every address of this computer counts as reachable from outside.
    let mut server = serve(&files, "0.0.0.0:0", None).await;
    let code = server.pairing_code.clone().expect("a code is made up");
    server.address.set_ip([127, 0, 0, 1].into());
    let ui = device(&data);
    for wrong in [None, Some("AAAAAAAA")] {
        let refused = tokio::time::timeout(Duration::from_secs(10), follow(&ui, &server, wrong)).await;
        assert!(refused.unwrap().unwrap().to_string().contains("配對碼"));
        assert_eq!(ui.state().source, UiSource::Builtin);
    }
    let _link = follow(&ui, &server, Some(&code.to_lowercase()));
    until(&ui, "paired", |s| s.source == UiSource::Dev).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn web_pages_and_tunnels_are_turned_away() {
    use tokio_tungstenite::tungstenite::client::IntoClientRequest;
    let files = bundle();
    let server = serve(&files, "127.0.0.1:0", None).await;
    for (header, value) in [("origin", "https://evil.example"), ("host", "evil.example")] {
        let mut request = format!("ws://{}", server.address).into_client_request().unwrap();
        request.headers_mut().insert(header, value.parse().unwrap());
        assert!(tokio_tungstenite::connect_async(request).await.is_err(), "{header}");
    }
}
