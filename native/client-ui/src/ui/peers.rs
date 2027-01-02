//! Paired devices: live connections, their data, and the device a new chat runs on.
//! Everything a device owns (accounts, projects, folders, uploads) is looked up by its id.
//! Account ids such as `inst_claude_shared` are equal on every device, so an id alone proves nothing.

use super::*;
use std::path::Path;

/// One live connection to a paired device.
pub struct PeerLink {
    pub tx: mpsc::UnboundedSender<WsCommand>,
    id: u64,
    url: String,
    token: Option<String>,
    connected: bool,
}

/// `updated_at` of every known thread when a snapshot was requested.
pub type ThreadVersions = HashMap<String, String>;

/// Folders of the selected device, shown while choosing where a new chat runs.
pub struct FolderBrowse {
    pub env_id: String,
    pub seq: u64,
    pub listing: Option<DirListing>,
    pub projects: bool,
    pub creating: bool,
    pub loading: bool,
    pub error: Option<String>,
}

#[derive(Clone)]
pub struct DraftModel {
    pub instance_id: Option<String>,
    pub model: String,
    pub thinking: ThinkingLevel,
}

/// Returns `None` when the choice already works on these accounts.
fn fit_selection(instances: &[ProviderInstance], current: &DraftModel) -> Option<DraftModel> {
    let account = instances
        .iter()
        .find(|i| i.enabled && Some(&i.id) == current.instance_id.as_ref());
    if let Some(account) = account {
        // An account whose models have not been read yet cannot contradict the choice.
        let models = account.models.as_deref().unwrap_or_default();
        if models.is_empty() || models.iter().any(|m| m.id == current.model) {
            return None;
        }
    }
    let target = account.or_else(|| instances.iter().find(|i| i.enabled))?;
    let models = target.models.as_deref().unwrap_or_default();
    let model = models
        .iter()
        .find(|m| Some(&m.id) == target.default_model.as_ref())
        .or_else(|| models.first());
    let levels = model.and_then(|m| m.thinking_levels.as_deref()).unwrap_or_default();
    let thinking = if levels.is_empty() || levels.contains(&current.thinking) {
        current.thinking
    } else {
        model.and_then(|m| m.default_thinking_level).unwrap_or(levels[0])
    };
    Some(DraftModel {
        instance_id: Some(target.id.clone()),
        model: model.map(|m| m.id.clone()).or_else(|| target.default_model.clone()).unwrap_or_default(),
        thinking,
    })
}

/// Applies one device's snapshot without undoing live updates that arrived while it loaded.
/// Returns the threads that no longer exist there.
fn merge_threads(
    env_id: &str,
    current: &mut Vec<Thread>,
    incoming: Vec<Thread>,
    before: &ThreadVersions,
) -> Vec<String> {
    let mut fresh: HashMap<String, Thread> = incoming.iter().map(|t| (t.id.clone(), t.clone())).collect();
    let mut gone = Vec::new();
    current.retain_mut(|thread| {
        if thread.environment_id != env_id {
            return true;
        }
        let changed = before.get(&thread.id) != Some(&thread.updated_at);
        match fresh.remove(&thread.id) {
            Some(snapshot) => {
                if !changed || thread.updated_at < snapshot.updated_at {
                    *thread = snapshot;
                }
                true
            }
            None if changed => true,
            None => {
                gone.push(thread.id.clone());
                false
            }
        }
    });
    // Known before but no longer present means it was deleted while the snapshot loaded.
    current.extend(incoming.into_iter().filter(|t| fresh.contains_key(&t.id) && !before.contains_key(&t.id)));
    gone
}

/// The same repository on another device, if that device has it.
fn project_on(projects: &[Project], from: (&str, &str), env_id: &str) -> Option<String> {
    let (from_env, path) = from;
    let key = projects
        .iter()
        .find(|p| p.environment_id == from_env && p.path == path)?
        .repo_key
        .as_ref()?;
    projects
        .iter()
        .find(|p| p.environment_id == env_id && !p.missing && p.repo_key.as_ref() == Some(key))
        .map(|p| p.path.clone())
}

impl TavcodeApp {
    pub(crate) fn is_primary_env(&self, env_id: &str) -> bool {
        self.primary_environment.as_ref().is_some_and(|e| !e.id.is_empty() && e.id == env_id)
    }

