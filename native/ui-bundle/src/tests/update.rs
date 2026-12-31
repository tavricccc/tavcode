use super::edited;
use crate::files::{BundleFiles, sha256};
use crate::manifest::{Envelope, Manifest};
use crate::snapshot::compile;
use crate::*;
use std::collections::HashMap;
use std::path::Path;
use std::sync::Mutex;
use tempfile::TempDir;

const URL: &str = "https://ui.example";

/// A web site in memory that remembers what was asked for.
#[derive(Default)]
struct Site {
    files: Mutex<HashMap<String, Vec<u8>>>,
    requests: Mutex<Vec<String>>,
}

impl Fetcher for Site {
    async fn fetch(&self, url: &str, max_bytes: u64) -> Result<Vec<u8>, UiError> {
        self.requests.lock().unwrap().push(url.to_owned());
        let path = url.strip_prefix(URL).unwrap();
        let bytes = self.files.lock().unwrap().get(path).cloned();
        bytes.filter(|b| b.len() as u64 <= max_bytes).ok_or_else(|| UiError::Fetch(url.to_owned()))
    }
}

impl Site {
    fn publish(&self, manifest: &Manifest, files: &BundleFiles, key: &ReleaseKey) {
        let mut site = self.files.lock().unwrap();
        site.clear();
        let envelope = Envelope::sign(manifest, std::slice::from_ref(key)).to_bytes();
        site.insert("/manifest.json".into(), envelope);
        for bytes in files.files.values() {
            site.insert(format!("/objects/{}", sha256(bytes)), bytes.to_vec());
        }
    }

    fn downloads(&self) -> usize {
        std::mem::take(&mut *self.requests.lock().unwrap()).iter().filter(|u| u.contains("/objects/")).count()
    }

    fn edit(&self, path: &str, change: impl Fn(&str) -> String) {
        let mut site = self.files.lock().unwrap();
        let bytes = site.get_mut(path).unwrap();
        *bytes = change(std::str::from_utf8(bytes).unwrap()).into_bytes();
    }

    /// Changes one published file without touching the manifest.
    fn tamper(&self, content: &str, with: Option<&[u8]>) {
        let path = format!("/objects/{}", sha256(content.as_bytes()));
        let mut site = self.files.lock().unwrap();
        assert!(site.remove(&path).is_some());
        if let Some(bytes) = with {
            site.insert(path, bytes.to_vec());
        }
    }
}

struct Device {
    dir: TempDir,
    key: ReleaseKey,
    site: Site,
}

fn radius(px: u32) -> String {
    format!("{{ \"regular\": {{ \"radius\": {px} }} }}")
}

/// The revisions here are far above the one of the embedded bundle, which grows with every release.
fn release(revision: u64, px: u32) -> BundleFiles {
    let mut files = edited(&[("components/composer.json", Some(&radius(px)))]);
    files.meta.revision = revision;
    files
}

fn describe(files: &BundleFiles) -> Manifest {
    Manifest::describe(files, &compile(files).unwrap().1)
}

impl Device {
    fn new() -> Self {
        Self { dir: tempfile::tempdir().unwrap(), key: ReleaseKey::generate().unwrap(), site: Site::default() }
    }

    fn start(&self) -> UiRuntime {
        UiRuntime::start(UiConfig {
            data_dir: self.dir.path().to_owned(),
            trusted_keys: vec![self.key.public()],
            runtime: RuntimeInfo::current(),
        })
    }

    fn publish(&self, revision: u64, px: u32) {
        let files = release(revision, px);
        self.site.publish(&describe(&files), &files, &self.key);
    }

    async fn check(&self, ui: &UiRuntime) -> Result<UpdateCheck, UiError> {
        ui.check_for_update(&self.site, URL).await
    }

    /// Publishes, downloads, shows and confirms.
    async fn install(&self, ui: &UiRuntime, revision: u64, px: u32) {
        self.publish(revision, px);
        assert!(matches!(self.check(ui).await.unwrap(), UpdateCheck::Ready { .. }));
        assert!(ui.apply_update().unwrap());
        ui.confirm_shown().unwrap();
    }
}

fn builtin() -> (u64, u32) {
    (BundleFiles::embedded().meta.revision, 31)
}

