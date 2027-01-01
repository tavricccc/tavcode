//! Remote-only launch. A session uses the same bootstrap and socket handlers as desktop.
use super::{ApiClient, BootstrapSnapshot, DaemonConfig, TavcodeApp, UiSignal, WsEvent, platform};
use crate::pairing::{
    DeviceGroup, ParsedPairingInput, parse_remote_pairing, redeem_pairing_input,
};
use crate::offline_cache::OfflineCache;
use anyhow::{Context as _, Result, ensure};
use gpui::Context;
use tokio::sync::mpsc;

pub(super) fn draft_dir(id: &str) -> std::path::PathBuf {
    let key: String = id.bytes().map(|b| format!("{b:02x}")).collect();
    platform().data_dir().join("drafts").join(key)
}

#[derive(Default)]
pub(super) struct RemoteSession {
    pub generation: u64,
    pub socket_id: u64,
    pub managed_id: Option<String>,
    pub member_settings: std::collections::HashMap<String, crate::protocol::AppSettings>,
    pub mobiles: Vec<String>,
    pub help: bool,
    pub manual: bool,
    pub busy: bool,
    pub connected: bool,
    pub retry: bool,
    pub confirm_forget: bool,
    pub error: Option<String>,
    pub reset: Option<Option<String>>,
}

pub struct Connection {
    config: DaemonConfig,
    api: ApiClient,
    snapshot: BootstrapSnapshot,
}

#[derive(Debug)]
struct Rejected;

impl std::fmt::Display for Rejected {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("電腦身分已變更或授權已失效，請重新配對")
    }
}
impl std::error::Error for Rejected {}

async fn connect(
    input: Option<ParsedPairingInput>,
    store: &mut DeviceGroup,
    tx: &mpsc::UnboundedSender<UiSignal>,
    generation: u64,
    initial: bool,
    before: &super::peers::ThreadVersions,
) -> Result<()> {
    use futures_util::StreamExt;
    if let Some(input) = input {
        let api = ApiClient::new("", None);
        let (url, redeemed) = redeem_pairing_input(&api, &input).await
            .context("無法配對，請確認網址和配對碼是否有效")?;
        store.remember_redeemed(&redeemed, &url, input.name.as_deref(), false);
        // Store independent credentials before declaring pairing complete. Never
        // require another computer to be online to use the invitation itself.
        let invited = ApiClient::new(&url, Some(redeemed.token));
        if let Ok(Ok(grants)) = tokio::time::timeout(
            std::time::Duration::from_secs(5), invited.get_peer_connections(),
        ).await {
            store.merge_peer_grants(&grants);
        }
        save_member_tokens(store)?;
        store.save(&platform().data_dir(), false)?;
    }
    let mut failure = anyhow::anyhow!("目前無法連上群組內的電腦");
    for host in &mut store.hosts {
        if let Some(url) = host.urls.first() {
            let key = format!("member:{}", host.environment_id);
            match platform().load_credential(&key).and_then(|token| match token {
                Some(_) => Ok(token),
                None => platform().load_credential(url),
            }) {
                Ok(token) => host.token = token,
                Err(error) => failure = error,
            }
        }
    }
    let mut ready = store.verified_routes(false).map(|(id, url, token)| async move {
        let api = ApiClient::new(&url, Some(token.clone()));
        let snapshot = api.bootstrap(None).await.context("無法載入對話")?;
        ensure!(snapshot.environment.id == id, Rejected);
        Ok::<_, anyhow::Error>(Connection {
            config: DaemonConfig::remote(&url, Some(token)),
            api,
            snapshot,
        })
    }).buffer_unordered(8);
    let mut seen = std::collections::HashSet::new();
    while let Some(result) = ready.next().await {
        match result {
            Ok(connection) => {
                let first = seen.is_empty();
                if !seen.insert(connection.snapshot.environment.id.clone()) { continue; }
                let signal = if first && initial {
                    UiSignal::RemoteReady(Box::new(Ok(connection)))
                } else {
                    UiSignal::MemberReady(generation, Box::new(connection), before.clone())
                };
                if tx.send(signal).is_err() { break; }
            }
            Err(error) => failure = error,
        }
    }
    if seen.is_empty() { Err(failure) } else { Ok(()) }
}

fn save_member_tokens(store: &mut DeviceGroup) -> Result<()> {
    for host in &mut store.hosts {
        if let Some(token) = host.token.take() {
            let key = format!("member:{}", host.environment_id);
            if platform().load_credential(&key)?.as_deref() != Some(&token) {
                platform().save_credential(&key, &token)?;
            }
        }
    }
    Ok(())
}

fn forget(store: &DeviceGroup) -> Result<()> {
    for host in &store.hosts {
        let key = format!("member:{}", host.environment_id);
        if platform().load_credential(&key)?.is_some() {
            platform().delete_credential(&key)?;
        } else if let Some(url) = host.usable_urls(false).first() {
            platform()
                .delete_credential(url)
                .context("無法清除鑰匙圈授權")?;
        }
    }
    if let Some(group) = &store.group_id {
        OfflineCache::new(&platform().data_dir(), group)
            .remove()
            .context("無法清除離線對話")?;
    }
    DeviceGroup::default()
        .save(&platform().data_dir(), false)
        .context("無法清除配對資料")
}