    /// Accounts of one device. Empty while they are unknown, never those of another device.
    pub(crate) fn instances_for(&self, env_id: Option<&str>) -> &[ProviderInstance] {
        match env_id {
            Some(id) if !self.is_primary_env(id) => {
                self.peer_instances.get(id).map(Vec::as_slice).unwrap_or_default()
            }
            _ => &self.instances,
        }
    }

    /// The account's display name. A thread stores only its internal name, such as `claude`.
    pub(crate) fn account_name(&self, thread: &Thread) -> String {
        self.instances_for(Some(&thread.environment_id))
            .iter()
            .find(|i| i.id == thread.provider_instance_id)
            .map(|i| &i.display_name)
            .into_iter()
            .chain([&thread.provider_instance_name])
            .find(|name| !name.is_empty())
            .cloned()
            .unwrap_or_else(|| thread.provider_driver.label().to_string())
    }

    pub(crate) fn auto_resume_for(&self, env_id: Option<&str>) -> bool {
        match env_id {
            Some(id) if !self.is_primary_env(id) => self.peer_auto_resume.get(id).copied().unwrap_or(true),
            _ => self.settings.auto_resume_enabled,
        }
    }

    /// Whether that environment is the device in the user's hands. A paired computer also calls
    /// itself local, but it is another machine.
    pub(crate) fn is_this_machine(&self, environment_id: &str) -> bool {
        !self.remote.connected
            && self.local_environment.as_ref().is_some_and(|e| !e.id.is_empty() && e.id == environment_id)
    }

    /// The device a new chat runs on.
    pub(crate) fn draft_env(&self) -> Option<&str> {
        self.draft_env_id
            .as_deref()
            .or_else(|| self.primary_environment.as_ref().map(|e| e.id.as_str()))
    }

    pub(crate) fn has_open_draft(&self) -> bool {
        self.layout.index(&None).is_some()
    }

    /// Sets device and folder together. A path only has a meaning on its own device.
    pub(crate) fn set_draft_target(&mut self, env_id: String, cwd: String, cx: &mut Context<Self>) {
        self.apply_draft_target(env_id, cwd, cx);
        self.folder_browse = None;
    }

    /// Like [`Self::set_draft_target`], but leaves the folder picker open.
    pub(crate) fn apply_draft_target(&mut self, env_id: String, cwd: String, cx: &mut Context<Self>) {
        if self.draft_env() != Some(env_id.as_str()) {
            let uploads: Vec<u64> = self.attachments_for("new").iter().map(|(id, _)| *id).collect();
            for id in &uploads {
                self.remove_attachment("new", *id, cx);
            }
            if !uploads.is_empty() {
                self.toast("已換執行裝置，請重新加入附件", false);
            }
            self.model_picker_rail = None;
        }
        self.draft_env_id = Some(env_id);
        self.new_thread_cwd = cwd;
        self.sync_draft_selection();
        cx.notify();
    }

    /// Moves the new chat to the next online device, to the same project when it is there too.
    pub(crate) fn switch_draft_device(&mut self, next: &str, cx: &mut Context<Self>) {
        let current = self.draft_env().unwrap_or_default().to_string();
        if next != current {
            let cwd = project_on(&self.projects, (&current, &self.new_thread_cwd), next).unwrap_or_default();
            self.set_draft_target(next.to_string(), cwd, cx);
        }
        cx.notify();
    }

    /// The directly connected device and the paired ones, by id and name.
    pub(crate) fn devices(&self) -> Vec<(String, String)> {
        self.primary_environment
            .iter()
            .chain(self.peers.iter().filter(|p| !p.is_local))
            .map(|e| (e.id.clone(), e.name.clone()))
            .collect()
    }

    pub(super) fn device_api(&self, id: Option<&str>) -> Result<ApiClient, String> {
        let mut api = self.api.clone();
        if let Some(id) = id {
            if let Some(url) = self.base_url_for_env(id)? {
                let token = api.token_for_url(&url).ok_or_else(|| "這台電腦尚未授權".to_string())?;
                api.switch_route(&url, token);
            }
        }
        Ok(api)
    }

