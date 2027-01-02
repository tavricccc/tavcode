//! Resilient WebSocket client.
//! Connects to `WS /ws?subscriptions=explicit`, awaits `hello`, tracks per-thread
//! `afterSeq` cursors, handles `thread_resync`, and reconnects with exponential backoff.

use crate::api::build_ws_url;
use crate::protocol::{WsClientMessage, WsServerMessage};
use futures_util::{SinkExt, StreamExt};
use std::collections::HashMap;
use std::time::{Duration, SystemTime};
use tokio::sync::mpsc;
use tokio_tungstenite::tungstenite::Message;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WsConnectionState {
    Connecting,
    Connected,
    Disconnected,
}

#[derive(Debug, Clone)]
pub enum WsCommand {
    SubscribeThread { thread_id: String, after_seq: i64 },
    UnsubscribeThread { thread_id: String },
    /// The window came to the front or the network changed. Checks the link right away.
    Probe,
    Shutdown,
}

#[derive(Debug, Clone)]
pub enum WsEvent {
    PairingRejected,
    State(WsConnectionState),
    Message(WsServerMessage),
}

const PING_EVERY: Duration = Duration::from_secs(25);
const PONG_WITHIN: Duration = Duration::from_secs(10);
const SLEEP_CHECK: Duration = Duration::from_secs(5);

pub fn spawn_daemon_socket(
    rt: &tokio::runtime::Handle,
    base_url: String,
    auth_token: Option<String>,
) -> (mpsc::UnboundedSender<WsCommand>, mpsc::UnboundedReceiver<WsEvent>) {
    spawn_socket(rt, base_url, auth_token, None)
}