impl TavcodeApp {
    pub(super) fn remove_saved_member(&mut self, id: &str) {
        if !self.remote.connected { return; }
        self.remote.generation += 1;
        self.paired_hosts.hosts.retain(|host| host.environment_id != id);
        if self.is_primary_env(id) {
            self.remote.socket_id += 1;
            if let Some(tx) = self.ws_tx.take() {
                let _ = tx.send(crate::ws::WsCommand::Shutdown);
            }
            self.api.remove_origin_token(&self.daemon_cfg.base_url);
            self.primary_environment = None;
            self.primary_was_lost = true;
            self.ws_state = crate::ws::WsConnectionState::Disconnected;
            self.connect_members(None, false);
        }
        if let Err(e) = self.paired_hosts.save(&platform().data_dir(), false) {
            self.toast(format!("無法儲存群組：{e}"), true);
        }
        if let Err(e) = platform().delete_credential(&format!("member:{id}")) {
            self.toast(format!("無法清除裝置授權：{e}"), true);
        }
    }

    pub(super) fn remember_members(&mut self, grants: &[crate::protocol::PeerConnectionGrant]) -> Result<()> {
        let mut group = self.paired_hosts.clone();
        group.merge_peer_grants(grants);
        save_member_tokens(&mut group)?;
        if group != self.paired_hosts {
            group.save(&platform().data_dir(), false)?;
            self.paired_hosts = group;
        }
        Ok(())
    }

    pub fn start_group(&mut self, cx: &mut Context<Self>) {
        if !self.paired_hosts.is_empty() {
            self.enter_offline(cx);
            self.resume_pairing();
        }
    }

    pub fn resume_pairing(&mut self) {
        if self.daemon_cfg.is_unpaired() && !self.paired_hosts.is_empty() {
            self.begin_pairing(None);
        }
    }

    pub(super) fn pair(&mut self, cx: &mut Context<Self>) {
        if !self.paired_hosts.is_empty() {
            self.resume_pairing();
        } else {
            match parse_remote_pairing(
                self.peer_url_input.read(cx).text(),
                self.peer_code_input.read(cx).text(),
            ) {
                Ok(input) => self.begin_pairing(Some(input)),
                Err(e) => self.remote.error = Some(e.to_string()),
            }
        }
        cx.notify();
    }

    fn begin_pairing(&mut self, input: Option<ParsedPairingInput>) {
        if self.remote.busy {
            return;
        }
        self.remote.busy = true;
        self.remote.confirm_forget = false;
        if input.is_some() {
            self.remote.retry = false;
            self.remote.error = None;
        }
        self.connect_members(input, true);
    }

    pub(super) fn connect_members(&mut self, input: Option<ParsedPairingInput>, initial: bool) {
        self.remote.generation += 1;
        let generation = self.remote.generation;
        let before = self.thread_versions();
        let mut store = self.paired_hosts.clone();
        let tx = self.ui_tx.clone();
        self.rt.spawn(async move {
            if let Err(error) = connect(input, &mut store, &tx, generation, initial, &before).await {
                if initial {
                    let _ = tx.send(UiSignal::RemoteReady(Box::new(Err(error))));
                }
            }
        });
    }

    pub(super) fn finish_pairing(&mut self, result: Result<Connection>, cx: &mut Context<Self>) {
        self.remote.busy = false;
        self.paired_hosts = DeviceGroup::load(&platform().data_dir());
        let connection = match result {
            Ok(c) => c,
            Err(e) => {
                self.remote.retry = !self.paired_hosts.is_empty();
                self.remote.error = Some(if self.remote.retry {
                    format!("連線失敗，將自動重試。{e}")
                } else {
                    e.to_string()
                });
                if self.remote.retry {
                    self.enter_offline(cx);
                    self.stop_waiting_for_devices();
                }
                return;
            }
        };
        self.remote.retry = false;
        self.remote.error = None;
        self.remote.confirm_forget = false;
        self.daemon_cfg = connection.config;
        self.api = connection.api;
        self.remote.connected = true;
        self.peer_url_input.update(cx, |i, cx| i.clear(cx));
        self.peer_code_input.update(cx, |i, cx| i.clear(cx));
        self.open_remote_socket(&connection.snapshot.environment.id);
        self.handle_signal(UiSignal::BootstrapLoaded(Box::new(connection.snapshot)), cx);
    }