    pub(crate) fn online_devices(&self) -> Vec<String> {
        self.primary_environment
            .iter()
            .filter(|_| !self.remote.connected || self.ws_state == WsConnectionState::Connected)
            .chain(self.peers.iter().filter(|p| !p.is_local && p.status == "online"))
            .map(|e| e.id.clone())
            .collect()
    }

    /// The chosen account and model, or the closest ones the device has.
    pub(super) fn model_for_device(&self, id: &str) -> Option<DraftModel> {
        let current = DraftModel {
            instance_id: self.selected_provider_instance_id.clone(),
            model: self.selected_model.clone(),
            thinking: self.selected_thinking,
        };
        let accounts = self.instances_for(Some(id));
        let choice = fit_selection(accounts, &current).unwrap_or(current);
        accounts.iter().any(|i| i.enabled && Some(&i.id) == choice.instance_id.as_ref()).then_some(choice)
    }

    /// Keeps the new chat's account and model on its own device.
    pub(crate) fn sync_draft_selection(&mut self) {
        let current = DraftModel {
            instance_id: self.selected_provider_instance_id.clone(),
            model: self.selected_model.clone(),
            thinking: self.selected_thinking,
        };
        if let Some(next) = fit_selection(self.instances_for(self.draft_env()), &current) {
            self.selected_provider_instance_id = next.instance_id;
            self.selected_model = next.model;
            self.selected_thinking = next.thinking;
        }
    }

    // -------------------- Folders of another device --------------------

    pub(crate) fn pick_new_thread_folder(&mut self, projects: bool, cx: &mut Context<Self>) {
        let env_id = self.draft_env().unwrap_or_default().to_owned();
        self.select_folder_device(env_id, projects, cx);
    }

    pub(crate) fn select_folder_device(&mut self, env_id: String, projects: bool, cx: &mut Context<Self>) {
        let start = if self.draft_env() == Some(&env_id) { self.new_thread_cwd.clone() } else { String::new() };
        self.folder_browse = Some(FolderBrowse {
            env_id, projects, seq: 0, listing: None, error: None, creating: false, loading: false,
        });
        self.folder_path_input.update(cx, |input, cx| input.set_text(start.clone(), cx));
        if !projects {
            self.browse_folder(start, cx);
        }
        cx.notify();
    }

    pub(crate) fn pick_system_folder(&mut self, env_id: String, cx: &mut Context<Self>) {
        self.folder_browse = None;
        cx.notify();
        let picked = crate::platform::platform().pick_folder();
        cx.spawn(async move |this, cx| {
            if let Some(dir) = picked.await {
                let _ = this.update(cx, |this, cx| this.set_draft_target(env_id, dir, cx));
            }
        }).detach();
    }

    pub(crate) fn browse_folder(&mut self, dir: String, cx: &mut Context<Self>) {
        self.open_folder(dir, false, None, cx);
    }

    pub(crate) fn browse_typed_folder(&mut self, dir: String, cx: &mut Context<Self>) {
        self.open_folder(dir, true, None, cx);
    }

    pub(crate) fn create_folder(&mut self, cx: &mut Context<Self>) {
        let Some(b) = self.folder_browse.as_ref().filter(|b| b.creating && !b.loading) else { return };
        let Some(parent) = b.listing.as_ref().map(|l| l.dir.clone()) else { return };
        if self.folder_path_input.read(cx).text() != parent {
            if let Some(b) = self.folder_browse.as_mut() {
                b.error = Some("路徑已變更，請先按「前往」確認位置".into());
            }
            cx.notify();
            return;
        }
        let name = self.folder_name_input.read(cx).text().trim().to_owned();
        self.open_folder(parent, true, Some(name), cx);
    }

    fn open_folder(&mut self, dir: String, typed: bool, name: Option<String>, cx: &mut Context<Self>) {
        let Some(b) = self.folder_browse.as_ref() else { return };
        if b.projects || b.loading && b.creating { return; }
        let base = self.base_url_for_env(&b.env_id);
        self.folder_browse_seq += 1;
        let seq = self.folder_browse_seq;
        let b = self.folder_browse.as_mut().unwrap();
        b.seq = seq;
        b.loading = base.is_ok();
        b.creating = name.is_some();
        b.error = base.as_ref().err().cloned();
        cx.notify();
        let Ok(base) = base else { return };
        let (api, tx) = (self.api.clone(), self.ui_tx.clone());
        self.rt.spawn(async move {
            let result = match name {
                Some(name) => api.create_folder(&dir, &name, base.as_deref()).await,
                None => api.browse_dirs(&dir, typed, base.as_deref()).await,
            }.map_err(|e| e.to_string());
            let _ = tx.send(UiSignal::FolderBrowsed { seq, result });
        });
    }

