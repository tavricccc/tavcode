use super::{PROTOCOL, SILENCE_LIMIT, ToDevice, ToServer, limits, text};
use crate::error::{Diagnostic, UiError};
use crate::files::{BundleFiles, sha256};
use crate::manifest::Manifest;
use crate::snapshot::compile;
use futures_util::{SinkExt, StreamExt};
use notify::{RecursiveMode, Watcher};
use std::collections::HashMap;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{Mutex, mpsc, watch};
use tokio::time::Instant;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::handshake::server::{ErrorResponse, Request, Response};

/// Saves this close together become one update.
const QUIET: Duration = Duration::from_millis(60);
/// Constant saving still gets through this often.
const LONGEST_WAIT: Duration = Duration::from_millis(500);
/// No confusable characters, because people type it on a phone.
const CODE_ALPHABET: &[u8; 32] = b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789";
const CODE_LENGTH: usize = 8;
const PING_EVERY: Duration = Duration::from_secs(15);

#[derive(Debug, Clone)]
pub struct ServerOptions {
    pub address: SocketAddr,
    /// Needed by devices when set. Addresses other than this computer always get one.
    pub pairing_code: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum DevEvent {
    /// A valid save. `changed` lists the paths that differ from the revision before.
    Published { revision: u64, changed: Vec<String> },
    /// A broken save. Devices keep `revision`.
    Broken { revision: u64, problems: Vec<Diagnostic> },
    /// The files are back to what devices already show.
    Fixed { revision: u64 },
    Connected { device: String },
    Disconnected { device: String },
    Refused { address: SocketAddr, reason: String },
    Applied { device: String, revision: u64 },
    Failed { device: String, revision: u64, problems: Vec<Diagnostic> },
}

/// Serves until it is dropped.
pub struct DevServer {
    pub address: SocketAddr,
    pub pairing_code: Option<String>,
    pub events: mpsc::UnboundedReceiver<DevEvent>,
    tasks: Vec<tokio::task::JoinHandle<()>>,
    _watcher: notify::RecommendedWatcher,
}

impl Drop for DevServer {
    fn drop(&mut self) {
        self.tasks.iter().for_each(|task| task.abort());
    }
}

/// What devices should have. Replaced as a whole.
#[derive(Clone, Default)]
struct Published {
    revision: u64,
    manifest: Option<Arc<Manifest>>,
    contents: Arc<HashMap<String, Arc<[u8]>>>,
    problems: Vec<Diagnostic>,
}

struct Shared {
    published: watch::Sender<Published>,
    events: mpsc::UnboundedSender<DevEvent>,
    pairing_code: Option<String>,
    local_only: bool,
    /// Held while a wrong code is being answered, which limits guessing to one try per second
    /// however many connections are opened.
    guesses: Mutex<()>,
}

impl DevServer {
    pub async fn start(dir: &Path, options: ServerOptions) -> Result<Self, UiError> {
        let dir = dir.canonicalize()?;
        let local_only = options.address.ip().is_loopback();
        let pairing_code = match options.pairing_code {
            Some(code) if code.len() < CODE_LENGTH => {
                return Err(UiError::Config(format!("配對碼至少要 {CODE_LENGTH} 個字元")));
            }
            Some(code) => Some(code),
            None if local_only => None,
            None => Some(random_code()?),
        };
        let listener = TcpListener::bind(options.address).await?;
        let address = listener.local_addr()?;
        let (events, receiver) = mpsc::unbounded_channel();

        // Watch first, so nothing saved during the first read is missed.
        let (changed, changes) = mpsc::unbounded_channel();
        let mut watcher = notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
            // Reading the files must not count as a change.
            if !event.is_ok_and(|e| e.kind.is_access()) {
                let _ = changed.send(());
            }
        })
        .map_err(watch_error)?;
        watcher.watch(&dir, RecursiveMode::Recursive).map_err(watch_error)?;

        let shared = Arc::new(Shared {
            published: watch::Sender::new(Published::default()),
            events,
            pairing_code: pairing_code.clone(),
            local_only: local_only && pairing_code.is_none(),
            guesses: Mutex::new(()),
        });
        shared.reload(&dir);
        let tasks = vec![
            tokio::spawn(follow_changes(shared.clone(), dir, changes)),
            tokio::spawn(accept(shared, listener)),
        ];
        Ok(Self { address, pairing_code, events: receiver, tasks, _watcher: watcher })
    }
}

