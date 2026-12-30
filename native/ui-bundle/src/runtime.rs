use crate::error::{Diagnostic, UiError};
use crate::files::{BundleFiles, sha256};
use crate::manifest::{Envelope, MAX_ENVELOPE, Manifest, RuntimeInfo, TrustedKey};
use crate::snapshot::{UiSnapshot, compile};
use crate::store::{Active, BundleRef, Failed, State, Store};
use futures_util::StreamExt;
use std::collections::HashMap;
use std::future::Future;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard};
use tokio::sync::watch;

/// Starts an update may use up without ever being confirmed.
const MAX_LAUNCHES: u32 = 2;
const PARALLEL_DOWNLOADS: usize = 6;

/// Downloads a file. Apps implement this with the HTTP client they already have; tests need no network.
pub trait Fetcher: Sync {
    /// Must fail for anything but a complete 200 response, and may stop reading after `max_bytes`.
    fn fetch(&self, url: &str, max_bytes: u64) -> impl Future<Output = Result<Vec<u8>, UiError>> + Send;
}

#[derive(Debug, Clone)]
pub struct UiConfig {
    /// A folder only this crate uses.
    pub data_dir: PathBuf,
    /// Usually [`crate::release_keys`]. During a rotation both the old and the new key are listed.
    pub trusted_keys: Vec<TrustedKey>,
    /// Usually [`RuntimeInfo::current`].
    pub runtime: RuntimeInfo,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UiSource {
    Builtin,
    Installed,
    /// A development server.
    Dev,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DevStatus {
    Off,
    Connecting,
    Connected,
}

/// What to show right now.
#[derive(Debug, Clone)]
pub struct UiState {
    pub snapshot: Arc<UiSnapshot>,
    pub source: UiSource,
    /// Why a newer interface is not shown. Empty when all is well.
    pub problems: Arc<[Diagnostic]>,
    pub dev: DevStatus,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UpdateCheck {
    UpToDate,
    /// Downloaded and checked. [`UiRuntime::apply_update`] shows it now; otherwise the next start does.
    Ready { revision: u64, version: semver::Version },
}

/// Holds the current interface. Clones share the same state.
#[derive(Clone)]
pub struct UiRuntime {
    inner: Arc<Inner>,
}

struct Inner {
    config: UiConfig,
    store: Store,
    /// Never held across an await.
    saved: Mutex<Saved>,
    /// One update at a time.
    updating: tokio::sync::Mutex<()>,
    state: watch::Sender<UiState>,
}

struct Saved {
    state: State,
    /// What is shown when no development server is in charge.
    installed: (Arc<UiSnapshot>, UiSource),
    /// The compiled form of `state.pending`.
    pending: Option<Arc<UiSnapshot>>,
}

impl UiRuntime {
    /// Picks the interface for this start. It never fails: whatever is wrong with an installed
    /// bundle, the previous or the embedded one is shown and `problems` says why.
    pub fn start(config: UiConfig) -> Self {
        let store = Store::new(config.data_dir.clone());
        let (state, installed, problems) = choose(&store, &config);
        let (sender, _) = watch::channel(UiState {
            snapshot: installed.0.clone(),
            source: installed.1,
            problems: problems.into(),
            dev: DevStatus::Off,
        });
        let saved = Mutex::new(Saved { state, installed, pending: None });
        let updating = tokio::sync::Mutex::new(());
        Self { inner: Arc::new(Inner { config, store, saved, updating, state: sender }) }
    }

    /// The interface to draw. Cheap enough to call for every frame.
    pub fn snapshot(&self) -> Arc<UiSnapshot> {
        self.inner.state.borrow().snapshot.clone()
    }

    pub fn state(&self) -> UiState {
        self.inner.state.borrow().clone()
    }

    /// `changed().await` returns after every new snapshot, problem or connection change. It works
    /// on any executor, including GPUI's.
    pub fn subscribe(&self) -> watch::Receiver<UiState> {
        self.inner.state.subscribe()
    }

    pub fn runtime_info(&self) -> &RuntimeInfo {
        &self.inner.config.runtime
    }

    /// Call after the first frame of a snapshot is on screen. Until then an installed bundle is on
    /// trial and is given up after two starts.
    pub fn confirm_shown(&self) -> Result<(), UiError> {
        if self.inner.state.borrow().source != UiSource::Installed {
            return Ok(());
        }
        let mut saved = self.saved();
        let mut next = saved.state.clone();
        match &mut next.active {
            Some(active) if !active.confirmed => active.confirmed = true,
            _ => return Ok(()),
        }
        self.inner.store.write_state(&next)?;
        self.inner.store.clean(&next, &self.inner.config.trusted_keys);
        saved.state = next;
        Ok(())
    }

    /// Looks for a newer bundle at `base_url` and downloads the files this device does not have.
    /// The interface on screen does not change.
    pub async fn check_for_update(&self, fetcher: &impl Fetcher, base_url: &str) -> Result<UpdateCheck, UiError> {
        let base = base_url.trim_end_matches('/');
        let local = ["http://127.0.0.1", "http://localhost", "http://[::1]"].iter().any(|host| {
            base.strip_prefix(host).is_some_and(|rest| rest.is_empty() || rest.starts_with([':', '/']))
        });
        if !base.starts_with("https://") && !local {
            return Err(UiError::Config("更新網址必須是 https".into()));
        }
        self.check_at(fetcher, base).await
    }

    /// The paired API resolves relative paths itself. It may use the existing LAN
    /// transport. No URL is accepted here and the same signature rules apply.
    pub async fn check_paired(&self, fetcher: &impl Fetcher) -> Result<UpdateCheck, UiError> {
        self.check_at(fetcher, "").await
    }

    async fn check_at(&self, fetcher: &impl Fetcher, base: &str) -> Result<UpdateCheck, UiError> {
        let _one_at_a_time = self.inner.updating.lock().await;
        let envelope = fetcher.fetch(&format!("{base}/manifest.json"), MAX_ENVELOPE).await?;
        let manifest = Envelope::open(&envelope, &self.inner.config.trusted_keys)?;
        let offered = BundleRef { revision: manifest.revision, digest: manifest.digest() };
        let ready = UpdateCheck::Ready { revision: manifest.revision, version: manifest.bundle_version.clone() };

        let state = self.saved().state.clone();
        if let Some(highest) = &state.highest {
            if offered.revision < highest.revision {
                return Err(UiError::Downgrade { offered: offered.revision, highest: highest.revision });
            }
            if offered.revision == highest.revision && offered.digest != highest.digest {
                return Err(UiError::RevisionReused(offered.revision));
            }
        }
        // A new app can carry a newer interface than the site has.
        if offered.revision <= UiSnapshot::builtin().revision
            || state.active.as_ref().is_some_and(|a| a.bundle == offered)
        {
            return Ok(UpdateCheck::UpToDate);
        }
        if state.pending.as_ref() == Some(&offered) {
            return Ok(ready);
        }
        if state.failed.as_ref().is_some_and(|f| f.matches(&offered, &self.inner.config.runtime)) {
            return Err(UiError::PreviouslyFailed(offered.revision));
        }
        manifest.check(&self.inner.config.runtime)?;
        self.download(fetcher, base, &manifest).await?;

        // Everything is checked before the state mentions the new bundle.
        let snapshot = Arc::new(compile(&self.inner.store.assemble(&manifest)?)?.0);
        self.inner.store.write_manifest(offered.revision, &envelope)?;
        let mut saved = self.saved();
        let mut next = saved.state.clone();
        next.highest = Some(offered.clone());
        next.pending = Some(offered);
        self.inner.store.write_state(&next)?;
        saved.state = next;
        saved.pending = Some(snapshot);
        Ok(ready)
    }

    /// Each file is stored as soon as it is complete, so an interrupted download continues with
    /// what is still missing.
    async fn download(&self, fetcher: &impl Fetcher, base: &str, manifest: &Manifest) -> Result<(), UiError> {
        let store = &self.inner.store;
        let embedded: HashMap<String, Arc<[u8]>> =
            BundleFiles::embedded().files.into_values().map(|bytes| (sha256(&bytes), bytes)).collect();
        let mut missing: HashMap<&str, (&str, u64)> = HashMap::new();
        for file in &manifest.files {
            if store.object(&file.sha256).is_some() {
                continue;
            }
            match embedded.get(&file.sha256) {
                Some(bytes) => store.write_object(&file.sha256, bytes)?,
                None => drop(missing.insert(&file.sha256, (&file.path, file.size))),
            }
        }
        let downloads = missing.into_iter().map(|(hash, (path, size))| async move {
            let bytes = fetcher.fetch(&format!("{base}/objects/{hash}"), size).await?;
            if bytes.len() as u64 != size || sha256(&bytes) != hash {
                return Err(UiError::Integrity(path.to_owned()));
            }
            store.write_object(hash, &bytes)
        });
        let mut downloads = futures_util::stream::iter(downloads).buffer_unordered(PARALLEL_DOWNLOADS);
        while let Some(result) = downloads.next().await {
            result?;
        }
        Ok(())
    }

    /// Shows a downloaded bundle. `false` when there is none, or when a development server is in
    /// charge; it then waits for the next start.
    pub fn apply_update(&self) -> Result<bool, UiError> {
        if self.inner.state.borrow().source == UiSource::Dev {
            return Ok(false);
        }
        let mut saved = self.saved();
        let mut next = saved.state.clone();
        let (Some(bundle), Some(snapshot)) = (next.pending.take(), saved.pending.clone()) else {
            return Ok(false);
        };
        next.activate(bundle);
        next.count_launch();
        self.inner.store.write_state(&next)?;
        saved.state = next;
        saved.pending = None;
        saved.installed = (snapshot, UiSource::Installed);
        self.show_installed(&saved, Vec::new());
        Ok(true)
    }

    /// Gives up the installed bundle and returns to the one before it. The same revision is not
    /// installed again, and older downloads stay refused.
    pub fn roll_back(&self) -> Result<(), UiError> {
        let mut saved = self.saved();
        let mut next = saved.state.clone();
        next.reject_active(Some(&self.inner.config.runtime));
        next.pending = None;
        self.inner.store.write_state(&next)?;
        let (state, installed, problems) = choose(&self.inner.store, &self.inner.config);
        *saved = Saved { state, installed, pending: None };
        self.show_installed(&saved, problems);
        Ok(())
    }

    fn show_installed(&self, saved: &Saved, problems: Vec<Diagnostic>) {
        self.inner.state.send_modify(|state| {
            if state.source != UiSource::Dev {
                (state.snapshot, state.source) = saved.installed.clone();
                state.problems = problems.into();
            }
        });
    }

    fn saved(&self) -> MutexGuard<'_, Saved> {
        self.inner.saved.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// What a development connection may change.
#[cfg(feature = "dev-client")]
impl UiRuntime {
    pub(crate) fn dev_status(&self, dev: DevStatus) {
        self.inner.state.send_if_modified(|state| std::mem::replace(&mut state.dev, dev) != dev);
    }

    pub(crate) fn dev_problems(&self, problems: Vec<Diagnostic>) {
        self.inner.state.send_if_modified(|state| {
            let changed = *state.problems != *problems;
            state.problems = problems.into();
            changed
        });
    }

    pub(crate) fn dev_show(&self, snapshot: Arc<UiSnapshot>) {
        self.inner.state.send_modify(|state| {
            state.snapshot = snapshot;
            state.source = UiSource::Dev;
            state.problems = Arc::default();
        });
    }

    /// Returns to the installed interface once the development connection is closed for good.
    pub fn leave_dev(&self) {
        let installed = self.saved().installed.clone();
        self.inner.state.send_modify(|state| {
            (state.snapshot, state.source) = installed;
            state.problems = Arc::default();
            state.dev = DevStatus::Off;
        });
    }
}

impl Failed {
    fn matches(&self, bundle: &BundleRef, runtime: &RuntimeInfo) -> bool {
        self.digest == bundle.digest && self.runtime == runtime.version
    }
}

impl State {
    fn activate(&mut self, bundle: BundleRef) {
        if let Some(old) = self.active.take().filter(|a| a.confirmed) {
            self.previous = Some(old.bundle);
        }
        self.active = Some(Active { bundle, confirmed: false, launches: 0 });
    }

    fn count_launch(&mut self) {
        if let Some(active) = self.active.as_mut().filter(|a| !a.confirmed) {
            active.launches += 1;
        }
    }

    /// `runtime` is given when the bundle itself is at fault, which keeps it from being installed again.
    fn reject_active(&mut self, runtime: Option<&RuntimeInfo>) {
        if let (Some(active), Some(runtime)) = (&self.active, runtime) {
            self.failed = Some(Failed { digest: active.bundle.digest.clone(), runtime: runtime.version.clone() });
        }
        self.active = self.previous.take().map(|bundle| Active { bundle, confirmed: true, launches: 0 });
    }
}

type Choice = (State, (Arc<UiSnapshot>, UiSource), Vec<Diagnostic>);

fn choose(store: &Store, config: &UiConfig) -> Choice {
    let builtin = UiSnapshot::builtin();
    let (mut state, problem) = store.read_state();
    let before = state.clone();
    let mut problems: Vec<_> = problem.iter().flat_map(UiError::diagnostics).collect();
    if let Some(pending) = state.pending.take() {
        state.activate(pending);
    }
    let mut shown = None;
    while let Some(active) = state.active.clone() {
        let revision = active.bundle.revision;
        if revision <= builtin.revision {
            // The app was updated and brought something newer.
            state.active = None;
            state.previous = None;
        } else if !active.confirmed && active.launches >= MAX_LAUNCHES {
            let message = format!("revision {revision} 連續 {MAX_LAUNCHES} 次啟動都沒有成功顯示，已退回上一版");
            problems.push(Diagnostic::new("介面更新", None, message));
            state.reject_active(Some(&config.runtime));
        } else {
            match load(store, config, &active.bundle) {
                Ok(snapshot) => {
                    shown = Some(Arc::new(snapshot));
                    break;
                }
                Err(e) => {
                    problems.extend(e.diagnostics());
                    // Lost or damaged files can be downloaded again; anything else would fail again.
                    let damaged = matches!(e, UiError::Storage(_) | UiError::Integrity(_));
                    state.reject_active((!damaged).then_some(&config.runtime));
                }
            }
        }
    }
    state.count_launch();
    if state != before
        && let Err(e) = store.write_state(&state)
    {
        problems.extend(e.diagnostics());
        // Without a saved count, a bundle that crashes the app would crash it forever.
        if state.active.as_ref().is_some_and(|a| !a.confirmed) {
            shown = None;
        }
    }
    match shown {
        Some(snapshot) => (state, (snapshot, UiSource::Installed), problems),
        None => (state, (builtin, UiSource::Builtin), problems),
    }
}

fn load(store: &Store, config: &UiConfig, bundle: &BundleRef) -> Result<UiSnapshot, UiError> {
    let files = store.load(bundle, &config.trusted_keys)?;
    let (snapshot, capabilities) = compile(&files)?;
    Manifest::describe(&files, &capabilities).check(&config.runtime)?;
    Ok(snapshot)
}