    pub(crate) fn handle_folder_browsed(&mut self, seq: u64, result: Result<DirListing, String>, cx: &mut Context<Self>) {
        let Some(browse) = self.folder_browse.as_mut().filter(|b| b.seq == seq) else { return };
        browse.loading = false;
        match result {
            Ok(listing) => {
                browse.creating = false;
                browse.error = None;
                let dir = listing.dir.clone();
                browse.listing = Some(listing);
                self.folder_path_input.update(cx, |input, cx| input.set_text(dir, cx));
            }
            Err(error) => browse.error = Some(error),
        }
        cx.notify();
    }

    // -------------------- Connections --------------------

    pub(super) fn thread_versions(&self) -> ThreadVersions {
        self.threads.iter().map(|t| (t.id.clone(), t.updated_at.clone())).collect()
    }

    /// Catches up with whatever the directly connected device did while disconnected.
    /// Reads the conversations of every device again, after somebody pulled the list down.
    pub(crate) fn refresh_threads(&mut self) {
        if self.phone.refreshing {
            return;
        }
        self.phone.refreshing = true;
        self.peers_to_refresh.extend(self.peer_links.keys().cloned());
        self.sync_peer_connections();
        let before = self.thread_versions();
        let (api, tx) = (self.api.clone(), self.ui_tx.clone());
        let socket_id = self.remote.socket_id;
        self.rt.spawn(async move {
            // Long enough to see that something happened.
            let shown = tokio::time::sleep(std::time::Duration::from_millis(500));
            let (result, ()) = tokio::join!(api.bootstrap(None), shown);
            let result = result.map_err(|error| error.to_string()).map(|snapshot| {
                let _ = tx.send(UiSignal::PrimaryRefreshed { socket_id, snapshot: Box::new(snapshot), before });
            });
            let _ = tx.send(UiSignal::ThreadsRefreshed(result));
        });
    }

    pub(crate) fn refresh_primary(&mut self) {
        let before = self.thread_versions();
        let (api, tx) = (self.api.clone(), self.ui_tx.clone());
        let socket_id = self.remote.socket_id;
        self.rt.spawn(async move {
            if let Ok(snapshot) = api.bootstrap(None).await {
                let _ = tx.send(UiSignal::PrimaryRefreshed { socket_id, snapshot: Box::new(snapshot), before });
            }
        });
    }

    pub(crate) fn handle_primary_refreshed(
        &mut self, snap: BootstrapSnapshot, before: &ThreadVersions, cx: &mut Context<Self>,
    ) {
        // A different device behind the same address needs a full start, not a merge.
        if !self.is_primary_env(&snap.environment.id) {
            if self.remote.connected {
                self.reject_pairing(cx);
                return;
            }
            let _ = self.ui_tx.send(UiSignal::BootstrapLoaded(Box::new(snap)));
            return;
        }
        let env_id = snap.environment.id.clone();
        if self.local_environment.is_some() {
            self.local_environment = Some(snap.environment.clone());
        }
        self.primary_environment = Some(snap.environment);
        self.daemon_error = None;
        self.settings = snap.settings;
        self.instances = snap.instances;
        self.runtimes = snap.runtimes;
        self.replace_env_rows(&env_id, snap.projects, snap.usage, snap.processes);
        for id in merge_threads(&env_id, &mut self.threads, snap.threads, before) {
            self.remove_thread_local(&id, cx);
        }
        self.sync_draft_selection();
        self.retry_histories_of(&env_id);
        self.handle_peers_updated(snap.peers, cx);
    }

    fn replace_env_rows(
        &mut self, env_id: &str, projects: Option<Vec<Project>>,
        usage: Vec<ProviderUsageSnapshot>, processes: Vec<TrackedProcess>,
    ) {
        self.projects.retain(|p| p.environment_id != env_id);
        self.projects.extend(projects.unwrap_or_default());
        self.usage.retain(|u| u.environment_id != env_id);
        self.usage.extend(usage);
        self.processes.retain(|p| p.environment_id != env_id);
        self.processes.extend(processes);
    }