/// The value the test releases change, and the revision it belongs to.
fn shown(ui: &UiRuntime) -> (u64, u32) {
    let ui = ui.snapshot();
    (ui.revision, ui.components.composer.regular.radius as u32)
}

fn count(dir: &Path, folder: &str) -> usize {
    std::fs::read_dir(dir.join(folder)).unwrap().count()
}

#[tokio::test]
async fn an_update_downloads_only_what_changed_and_survives_a_restart() {
    let device = Device::new();
    let ui = device.start();
    let mut changes = ui.subscribe();
    device.publish(900002, 40);
    let ready = device.check(&ui).await.unwrap();
    assert_eq!(ready, UpdateCheck::Ready { revision: 900002, version: BundleFiles::embedded().meta.bundle_version });
    assert_eq!(device.site.downloads(), 1);
    assert_eq!((shown(&ui), changes.has_changed().unwrap()), (builtin(), false));

    assert!(ui.apply_update().unwrap());
    assert!(changes.has_changed().unwrap());
    assert_eq!(changes.borrow_and_update().snapshot.revision, 900002);
    ui.confirm_shown().unwrap();
    assert_eq!(device.check(&ui).await.unwrap(), UpdateCheck::UpToDate);
    drop(ui);
    let ui = device.start();
    assert_eq!((shown(&ui), ui.state().source), ((900002, 40), UiSource::Installed));

    // Old files go once nothing can return to them.
    device.install(&ui, 900003, 41).await;
    device.install(&ui, 900004, 42).await;
    assert_eq!(count(device.dir.path(), "manifests"), 2);
    assert_eq!(count(device.dir.path(), "objects"), {
        let hashes: std::collections::HashSet<_> =
            [release(900003, 41), release(900004, 42)].iter().flat_map(|f| f.files.values().map(|b| sha256(b)).collect::<Vec<_>>()).collect();
        hashes.len()
    });
}

#[tokio::test]
async fn a_download_that_was_not_applied_is_shown_at_the_next_start() {
    let device = Device::new();
    let ui = device.start();
    device.publish(900002, 40);
    device.check(&ui).await.unwrap();
    assert_eq!(shown(&device.start()), (900002, 40));
}

#[tokio::test]
async fn altered_files_are_refused() {
    let device = Device::new();
    let ui = device.start();
    device.publish(900002, 40);
    let same_length = radius(41);
    device.site.tamper(&radius(40), Some(same_length.as_bytes()));
    assert!(matches!(device.check(&ui).await, Err(UiError::Integrity(path)) if path == "components/composer.json"));
    assert!(!ui.apply_update().unwrap());
    assert_eq!(shown(&device.start()), builtin());
}

#[tokio::test]
async fn only_trusted_signatures_count() {
    let device = Device::new();
    let ui = device.start();
    let files = release(900002, 40);
    device.site.publish(&describe(&files), &files, &ReleaseKey::generate().unwrap());
    assert!(matches!(device.check(&ui).await, Err(UiError::Signature)));

    device.publish(900002, 40);
    device.site.edit("/manifest.json", |manifest| {
        let altered = manifest.replace("\\\"revision\\\":900002", "\\\"revision\\\":900009");
        assert_ne!(altered, manifest);
        altered
    });
    assert!(matches!(device.check(&ui).await, Err(UiError::Signature)));
}

#[test]
fn keys_can_be_rotated() {
    let files = release(900002, 40);
    let [old, new] = [ReleaseKey::generate().unwrap(), ReleaseKey::generate().unwrap()];
    let (old_app, new_app) = ([old.public()], [old.public(), new.public()]);
    let open = |keys: &[ReleaseKey], app: &[TrustedKey]| Envelope::open(&Envelope::sign(&describe(&files), keys).to_bytes(), app);
    let new = [new];
    assert!(open(&new, &new_app).is_ok());
    assert!(matches!(open(&new, &old_app), Err(UiError::Signature)));
    let [new] = new;
    let both = [old, new];
    assert!(open(&both, &old_app).is_ok() && open(&both, &both.each_ref().map(ReleaseKey::public)[1..]).is_ok());
}

