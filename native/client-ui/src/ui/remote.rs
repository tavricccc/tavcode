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
) -> Result<Connection> {
    use futures_util::StreamExt;
    if let Some(input) = input {
        let api = ApiClient::new("", None);
        let (url, redeemed) = redeem_pairing_input(&api, &input).await
            .context("無法配對，請確認網址和配對碼是否有效")?;
        store.remember_redeemed(&redeemed, &url, input.name.as_deref(), false);
        platform().save_credential(&url, &redeemed.token)?;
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
    while let Some(result) = ready.next().await {
        match result {
            Ok(connection) => return Ok(connection),
            Err(error) => failure = error,
        }
    }
    Err(failure)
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
    pub(super) fn remember_members(&mut self, grants: &[crate::protocol::PeerConnectionGrant]) -> Result<()> {
        let mut group = self.paired_hosts.clone();
        group.merge_peer_grants(grants);
        for host in &mut group.hosts {
            if let Some(token) = host.token.take() {
                platform().save_credential(&format!("member:{}", host.environment_id), &token)?;
            }
        }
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
        self.remote.retry = false;
        self.remote.error = None;
        self.remote.confirm_forget = false;
        let mut store = self.paired_hosts.clone();
        let tx = self.ui_tx.clone();
        self.rt.spawn(async move {
            let result = connect(input, &mut store).await;
            let _ = tx.send(UiSignal::RemoteReady(Box::new(result)));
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
                }
                return;
            }
        };
        self.daemon_cfg = connection.config;
        self.api = connection.api;
        self.remote.connected = true;
        self.peer_url_input.update(cx, |i, cx| i.clear(cx));
        self.peer_code_input.update(cx, |i, cx| i.clear(cx));
        let (tx, rx) = crate::ws::spawn_socket(
            self.rt.handle(),
            self.daemon_cfg.base_url.clone(),
            self.daemon_cfg.auth_token.clone(),
            Some((self.api.clone(), connection.snapshot.environment.id.clone())),
        );
        self.ws_tx = Some(tx);
        Self::forward_socket(&self.rt, self.ui_tx.clone(), rx);
        self.handle_signal(UiSignal::BootstrapLoaded(Box::new(connection.snapshot)), cx);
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
        } else {
            match forget(&self.paired_hosts) {
                Ok(()) => self.remote.reset = Some(None),
                Err(e) if self.remote.connected => self.toast(e.to_string(), true),
                Err(e) => self.remote.error = Some(e.to_string()),
            }
        }
        cx.notify();
    }
}