    /// The background service reports its own view every 30 seconds. A connection that works
    /// from here outranks it, and must survive it.
    pub(crate) fn handle_peers_updated(&mut self, mut peers: Vec<EnvironmentPeer>, cx: &mut Context<Self>) {
        if self.remote.connected {
            for old in &self.peers {
                if self.paired_hosts.host(&old.id).is_some() && !peers.iter().any(|p| p.id == old.id) {
                    peers.push(old.clone());
                }
            }
        }
        for peer in &mut peers {
            if let Some(link) = self.peer_links.get(&peer.id).filter(|l| l.connected) {
                peer.status = "online".into();
                peer.active_url = Some(link.url.clone());
            }
        }
        let removed: Vec<String> = self
            .peers
            .iter()
            .filter(|old| !peers.iter().any(|p| p.id == old.id))
            .map(|p| p.id.clone())
            .collect();
        for id in removed {
            self.forget_peer(&id, cx);
        }
        self.peers = peers;
        self.sync_peer_connections();
    }

    pub(crate) fn handle_peer_linked(&mut self, peer: EnvironmentPeer) {
        self.peers_to_refresh.insert(peer.id.clone());
        self.peers.retain(|p| p.id != peer.id);
        self.peers.push(peer);
        self.sync_peer_connections();
    }

    /// Drops everything that belongs to a device that is no longer paired.
    pub(crate) fn forget_peer(&mut self, id: &str, cx: &mut Context<Self>) {
        self.peer_sync_gen = self.peer_sync_gen.wrapping_add(1);
        self.close_link(id);
        if let Some(removed) = self.peers.iter().find(|p| p.id == id) {
            for url in removed.active_url.iter().chain(&removed.urls) {
                self.api.remove_origin_token(url);
            }
        }
        self.peers.retain(|p| p.id != id);
        self.peers_to_refresh.remove(id);
        self.offline.connecting.remove(id);
        self.peer_instances.remove(id);
        self.remote.member_settings.remove(id);
        if self.remote.managed_id.as_deref() == Some(id) {
            self.remote.managed_id = None;
            self.active_pair_bundle = None;
            self.tunnel_token_input.update(cx, |i, cx| i.clear(cx));
            let hostname = self.settings.tunnel_hostname.clone();
            self.tunnel_hostname_input.update(cx, |i, cx| i.set_text(hostname, cx));
        }
        self.peer_auto_resume.remove(id);
        self.replace_env_rows(id, None, Vec::new(), Vec::new());
        let threads: Vec<String> =
            self.threads.iter().filter(|t| t.environment_id == id).map(|t| t.id.clone()).collect();
        for thread_id in threads {
            self.remove_thread_local(&thread_id, cx);
        }
        if self.draft_env_id.as_deref() == Some(id) {
            if let Some(primary) = self.primary_environment.as_ref().map(|e| e.id.clone()) {
                self.set_draft_target(primary, String::new(), cx);
            }
        }
        if self.filter_env.as_deref() == Some(id) {
            self.filter_env = None;
        }
    }

    pub(super) fn peer_link_works(&self, id: &str) -> bool {
        self.peer_links.get(id).is_some_and(|link| link.connected)
    }

    pub(super) fn close_link(&mut self, id: &str) {
        if let Some(link) = self.peer_links.remove(id) {
            let _ = link.tx.send(WsCommand::Shutdown);
        }
    }

    pub(crate) fn handle_peer_offline(&mut self, sync_gen: u64, id: &str) {
        if sync_gen != self.peer_sync_gen {
            return;
        }
        self.close_link(id);
        self.peers_to_refresh.remove(id);
        if let Some(peer) = self.peers.iter_mut().find(|p| p.id == id) {
            peer.active_url = None;
            peer.status = "offline".to_string();
        }
        self.offline.connecting.remove(id);
    }