#[tokio::test]
async fn older_releases_are_refused_even_after_going_back() {
    let device = Device::new();
    let ui = device.start();
    device.install(&ui, 900002, 40).await;
    device.install(&ui, 900003, 41).await;
    device.publish(900002, 40);
    assert!(matches!(device.check(&ui).await, Err(UiError::Downgrade { offered: 900002, highest: 900003 })));

    // Going back on the device is allowed and does not lower the bar for downloads.
    ui.roll_back().unwrap();
    assert_eq!(shown(&ui), (900002, 40));
    device.publish(900001, 40);
    assert!(matches!(device.check(&ui).await, Err(UiError::Downgrade { offered: 900001, highest: 900003 })));
    device.publish(900003, 41);
    assert!(matches!(device.check(&ui).await, Err(UiError::PreviouslyFailed(900003))));
    device.publish(900003, 50);
    assert!(matches!(device.check(&ui).await, Err(UiError::RevisionReused(900003))));
    device.install(&ui, 900004, 42).await;
    assert_eq!(shown(&ui), (900004, 42));
}

#[tokio::test]
async fn bundles_for_another_runtime_are_refused_before_downloading() {
    let device = Device::new();
    let ui = device.start();
    let files = release(900002, 40);
    let mut manifest = describe(&files);
    manifest.runtime.min = "2.5.0".parse().unwrap();
    device.site.publish(&manifest, &files, &device.key);
    assert!(matches!(device.check(&ui).await, Err(UiError::Incompatible(_))));

    let mut manifest = describe(&files);
    manifest.required_capabilities.insert("node.Hologram".into());
    device.site.publish(&manifest, &files, &device.key);
    assert!(matches!(device.check(&ui).await, Err(UiError::Incompatible(m)) if m.contains("node.Hologram")));

    let mut manifest = describe(&files);
    manifest.schema_version = 2;
    device.site.publish(&manifest, &files, &device.key);
    assert!(matches!(device.check(&ui).await, Err(UiError::Incompatible(_))));
    assert_eq!(device.site.downloads(), 0);
}

#[tokio::test]
async fn a_signed_manifest_still_cannot_leave_its_folder_or_be_huge() {
    let device = Device::new();
    let ui = device.start();
    let files = release(900002, 40);
    for path in ["../../evil.json", "C:/evil.svg", "icons/../../evil.svg"] {
        let mut manifest = describe(&files);
        manifest.files[0].path = path.into();
        device.site.publish(&manifest, &files, &device.key);
        assert!(matches!(device.check(&ui).await, Err(UiError::Invalid(_))), "{path}");
    }
    let mut manifest = describe(&files);
    manifest.files[0].sha256 = "../../../evil".into();
    device.site.publish(&manifest, &files, &device.key);
    assert!(matches!(device.check(&ui).await, Err(UiError::Integrity(_))));
    let mut manifest = describe(&files);
    manifest.files[0].size = 1 << 40;
    device.site.publish(&manifest, &files, &device.key);
    assert!(matches!(device.check(&ui).await, Err(UiError::TooLarge(_))));
    assert_eq!(device.site.downloads(), 0);
}

#[tokio::test]
async fn an_interrupted_download_changes_nothing_and_continues_later() {
    let device = Device::new();
    let ui = device.start();
    let spacing = "{ \"xs\": 5 }";
    let mut files = edited(&[("components/composer.json", Some(&radius(40))), ("tokens/spacing.json", Some(spacing))]);
    files.meta.revision = 900002;
    device.site.publish(&describe(&files), &files, &device.key);
    device.site.tamper(spacing, None);
    assert!(matches!(device.check(&ui).await, Err(UiError::Fetch(_))));
    assert_eq!((shown(&ui), shown(&device.start())), (builtin(), builtin()));

    device.site.publish(&describe(&files), &files, &device.key);
    device.site.downloads();
    let ui = device.start();
    device.check(&ui).await.unwrap();
    // At least the missing one; the other may or may not have finished before the interruption.
    assert!((1..=2).contains(&device.site.downloads()));
    ui.apply_update().unwrap();
    assert_eq!((shown(&ui), ui.snapshot().tokens.spacing.xs), ((900002, 40), 5.0));
}