    pub(super) fn member_ready(&mut self, generation: u64, connection: Connection,
        before: &super::peers::ThreadVersions, cx: &mut Context<Self>) {
        if generation != self.remote.generation || !self.remote.connected { return; }
        let id = connection.snapshot.environment.id.clone();
        let url = connection.config.base_url.clone();
        let Some(token) = connection.config.auth_token.clone() else { return };
        if self.primary_was_lost && !self.is_primary_env(&id) {
            // Move the default API only after a complete, verified snapshot.
            // Other member sockets, open conversations and drafts stay in place.
            self.close_link(&id);
            self.peer_instances.remove(&id);
            self.peer_auto_resume.remove(&id);
            self.peers.retain(|peer| peer.id != id);
            if let Some(mut old) = self.primary_environment.replace(connection.snapshot.environment.clone()) {
                old.is_local = false;
                old.status = "offline".into();
                old.active_url = None;
                self.peers.retain(|peer| peer.id != old.id);
                self.peers.push(old);
            }
            if self.remote.managed_id.as_deref().is_some_and(|selected| !self.peers.iter().any(|p| p.id == selected && p.status == "online")) {
                self.remote.managed_id = Some(id.clone());
                self.tunnel_token_input.update(cx, |i, cx| i.clear(cx));
                let hostname = connection.snapshot.settings.tunnel_hostname.clone();
                self.tunnel_hostname_input.update(cx, |i, cx| i.set_text(hostname, cx));
            }
            self.primary_was_lost = false;
            self.ws_state = crate::ws::WsConnectionState::Connecting;
            self.active_pair_bundle = None;
        }
        if self.is_primary_env(&id) {
            if self.daemon_cfg.base_url != url || self.ws_tx.is_none() || self.ws_state == crate::ws::WsConnectionState::Disconnected {
                self.api.switch_route(&url, token);
                self.daemon_cfg = connection.config;
                self.open_remote_socket(&id);
            }
            self.handle_primary_refreshed(connection.snapshot, before, cx);
            self.save_offline(true);
        } else {
            if !self.peers.iter().any(|p| p.id == id) {
                let mut peer = connection.snapshot.environment.clone();
                peer.is_local = false;
                self.peers.push(peer);
            }
            self.api.set_origin_token(&url, token);
            self.handle_peer_snapshot(self.peer_sync_gen, id, url, connection.snapshot, before, cx);
        }
    }

    fn open_remote_socket(&mut self, id: &str) {
        use crate::ws::WsCommand;
        if let Some(old) = self.ws_tx.take() { let _ = old.send(WsCommand::Shutdown); }
        self.remote.socket_id += 1;
        let socket_id = self.remote.socket_id;
        let (tx, mut rx) = crate::ws::spawn_socket(
            self.rt.handle(),
            self.daemon_cfg.base_url.clone(),
            self.daemon_cfg.auth_token.clone(),
            Some((self.api.clone(), id.to_owned())),
        );
        for thread in self.threads.iter().filter(|t| t.environment_id == id) {
            if let Some(events) = self.events_by_thread.get(&thread.id) {
                let _ = tx.send(WsCommand::SubscribeThread {
                    thread_id: thread.id.clone(),
                    after_seq: events.iter().map(|e| e.seq).max().unwrap_or(0),
                });
            }
        }
        self.ws_tx = Some(tx);
        let ui = self.ui_tx.clone();
        self.rt.spawn(async move {
            while let Some(event) = rx.recv().await {
                if ui.send(UiSignal::RemoteSocket(socket_id, event)).is_err() { break; }
            }
        });
    }

    pub(super) fn forward_socket(
        rt: &tokio::runtime::Runtime,
        tx: mpsc::UnboundedSender<UiSignal>,
        mut rx: mpsc::UnboundedReceiver<WsEvent>,
    ) {
        rt.spawn(async move {
            while let Some(event) = rx.recv().await {
                if tx.send(UiSignal::WsEvent(event)).is_err() {
                    break;
                }
            }
        });
    }

    pub(super) fn reject_pairing(&mut self, cx: &mut Context<Self>) {
        if self.remote.connected {
            self.primary_was_lost = true;
            self.connect_members(None, false);
        }
        self.remote.error = Some(Rejected.to_string());
        self.toast(Rejected.to_string(), true);
        cx.notify();
    }

    pub(super) fn forget_pairing(&mut self, cx: &mut Context<Self>) {
        if self.remote.busy {
            return;
        }
        self.remote.retry = false;
        if !self.remote.confirm_forget {
            self.remote.confirm_forget = true;
        } else if self.local_environment.is_some() {
            self.remote.busy = true;
            let api = self.api.clone();
            let tx = self.ui_tx.clone();
            self.rt.spawn(async move {
                let result = api.leave_group().await.map(|_| ()).map_err(|e| e.to_string());
                let _ = tx.send(UiSignal::LeftGroup(result));
            });
        } else {
            if self.remote.connected {
                let api = self.api.clone();
                self.rt.spawn(async move {
                    if let Err(error) = api.leave_group().await {
                        eprintln!("could not notify the group of local departure: {error}");
                    }
                });
            }
            match forget(&self.paired_hosts) {
                Ok(()) => self.remote.reset = Some(None),
                Err(e) if self.remote.connected => self.toast(e.to_string(), true),
                Err(e) => self.remote.error = Some(e.to_string()),
            }
        }
        cx.notify();
    }
}