    pub(crate) fn handle_peer_connection(&mut self, peer_id: String, link_id: u64, connected: bool) {
        let Some(link) = self.peer_links.get_mut(&peer_id).filter(|l| l.id == link_id) else { return };
        link.connected = connected;
        if let Some(peer) = self.peers.iter_mut().find(|p| p.id == peer_id) {
            peer.status = if connected { "online" } else { "offline" }.into();
        }
        if connected {
            // Updates sent before the subscription, or during an outage, never arrive by themselves.
            self.peers_to_refresh.insert(peer_id);
            if self.remote.connected && self.primary_was_lost {
                self.connect_members(None, false);
            }
            self.sync_peer_connections();
        }
    }

    /// Checks all paired devices at once. A connected device is left alone unless a refresh was
    /// asked for. Identity is verified through `/api/health` BEFORE any Bearer token is attached.
    pub(crate) fn sync_peer_connections(&mut self) {
        self.peer_sync_gen = self.peer_sync_gen.wrapping_add(1);
        let sync_gen = self.peer_sync_gen;
        if self.remote.connected && self.primary_environment.is_none() { return; }
        let api = self.api.clone();
        let ui_tx = self.ui_tx.clone();
        let primary_origin = crate::api::origin_of(api.base_url());
        let peers: Vec<EnvironmentPeer> = self
            .peers
            .iter()
            .filter(|p| !p.is_local && !self.is_primary_env(&p.id))
            .cloned()
            .collect();
        let live: HashMap<String, String> = self
            .peer_links
            .iter()
            .filter(|(id, link)| link.connected && !self.peers_to_refresh.contains(*id))
            .map(|(id, link)| (id.clone(), link.url.clone()))
            .collect();
        let before = self.thread_versions();
        let unanswered = self.offline.connecting.clone();

        self.rt.spawn(async move {
            if let Ok(ids) = api.group_members().await {
                let _ = ui_tx.send(UiSignal::GroupMembers(sync_gen, ids));
            }
            let Ok(grants) = api.get_peer_connections().await else {
                for peer_id in unanswered {
                    let _ = ui_tx.send(UiSignal::PeerOffline { sync_gen, peer_id });
                }
                return;
            };
            let _ = ui_tx.send(UiSignal::GroupGrants(sync_gen, grants.clone()));
            let checks = peers.into_iter().map(|peer| {
                let grant = grants.iter().find(|g| g.id == peer.id);
                let (api, ui_tx, live, before) = (&api, &ui_tx, &live, &before);
                let primary_origin = &primary_origin;
                async move {
                    if let Some(url) = live.get(&peer.id) {
                        return crate::api::origin_of(url);
                    }
                    let usable = |url: &&String| {
                        !url.trim().is_empty() && crate::api::origin_of(url) != *primary_origin
                    };
                    let preferred = peer.active_url.as_ref().filter(usable);
                    let others: HashSet<&String> = peer
                        .urls
                        .iter()
                        .chain(grant.into_iter().flat_map(|g| &g.urls))
                        .filter(usable)
                        .filter(|url| Some(*url) != preferred)
                        .collect();
                    if let Some(url) = api.find_peer_url(&peer.id, preferred, others).await {
                        if let Some(g) = grant.filter(|g| !g.token.trim().is_empty()) {
                            api.set_origin_token(&url, g.token.clone());
                        }
                        if let Ok(snapshot) = api.bootstrap(Some(&url)).await {
                            if snapshot.environment.id == peer.id {
                                let origin = crate::api::origin_of(&url);
                                let _ = ui_tx.send(UiSignal::PeerSnapshotLoaded {
                                    sync_gen,
                                    peer_id: peer.id,
                                    active_url: url,
                                    snapshot: Box::new(snapshot),
                                    before: before.clone(),
                                });
                                return origin;
                            }
                        }
                    }
                    let _ = ui_tx.send(UiSignal::PeerOffline { sync_gen, peer_id: peer.id });
                    None
                }
            });
            let origins = futures_util::future::join_all(checks).await.into_iter().flatten().collect();
            let _ = ui_tx.send(UiSignal::PeerSyncDone { sync_gen, origins });
        });
    }

    /// Only the newest check may drop tokens. An older one does not know the newer addresses.
    pub(crate) fn handle_peer_sync_done(&mut self, sync_gen: u64, origins: &HashSet<String>) {
        if sync_gen == self.peer_sync_gen {
            let mut keep = origins.clone();
            keep.extend(self.peer_links.values().filter_map(|link| crate::api::origin_of(&link.url)));
            self.api.retain_verified_origins(&keep);
        }
    }