fn watch_error(e: notify::Error) -> UiError {
    UiError::Storage(std::io::Error::other(e))
}

fn random_code() -> Result<String, UiError> {
    let mut bytes = [0; CODE_LENGTH];
    getrandom::fill(&mut bytes).map_err(|e| UiError::Config(format!("無法產生配對碼：{e}")))?;
    Ok(bytes.iter().map(|b| CODE_ALPHABET[(b % 32) as usize] as char).collect())
}

async fn follow_changes(shared: Arc<Shared>, dir: PathBuf, mut changes: mpsc::UnboundedReceiver<()>) {
    while changes.recv().await.is_some() {
        let deadline = Instant::now() + LONGEST_WAIT;
        while Instant::now() < deadline {
            match tokio::time::timeout(QUIET, changes.recv()).await {
                Ok(Some(())) => {}
                Ok(None) => return,
                Err(_) => break,
            }
        }
        shared.reload(&dir);
    }
}

impl Shared {
    fn event(&self, event: DevEvent) {
        let _ = self.events.send(event);
    }

    fn reload(&self, dir: &Path) {
        let current = self.published.borrow().clone();
        let revision = current.revision;
        let result = BundleFiles::read_dir(dir).and_then(|files| {
            let (_, capabilities) = compile(&files)?;
            Ok((Manifest::describe(&files, &capabilities), files))
        });
        match result {
            Err(e) => {
                let problems = e.diagnostics();
                if problems != current.problems {
                    self.published.send_replace(Published { problems: problems.clone(), ..current });
                    self.event(DevEvent::Broken { revision, problems });
                }
            }
            Ok((manifest, _)) if current.manifest.as_deref() == Some(&manifest) => {
                if !current.problems.is_empty() {
                    self.published.send_replace(Published { problems: Vec::new(), ..current });
                    self.event(DevEvent::Fixed { revision });
                }
            }
            Ok((manifest, files)) => {
                let before = current.manifest.as_ref().map_or(&[][..], |m| &m.files);
                let gone = before.iter().filter(|old| !files.files.contains_key(&old.path)).map(|f| &f.path);
                let changed: Vec<String> =
                    manifest.files.iter().filter(|f| !before.contains(f)).map(|f| &f.path).chain(gone).cloned().collect();
                let contents = files.files.into_values().map(|bytes| (sha256(&bytes), bytes)).collect();
                let revision = revision + 1;
                self.published.send_replace(Published {
                    revision,
                    manifest: Some(Arc::new(manifest)),
                    contents: Arc::new(contents),
                    problems: Vec::new(),
                });
                self.event(DevEvent::Published { revision, changed });
            }
        }
    }
}

async fn accept(shared: Arc<Shared>, listener: TcpListener) {
    // Dropping the set closes every connection together with the server.
    let mut devices = tokio::task::JoinSet::new();
    loop {
        tokio::select! {
            connection = listener.accept() => match connection {
                Ok((stream, address)) => {
                    devices.spawn(serve(shared.clone(), stream, address));
                }
                Err(_) => tokio::time::sleep(Duration::from_millis(200)).await,
            },
            Some(_) = devices.join_next() => {}
        }
    }
}