pub fn spawn_socket(
    rt: &tokio::runtime::Handle,
    base_url: String,
    auth_token: Option<String>,
    paired: Option<(crate::api::ApiClient, String)>,
) -> (mpsc::UnboundedSender<WsCommand>, mpsc::UnboundedReceiver<WsEvent>) {
    let (cmd_tx, mut cmd_rx) = mpsc::unbounded_channel::<WsCommand>();
    let (ev_tx, ev_rx) = mpsc::unbounded_channel::<WsEvent>();

    rt.spawn(async move {
        let mut cursors: HashMap<String, i64> = HashMap::new();
        let mut attempts: u32 = 0;

        loop {
            if cmd_rx.is_closed() || ev_tx.send(WsEvent::State(WsConnectionState::Connecting)).is_err() {
                return;
            }
            let ws_url = match build_ws_url(&base_url) {
                Ok(u) => u,
                Err(_) => {
                    let _ = ev_tx.send(WsEvent::State(WsConnectionState::Disconnected));
                    tokio::time::sleep(Duration::from_secs(3)).await;
                    continue;
                }
            };

            let connect_res = tokio::time::timeout(Duration::from_secs(15), async {
                if let Some((api, id)) = &paired {
                    if !api.matches_host(id, &base_url).await? || !api.verify_host_auth(&base_url).await? {
                        return Ok::<_, anyhow::Error>(None);
                    }
                }
                use tokio_tungstenite::tungstenite::{
                    client::IntoClientRequest,
                    http::header::{HeaderName, HeaderValue, AUTHORIZATION},
                };
                let mut request = ws_url.into_client_request()?;
                request.headers_mut().insert(
                    HeaderName::from_static(crate::protocol::DRIVERS_HEADER),
                    HeaderValue::from_static(crate::protocol::DriverKind::ALL_HEADER_VALUE),
                );
                if let Some(token) = &auth_token {
                    let mut value = format!("Bearer {token}").parse::<HeaderValue>()?;
                    value.set_sensitive(true);
                    request.headers_mut().insert(AUTHORIZATION, value);
                }
                Ok(Some(tokio_tungstenite::connect_async(request).await?))
            }).await;

            let (ws_stream, _) = match connect_res {
                Ok(Ok(Some(pair))) => pair,
                Ok(Ok(None)) => {
                    let _ = ev_tx.send(WsEvent::PairingRejected);
                    return;
                }
                _ => {
                    let _ = ev_tx.send(WsEvent::State(WsConnectionState::Disconnected));
                    let delay_ms = (800.0 * 1.6_f64.powi(attempts.min(10) as i32)).min(15_000.0) as u64;
                    attempts = attempts.saturating_add(1);
                    tokio::select! {
                        _ = tokio::time::sleep(Duration::from_millis(delay_ms)) => continue,
                        cmd = cmd_rx.recv() => {
                            if handle_offline_cmd(cmd, &mut cursors) {
                                return;
                            }
                            continue;
                        }
                    }
                }
            };

            let (mut sink, mut stream) = ws_stream.split();
            let mut hello_received = false;
            // When to ping next or, with a ping under way, when to give up on its answer.
            // Silence means the other computer sleeps or changed networks, which the system
            // may not report for a long time.
            let mut deadline = tokio::time::Instant::now() + Duration::from_secs(12);
            let mut awaiting = true;
            let mut sleep_check = tokio::time::interval(SLEEP_CHECK);
            let mut last_check = SystemTime::now();

            loop {
                tokio::select! {
                    _ = tokio::time::sleep_until(deadline) => {
                        if awaiting {
                            break;
                        }
                        if !send_ping(&mut sink).await {
                            break;
                        }
                        awaiting = true;
                        deadline = tokio::time::Instant::now() + PONG_WITHIN;
                    }
                    _ = sleep_check.tick() => {
                        // A gap in the clock means this computer slept.
                        let slept = last_check.elapsed().is_ok_and(|gap| gap > SLEEP_CHECK * 3);
                        last_check = SystemTime::now();
                        if slept && !awaiting {
                            deadline = tokio::time::Instant::now();
                        }
                    }
                    cmd = cmd_rx.recv() => {
                        match cmd {
                            Some(WsCommand::SubscribeThread { thread_id, after_seq }) => {
                                // Merged histories can have a lower max seq (e.g. a delivery
                                // event consumed in place). Refocusing must not rewind the socket.
                                if cursors.get(&thread_id).is_some_and(|seq| *seq >= after_seq) {
                                    continue;
                                }
                                cursors.insert(thread_id.clone(), after_seq);
                                if hello_received {
                                    let msg = WsClientMessage::SubscribeThread {
                                        thread_id,
                                        after_seq: Some(after_seq),
                                    };
                                    if let Ok(txt) = serde_json::to_string(&msg) {
                                        let _ = sink.send(Message::Text(txt.into())).await;
                                    }
                                }
                            }
                            Some(WsCommand::UnsubscribeThread { thread_id }) => {
                                if cursors.remove(&thread_id).is_some() && hello_received {
                                    let msg = WsClientMessage::UnsubscribeThread { thread_id };
                                    if let Ok(txt) = serde_json::to_string(&msg) {
                                        let _ = sink.send(Message::Text(txt.into())).await;
                                    }
                                }
                            }
                            Some(WsCommand::Probe) => {
                                if !awaiting {
                                    deadline = tokio::time::Instant::now();
                                }
                            }
                            Some(WsCommand::Shutdown) | None => {
                                let _ = sink.close().await;
                                return;
                            }
                        }
                    }
                    incoming = stream.next() => {
                        // Anything that arrives proves the link works, once the hello is through.
                        if hello_received {
                            awaiting = false;
                            deadline = tokio::time::Instant::now() + PING_EVERY;
                        }
                        match incoming {
                            Some(Ok(Message::Text(text))) => {
                                let parsed: WsServerMessage = match serde_json::from_str(&text) {
                                    Ok(m) => m,
                                    Err(_) => continue,
                                };
                                match &parsed {
                                    WsServerMessage::Hello { supports_thread_resync, .. } => {
                                        let reconnected = attempts > 0;
                                        hello_received = true;
                                        awaiting = false;
                                        deadline = tokio::time::Instant::now() + PING_EVERY;
                                        attempts = 0;
                                        let _ = ev_tx.send(WsEvent::State(WsConnectionState::Connected));
                                        let existing: Vec<(String, i64)> = cursors.iter().map(|(k, v)| (k.clone(), *v)).collect();
                                        for (tid, after_seq) in existing {
                                            if reconnected && !supports_thread_resync {
                                                cursors.remove(&tid);
                                                let _ = ev_tx.send(WsEvent::Message(WsServerMessage::ThreadResync { thread_id: tid }));
                                            } else {
                                                let sub = WsClientMessage::SubscribeThread {
                                                    thread_id: tid,
                                                    after_seq: Some(after_seq),
                                                };
                                                if let Ok(txt) = serde_json::to_string(&sub) {
                                                    let _ = sink.send(Message::Text(txt.into())).await;
                                                }
                                            }
                                        }
                                        let _ = ev_tx.send(WsEvent::Message(parsed));
                                    }
                                    WsServerMessage::Pong => {}
                                    WsServerMessage::ThreadEvent { event } => {
                                        if let Some(cur) = cursors.get_mut(&event.thread_id) {
                                            if event.seq > 0 {
                                                if event.seq <= *cur {
                                                    continue;
                                                }
                                                *cur = event.seq;
                                            }
                                            let _ = ev_tx.send(WsEvent::Message(parsed));
                                        }
                                    }
                                    WsServerMessage::ThreadResync { thread_id } => {
                                        if cursors.remove(thread_id).is_some() {
                                            let _ = ev_tx.send(WsEvent::Message(parsed));
                                        }
                                    }
                                    _ => {
                                        let _ = ev_tx.send(WsEvent::Message(parsed));
                                    }
                                }
                            }
                            Some(Ok(Message::Ping(p))) => {
                                let _ = sink.send(Message::Pong(p)).await;
                            }
                            Some(Ok(Message::Close(_))) | Some(Err(_)) | None => {
                                break;
                            }
                            _ => {}
                        }
                    }
                }
            }

            let _ = ev_tx.send(WsEvent::State(WsConnectionState::Disconnected));
            let delay_ms = (800.0 * 1.6_f64.powi(attempts.min(10) as i32)).min(15_000.0) as u64;
            attempts = attempts.saturating_add(1);
            tokio::select! {
                _ = tokio::time::sleep(Duration::from_millis(delay_ms)) => {},
                cmd = cmd_rx.recv() => {
                    if handle_offline_cmd(cmd, &mut cursors) {
                        return;
                    }
                }
            }
        }
    });

    (cmd_tx, ev_rx)
}