    pub(crate) fn handle_peer_snapshot(
        &mut self, sync_gen: u64, peer_id: String, active_url: String,
        snapshot: BootstrapSnapshot, before: &ThreadVersions, cx: &mut Context<Self>,
    ) {
        if sync_gen != self.peer_sync_gen {
            return;
        }
        let Some(peer) = self.peers.iter_mut().find(|p| p.id == peer_id) else { return };
        let was_offline = peer.status != "online" || !self.peer_links.contains_key(&peer_id);
        peer.active_url = Some(active_url.clone());
        peer.status = "online".to_string();
        self.peers_to_refresh.remove(&peer_id);
        self.offline.connecting.remove(&peer_id);
        self.peer_instances.insert(peer_id.clone(), snapshot.instances);
        self.peer_auto_resume.insert(peer_id.clone(), snapshot.settings.auto_resume_enabled);
        self.remote.member_settings.insert(peer_id.clone(), snapshot.settings);
        self.replace_env_rows(&peer_id, snapshot.projects, snapshot.usage, snapshot.processes);
        for id in merge_threads(&peer_id, &mut self.threads, snapshot.threads, before) {
            self.remove_thread_local(&id, cx);
        }
        self.sync_draft_selection();

        if was_offline {
            let open: Vec<_> = self.layout.panes.iter().flatten().filter(|id| {
                self.threads.iter().any(|t| &t.id == *id && t.environment_id == peer_id)
            }).cloned().collect();
            for id in open { self.fetch_thread_history(id); }
        }
        self.retry_histories_of(&peer_id);
        self.save_offline(true);
        let token = self.api.token_for_url(&active_url);
        let reusable = self.peer_links.get(&peer_id).is_some_and(|l| l.url == active_url && l.token == token);
        if !reusable {
            self.open_link(peer_id, active_url, token);
        }
    }

    fn open_link(&mut self, peer_id: String, url: String, token: Option<String>) {
        self.close_link(&peer_id);
        self.next_link_id += 1;
        let id = self.next_link_id;
        let (tx, mut events) = crate::ws::spawn_socket(self.rt.handle(), url.clone(), token.clone(),
            Some((self.api.clone(), peer_id.clone())));
        let ui_tx = self.ui_tx.clone();
        let source = peer_id.clone();
        self.rt.spawn(async move {
            while let Some(event) = events.recv().await {
                let Some(signal) = peer_signal(&source, id, event) else { continue };
                if ui_tx.send(signal).is_err() {
                    break;
                }
            }
        });
        // A new socket has no subscriptions, including for panes that stayed open.
        for thread in self.threads.iter().filter(|t| t.environment_id == peer_id) {
            if let Some(events) = self.events_by_thread.get(&thread.id) {
                let _ = tx.send(WsCommand::SubscribeThread {
                    thread_id: thread.id.clone(),
                    after_seq: events.iter().map(|e| e.seq).max().unwrap_or(0),
                });
            }
        }
        self.peer_links.insert(peer_id, PeerLink { tx, id, url, token, connected: false });
    }
}

/// A paired device must never replace the settings, accounts, device list or connection
/// status of the directly connected one.
fn peer_signal(source: &str, link_id: u64, event: WsEvent) -> Option<UiSignal> {
    let id = source.to_string();
    Some(match event {
        WsEvent::PairingRejected => UiSignal::PeerConnection { peer_id: id, link_id, connected: false },
        WsEvent::State(WsConnectionState::Connecting) => return None,
        WsEvent::State(state) => UiSignal::PeerConnection {
            peer_id: id, link_id, connected: state == WsConnectionState::Connected,
        },
        WsEvent::Message(message) => match message {
            WsServerMessage::UsageUpdated { usage } => UiSignal::PeerUsage(id, usage),
            WsServerMessage::ProcessesUpdated { processes } => UiSignal::PeerProcesses(id, processes),
            WsServerMessage::InstancesUpdated { instances } => UiSignal::PeerInstances(id, instances),
            WsServerMessage::SettingsUpdated { settings } => {
                UiSignal::PeerAutoResume(id, settings.auto_resume_enabled)
            }
            WsServerMessage::ThreadUpsert { ref thread, .. } if thread.environment_id != source => return None,
            WsServerMessage::ThreadUpsert { .. }
            | WsServerMessage::ThreadEvent { .. }
            | WsServerMessage::FormRequested { .. }
            | WsServerMessage::ThreadDeleted { .. }
            | WsServerMessage::ThreadResync { .. } => UiSignal::WsEvent(WsEvent::Message(message)),
            _ => return None,
        },
    })
}

