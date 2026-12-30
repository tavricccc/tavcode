//! Remote-only launch. A session uses the same bootstrap and socket handlers as desktop.
use super::{ApiClient, BootstrapSnapshot, DaemonConfig, TavcodeApp, UiSignal, WsEvent, platform};
use crate::pairing::{
    PairedHostStore, ParsedPairingInput, parse_remote_pairing, redeem_pairing_input,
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
    pub help: bool,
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
    store: &mut PairedHostStore,
) -> Result<Connection> {
    let (url, id, token) = if let Some(input) = input {
        let api = ApiClient::new("", None);
        let (url, redeemed) = redeem_pairing_input(&api, &input)
            .await
            .context("無法配對，請確認網址和配對碼是否有效")?;
        store.remember_redeemed(&redeemed, &url, input.name.as_deref(), false);
        platform()
            .save_credential(&url, &redeemed.token)
            .context("無法將授權存入鑰匙圈，請重新產生配對碼")?;
        if let Err(error) = store.save(&platform().data_dir(), false) {
            platform()
                .delete_credential(&url)
                .context("無法清除未完成的配對授權")?;
            return Err(error).context("無法儲存配對資料");
        }
        (url, redeemed.environment_id, redeemed.token)
    } else {
        let host = store.current_host().ok_or(Rejected)?;
        let url = host.usable_urls(false).into_iter().next().ok_or(Rejected)?;
        let token = platform()
            .load_credential(&url)
            .context("無法讀取鑰匙圈")?
            .filter(|t| !t.trim().is_empty())
            .ok_or(Rejected)?;
        (url, host.environment_id.clone(), token)
    };
    let api = ApiClient::new(&url, Some(token.clone()));
    if !api.matches_host(&id, &url).await? || !api.verify_host_auth(&url).await? {
        return Err(Rejected.into());
    }
    let snapshot = api.bootstrap(None).await.context("無法載入對話")?;
    ensure!(snapshot.environment.id == id, Rejected);
    Ok(Connection {
        config: DaemonConfig::remote(&url, Some(token)),
        api,
        snapshot,
    })
}

fn forget(store: &PairedHostStore) -> Result<()> {
    if let Some(host) = store.current_host() {
        if let Some(url) = host.usable_urls(false).first() {
            platform()
                .delete_credential(url)
                .context("無法清除鑰匙圈授權")?;
        }
        OfflineCache::new(&platform().data_dir(), &host.environment_id)
            .remove()
            .context("無法清除離線對話")?;
    }
    PairedHostStore::default()
        .save(&platform().data_dir(), false)
        .context("無法清除配對資料")
}

impl TavcodeApp {
    pub fn resume_pairing(&mut self) {
        if self.daemon_cfg.is_unpaired() && self.paired_hosts.current_host().is_some() {
            self.begin_pairing(None);
        }
    }

    pub(super) fn pair(&mut self, cx: &mut Context<Self>) {
        if self.paired_hosts.current_host().is_some() {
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
        self.paired_hosts = PairedHostStore::load(&platform().data_dir());
        let connection = match result {
            Ok(c) => c,
            Err(e) if e.is::<Rejected>() => return self.reject_pairing(cx),
            Err(e) => {
                self.remote.retry = self.paired_hosts.current_host().is_some();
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
        let message = forget(&self.paired_hosts)
            .err()
            .map(|e| e.to_string())
            .unwrap_or_else(|| Rejected.to_string());
        self.remote.reset = Some(Some(message));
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