async fn send_ping<S>(sink: &mut S) -> bool
where
    S: futures_util::Sink<Message> + Unpin,
{
    match serde_json::to_string(&WsClientMessage::Ping) {
        Ok(text) => tokio::time::timeout(PONG_WITHIN, sink.send(Message::Text(text.into()))).await.is_ok_and(|r| r.is_ok()),
        Err(_) => false,
    }
}

fn handle_offline_cmd(cmd: Option<WsCommand>, cursors: &mut HashMap<String, i64>) -> bool {
    match cmd {
        Some(WsCommand::SubscribeThread { thread_id, after_seq }) => {
            cursors.entry(thread_id).and_modify(|seq| *seq = (*seq).max(after_seq)).or_insert(after_seq);
            false
        }
        Some(WsCommand::UnsubscribeThread { thread_id }) => {
            cursors.remove(&thread_id);
            false
        }
        // Ends the wait, so the next attempt starts at once.
        Some(WsCommand::Probe) => false,
        Some(WsCommand::Shutdown) | None => true,
    }
}

#[test]
fn offline_refocus_never_rewinds_consumed_events() {
    let mut cursors = HashMap::new();
    for after_seq in [12, 8, 16, 14] {
        handle_offline_cmd(Some(WsCommand::SubscribeThread { thread_id: "a".into(), after_seq }), &mut cursors);
    }
    assert_eq!(cursors["a"], 16);
}