pub fn folder_name(path: &str) -> String {
    // Paths of another device can use either separator.
    path.rsplit(['\\', '/'])
        .find(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| Path::new(path).display().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn account(id: &str, models: &[&str]) -> ProviderInstance {
        serde_json::from_value(json!({
            "id": id, "name": id, "displayName": id, "badge": "", "driver": "claude", "configMode": "shared",
            "defaultModel": models.last(),
            "models": models.iter().map(|m| json!({
                "id": m, "label": m, "thinkingLevels": ["low", "high"], "defaultThinkingLevel": "high",
            })).collect::<Vec<_>>(),
        })).unwrap()
    }

    fn thread(id: &str, env: &str, updated: &str) -> Thread {
        serde_json::from_value(json!({
            "id": id, "environmentId": env, "title": id, "providerInstanceId": "i",
            "providerDriver": "claude", "updatedAt": updated,
        })).unwrap()
    }

    #[test]
    fn a_shared_account_id_does_not_carry_a_model_to_another_device() {
        let current = DraftModel {
            instance_id: Some("inst_claude_shared".into()), model: "opus".into(), thinking: ThinkingLevel::Max,
        };
        assert!(fit_selection(&[account("inst_claude_shared", &["opus", "sonnet"])], &current).is_none());
        let next = fit_selection(&[account("inst_claude_shared", &["haiku", "sonnet"])], &current).unwrap();
        assert_eq!(next.instance_id.as_deref(), Some("inst_claude_shared"));
        assert_eq!(next.model, "sonnet");
        assert_eq!(next.thinking, ThinkingLevel::High);
        let next = fit_selection(&[account("other", &["opus"])], &current).unwrap();
        assert_eq!(next.instance_id.as_deref(), Some("other"));
        assert!(fit_selection(&[], &current).is_none());
    }

    #[test]
    fn a_snapshot_keeps_live_updates_and_other_devices() {
        let before: ThreadVersions = [("same", "1"), ("live", "1"), ("gone", "1"), ("deleted", "1")]
            .map(|(id, at)| (id.to_string(), at.to_string())).into();
        let mut current = vec![
            thread("same", "pc", "1"), thread("live", "pc", "3"), thread("gone", "pc", "1"),
            thread("created", "pc", "3"), thread("elsewhere", "laptop", "1"),
        ];
        let incoming = ["same", "live", "deleted", "new"].map(|id| thread(id, "pc", "2")).to_vec();
        assert_eq!(merge_threads("pc", &mut current, incoming, &before), ["gone"]);
        let rows: Vec<_> = current.iter().map(|t| (t.id.as_str(), t.updated_at.as_str())).collect();
        assert_eq!(rows, [("same", "2"), ("live", "3"), ("created", "3"), ("elsewhere", "1"), ("new", "2")]);
    }

    #[test]
    fn switching_devices_finds_the_same_repository_or_nothing() {
        let project = |env: &str, path: &str, key: Option<&str>, missing: bool| -> Project {
            serde_json::from_value(json!({
                "id": path, "environmentId": env, "name": "p", "monogram": "P", "path": path,
                "repoKey": key, "missing": missing,
            })).unwrap()
        };
        let projects = [
            project("pc", "C:\\a", Some("a"), false), project("laptop", "D:\\gone", Some("a"), true),
            project("laptop", "D:\\a", Some("a"), false), project("pc", "C:\\b", None, false),
        ];
        assert_eq!(project_on(&projects, ("pc", "C:\\a"), "laptop").as_deref(), Some("D:\\a"));
        assert_eq!(project_on(&projects, ("pc", "C:\\b"), "laptop"), None);
        assert_eq!(project_on(&projects, ("pc", "C:\\a"), "phone"), None);
    }
}