#[tokio::test]
async fn a_bundle_that_never_shows_is_given_up() {
    let device = Device::new();
    let ui = device.start();
    device.install(&ui, 900002, 40).await;
    device.publish(900003, 41);
    device.check(&ui).await.unwrap();
    // The app crashes before the first frame, twice: once right after applying, once after a restart.
    ui.apply_update().unwrap();
    assert_eq!(shown(&device.start()), (900003, 41));
    let ui = device.start();
    assert_eq!((shown(&ui), ui.state().source), ((900002, 40), UiSource::Installed));
    assert!(ui.state().problems[0].message.contains("revision 900003"));
    assert!(matches!(device.check(&ui).await, Err(UiError::PreviouslyFailed(900003))));
    assert_eq!(shown(&device.start()), (900002, 40));
}

#[tokio::test]
async fn damaged_files_fall_back_and_can_be_downloaded_again() {
    let device = Device::new();
    let ui = device.start();
    device.install(&ui, 900002, 40).await;
    let object = device.dir.path().join("objects").join(sha256(radius(40).as_bytes()));
    std::fs::write(object, "garbage").unwrap();
    let ui = device.start();
    assert_eq!((shown(&ui), ui.state().source), (builtin(), UiSource::Builtin));
    assert!(!ui.state().problems.is_empty());
    assert!(matches!(device.check(&ui).await.unwrap(), UpdateCheck::Ready { revision: 900002, .. }));
    ui.apply_update().unwrap();
    assert_eq!(shown(&ui), (900002, 40));

    std::fs::write(device.dir.path().join("state.json"), "{").unwrap();
    let ui = device.start();
    assert_eq!((shown(&ui), ui.state().problems.len()), (builtin(), 1));
}

#[tokio::test]
async fn a_signed_but_broken_bundle_is_never_installed() {
    let device = Device::new();
    let ui = device.start();
    let good = release(900002, 40);
    let manifest = describe(&good);
    let mut broken = edited(&[("components/composer.json", Some(&radius(4000)))]);
    broken.meta.revision = 900002;
    let manifest = Manifest::describe(&broken, &manifest.required_capabilities);
    device.site.publish(&manifest, &broken, &device.key);
    assert!(matches!(device.check(&ui).await, Err(UiError::Invalid(_))));
    assert_eq!(shown(&device.start()), builtin());
}

#[tokio::test]
async fn updates_need_https() {
    let device = Device::new();
    let ui = device.start();
    for url in ["http://ui.example", "http://localhost.evil.example", "file:///c:/x"] {
        assert!(matches!(ui.check_for_update(&device.site, url).await, Err(UiError::Config(_))), "{url}");
    }
}

#[test]
fn packing_writes_a_site_devices_accept() {
    let out = tempfile::tempdir().unwrap();
    let key = ReleaseKey::generate().unwrap();
    let files = release(900002, 40);
    let manifest = pack(&files, std::slice::from_ref(&key), out.path()).unwrap();
    let envelope = std::fs::read(out.path().join("manifest.json")).unwrap();
    assert_eq!(Envelope::open(&envelope, &[key.public()]).unwrap(), manifest);
    assert!(manifest.required_capabilities.contains("composer.SendButton"));
    for file in &manifest.files {
        assert_eq!(sha256(&std::fs::read(out.path().join("objects").join(&file.sha256)).unwrap()), file.sha256);
    }

    // Built elsewhere from the signature alone, the files are the same.
    let signed = sign(&files, std::slice::from_ref(&key)).unwrap();
    let elsewhere = TempDir::new().unwrap();
    assert_eq!(assemble(&files, &signed, &[key.public()], elsewhere.path()).unwrap(), manifest);
    let read = |dir: &TempDir| std::fs::read(dir.path().join("manifest.json")).unwrap();
    assert_eq!(read(&elsewhere), read(&out));
    let unused = TempDir::new().unwrap();
    let other = ReleaseKey::generate().unwrap();
    assert!(matches!(assemble(&files, &signed, &[other.public()], unused.path()), Err(UiError::Signature)));
    let mut changed = files.clone();
    changed.meta.revision += 1;
    assert!(assemble(&changed, &signed, &[key.public()], unused.path()).is_err(), "signed for other content");
    assert!(std::fs::read_dir(unused.path()).unwrap().next().is_none());

    assert!(pack(&files, &[key], out.path()).is_err(), "never writes into a used folder");
    assert!(!String::from_utf8_lossy(&envelope).contains("secret"));
}