async fn serve(shared: Arc<Shared>, stream: TcpStream, address: SocketAddr) {
    let _ = stream.set_nodelay(true);
    let local_only = shared.local_only;
    let check = move |request: &Request, response: Response| -> Result<Response, ErrorResponse> {
        // Apps send no Origin. Browsers always do, and no web page has any business here.
        let foreign = request.headers().contains_key("origin");
        // Without a code, a tunnel or a rebound DNS name would open the server to others.
        let host = request.headers().get("host").and_then(|h| h.to_str().ok()).unwrap_or_default();
        let host = host.rsplit_once(':').map_or(host, |(name, _)| name);
        if foreign || (local_only && !matches!(host, "127.0.0.1" | "localhost" | "[::1]")) {
            let mut refused = ErrorResponse::new(None);
            *refused.status_mut() = tokio_tungstenite::tungstenite::http::StatusCode::FORBIDDEN;
            return Err(refused);
        }
        Ok(response)
    };
    let handshake = tokio_tungstenite::accept_hdr_async_with_config(stream, check, Some(limits()));
    let mut socket = match tokio::time::timeout(Duration::from_secs(5), handshake).await {
        Ok(Ok(socket)) => socket,
        Ok(Err(e)) => return shared.event(DevEvent::Refused { address, reason: e.to_string() }),
        Err(_) => return,
    };
    let hello = tokio::time::timeout(Duration::from_secs(5), socket.next()).await;
    let Ok(Some(Ok(Message::Text(hello)))) = hello else { return };
    let (device, runtime) = match greet(&shared, &hello).await {
        Ok(device) => device,
        Err(reason) => {
            shared.event(DevEvent::Refused { address, reason: reason.clone() });
            let _ = socket.send(text(&ToDevice::Refused { reason })).await;
            let _ = socket.close(None).await;
            return;
        }
    };
    let device = format!("{device}（{}，runtime {runtime}）", address.ip());
    shared.event(DevEvent::Connected { device: device.clone() });
    let _ = talk(&shared, &mut socket, &device).await;
    shared.event(DevEvent::Disconnected { device });
}

async fn greet(shared: &Shared, hello: &str) -> Result<(String, semver::Version), String> {
    let Ok(ToServer::Hello { protocol, name, runtime, pairing_code }) = serde_json::from_str(hello) else {
        return Err("連線訊息格式錯誤".into());
    };
    if let Some(expected) = &shared.pairing_code {
        // Comparing hashes takes the same time however much of the code is right.
        let given = sha256(pairing_code.unwrap_or_default().trim().to_uppercase().as_bytes());
        if given != sha256(expected.to_uppercase().as_bytes()) {
            let _slow = shared.guesses.lock().await;
            tokio::time::sleep(Duration::from_secs(1)).await;
            return Err("配對碼錯誤".into());
        }
    }
    if protocol != PROTOCOL {
        return Err(format!("連線協定版本不同：裝置 {protocol}，伺服器 {PROTOCOL}"));
    }
    // It is printed in a terminal.
    Ok((name.chars().filter(|c| !c.is_control()).take(60).collect(), runtime))
}

type Socket = tokio_tungstenite::WebSocketStream<TcpStream>;

/// Any error means the device is gone.
async fn talk(shared: &Shared, socket: &mut Socket, device: &str) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let mut published = shared.published.subscribe();
    published.mark_changed();
    let mut sent_revision = 0;
    let mut sent_problems = false;
    let mut ping = tokio::time::interval(PING_EVERY);
    let mut heard = Instant::now();
    loop {
        tokio::select! {
            changed = published.changed() => {
                changed?;
                let now = published.borrow_and_update().clone();
                if let Some(manifest) = now.manifest.filter(|_| now.revision != sent_revision) {
                    sent_revision = now.revision;
                    let manifest = Manifest::clone(&manifest);
                    socket.send(text(&ToDevice::Revision { revision: sent_revision, manifest })).await?;
                    sent_problems = false;
                }
                if sent_problems || !now.problems.is_empty() {
                    sent_problems = !now.problems.is_empty();
                    socket.send(text(&ToDevice::Problems { problems: now.problems })).await?;
                }
            }
            _ = ping.tick() => {
                if heard.elapsed() > SILENCE_LIMIT {
                    return Ok(());
                }
                socket.send(Message::Ping(Default::default())).await?;
            }
            message = socket.next() => {
                heard = Instant::now();
                match message.ok_or("closed")?? {
                    Message::Text(json) => match serde_json::from_str(&json)? {
                        ToServer::Need { hashes } => {
                            // Contents of an older revision may be gone; a newer one is on its way then.
                            let contents = published.borrow().contents.clone();
                            for bytes in hashes.iter().filter_map(|hash| contents.get(hash)) {
                                socket.send(Message::binary(bytes.to_vec())).await?;
                            }
                        }
                        ToServer::Applied { revision } => {
                            shared.event(DevEvent::Applied { device: device.to_owned(), revision });
                        }
                        ToServer::Failed { revision, problems } => {
                            shared.event(DevEvent::Failed { device: device.to_owned(), revision, problems });
                        }
                        ToServer::Hello { .. } => return Err("second hello".into()),
                    },
                    Message::Close(_) => return Ok(()),
                    _ => {}
                }
            }
        }
    }
}
