//! Resilient WebSocket client matching `apps/web/src/lib/daemonSocket.ts`.
//! Connects to `WS /ws?subscriptions=explicit`, awaits `hello`, tracks per-thread
//! `afterSeq` cursors, handles `thread_resync`, and reconnects with exponential backoff.

use crate::api::build_ws_url;
use crate::protocol::{WsClientMessage, WsServerMessage};
use futures_util::{SinkExt, StreamExt};
use std::collections::HashMap;
use std::time::Duration;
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
    Shutdown,
}

#[derive(Debug, Clone)]
pub enum WsEvent {
    State(WsConnectionState),
    Message(WsServerMessage),
}

pub fn spawn_daemon_socket(
    rt: &tokio::runtime::Handle,
    base_url: String,
    auth_token: Option<String>,
) -> (mpsc::UnboundedSender<WsCommand>, mpsc::UnboundedReceiver<WsEvent>) {
    let (cmd_tx, mut cmd_rx) = mpsc::unbounded_channel::<WsCommand>();
    let (ev_tx, ev_rx) = mpsc::unbounded_channel::<WsEvent>();

    rt.spawn(async move {
        let mut cursors: HashMap<String, i64> = HashMap::new();
        let mut attempts: u32 = 0;

        loop {
            let _ = ev_tx.send(WsEvent::State(WsConnectionState::Connecting));
            let ws_url = match build_ws_url(&base_url, auth_token.as_deref()) {
                Ok(u) => u,
                Err(_) => {
                    let _ = ev_tx.send(WsEvent::State(WsConnectionState::Disconnected));
                    tokio::time::sleep(Duration::from_secs(3)).await;
                    continue;
                }
            };

            let connect_res = tokio::time::timeout(
                Duration::from_secs(12),
                tokio_tungstenite::connect_async(&ws_url),
            )
            .await;

            let (ws_stream, _) = match connect_res {
                Ok(Ok(pair)) => pair,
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
            let mut ping_interval = tokio::time::interval(Duration::from_secs(25));
            ping_interval.tick().await; // consume initial immediate tick
            let mut last_received = tokio::time::Instant::now();

            loop {
                tokio::select! {
                    _ = ping_interval.tick() => {
                        // Every ping is answered. Silence means the other computer sleeps or
                        // changed networks, which the system may not report for a long time.
                        if last_received.elapsed() > Duration::from_secs(60) {
                            break;
                        }
                        if hello_received {
                            if let Ok(txt) = serde_json::to_string(&WsClientMessage::Ping) {
                                if sink.send(Message::Text(txt.into())).await.is_err() {
                                    break;
                                }
                            }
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
                            Some(WsCommand::Shutdown) | None => {
                                let _ = sink.close().await;
                                return;
                            }
                        }
                    }
                    incoming = stream.next() => {
                        last_received = tokio::time::Instant::now();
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
