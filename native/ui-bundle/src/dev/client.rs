use super::{PROTOCOL, SILENCE_LIMIT, ToDevice, ToServer, limits, text};
use crate::error::UiError;
use crate::files::{BundleFiles, sha256};
use crate::manifest::Manifest;
use crate::runtime::{DevStatus, UiRuntime};
use crate::snapshot::{UiSnapshot, compile};
use futures_util::{SinkExt, StreamExt};
use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;
use std::time::Duration;
use tokio_tungstenite::tungstenite::Message;

const FIRST_RETRY: Duration = Duration::from_millis(300);
const LAST_RETRY: Duration = Duration::from_secs(5);

/// Where the development server is.
#[derive(Debug, Clone)]
pub struct DevTarget {
    /// `ws://192.168.1.10:4390`, or `wss://` through a tunnel.
    pub url: String,
    pub pairing_code: Option<String>,
    /// Shown in the server's terminal.
    pub device_name: String,
}

type Contents = HashMap<String, Arc<[u8]>>;

impl UiRuntime {
    /// Follows a development server until the returned future is dropped, reconnecting on its
    /// own. New interfaces appear through [`UiRuntime::subscribe`] like any other. Returns only
    /// when retrying is pointless, such as after a wrong pairing code. Needs a Tokio runtime.
    pub async fn follow_dev(&self, target: DevTarget) -> UiError {
        // Files both sides already have never cross the network.
        let mut contents: Contents =
            BundleFiles::embedded().files.into_values().map(|bytes| (sha256(&bytes), bytes)).collect();
        let mut wait = FIRST_RETRY;
        loop {
            self.dev_status(DevStatus::Connecting);
            match self.dev_session(&target, &mut contents, &mut wait).await {
                Ok(()) => {}
                Err(refused) => {
                    self.dev_status(DevStatus::Off);
                    return refused;
                }
            }
            self.dev_status(DevStatus::Connecting);
            tokio::time::sleep(wait).await;
            wait = (wait * 2).min(LAST_RETRY);
        }
    }

    /// One connection. `Ok` means it was lost and is worth another try.
    async fn dev_session(
        &self,
        target: &DevTarget,
        contents: &mut Contents,
        wait: &mut Duration,
    ) -> Result<(), UiError> {
        let connect = tokio_tungstenite::connect_async_with_config(&target.url, Some(limits()), true);
        let mut socket = match tokio::time::timeout(Duration::from_secs(10), connect).await {
            Ok(Ok((socket, _))) => socket,
            Ok(Err(tokio_tungstenite::tungstenite::Error::Url(e))) => {
                return Err(UiError::Config(format!("開發伺服器網址無效：{e}")));
            }
            Ok(Err(_)) | Err(_) => return Ok(()),
        };
        let hello = ToServer::Hello {
            protocol: PROTOCOL,
            name: target.device_name.clone(),
            runtime: self.runtime_info().version.clone(),
            pairing_code: target.pairing_code.clone(),
        };
        if socket.send(text(&hello)).await.is_err() {
            return Ok(());
        }
        // The newest revision that is not on screen yet, and the contents it still lacks.
        let mut target: Option<(u64, Manifest, BTreeSet<String>)> = None;
        loop {
            let message = match tokio::time::timeout(SILENCE_LIMIT, socket.next()).await {
                Ok(Some(Ok(message))) => message,
                _ => return Ok(()),
            };
            match message {
                Message::Text(json) => match serde_json::from_str(&json) {
                    Ok(ToDevice::Revision { revision, manifest }) => {
                        *wait = FIRST_RETRY;
                        self.dev_status(DevStatus::Connected);
                        // An incompatible or oversized bundle is refused before anything is fetched.
                        if let Err(e) = manifest.check(self.runtime_info()) {
                            target = None;
                            let problems = e.diagnostics();
                            self.dev_problems(problems.clone());
                            if socket.send(text(&ToServer::Failed { revision, problems })).await.is_err() {
                                return Ok(());
                            }
                            continue;
                        }
                        let missing: BTreeSet<_> = manifest
                            .files
                            .iter()
                            .map(|f| f.sha256.clone())
                            .filter(|hash| !contents.contains_key(hash))
                            .collect();
                        let need = ToServer::Need { hashes: missing.iter().cloned().collect() };
                        if !missing.is_empty() && socket.send(text(&need)).await.is_err() {
                            return Ok(());
                        }
                        target = Some((revision, manifest, missing));
                    }
                    Ok(ToDevice::Problems { problems }) => {
                        *wait = FIRST_RETRY;
                        self.dev_status(DevStatus::Connected);
                        self.dev_problems(problems);
                    }
                    Ok(ToDevice::Refused { reason }) => return Err(UiError::Config(reason)),
                    Err(e) => return Err(UiError::Config(format!("看不懂開發伺服器的訊息，版本可能不同（{e}）"))),
                },
                Message::Binary(bytes) => {
                    let hash = sha256(&bytes);
                    if let Some((_, _, missing)) = &mut target
                        && missing.remove(&hash)
                    {
                        contents.insert(hash, Arc::from(&bytes[..]));
                    }
                }
                Message::Close(_) => return Ok(()),
                // Pongs are sent by the library while reading.
                _ => {}
            }
            if let Some((revision, manifest, _)) = target.take_if(|(_, _, missing)| missing.is_empty()) {
                let result = match build(&manifest, contents) {
                    Ok(snapshot) => {
                        contents.retain(|hash, _| manifest.files.iter().any(|f| f.sha256 == *hash));
                        self.dev_show(Arc::new(snapshot));
                        ToServer::Applied { revision }
                    }
                    Err(e) => {
                        let problems = e.diagnostics();
                        self.dev_problems(problems.clone());
                        ToServer::Failed { revision, problems }
                    }
                };
                if socket.send(text(&result)).await.is_err() {
                    return Ok(());
                }
            }
        }
    }
}

fn build(manifest: &Manifest, contents: &Contents) -> Result<UiSnapshot, UiError> {
    let find = |hash: &str| contents.get(hash).cloned().ok_or_else(|| UiError::Integrity(hash.to_owned()));
    let files = manifest.files.iter().map(|f| Ok((f.path.clone(), find(&f.sha256)?)));
    let files = BundleFiles { meta: manifest.meta(), files: files.collect::<Result<_, UiError>>()? };
    Ok(compile(&files)?.0)
}
