use super::*;

pub(crate) struct WsClientEntry {
    pub(super) tx: mpsc::UnboundedSender<String>,
    pub(super) subscribed_threads: HashSet<String>,
    pub(super) explicit_subscriptions: bool,
    pub(super) allowed_drivers: DriverSet,
    /// The key the client came in with. None on this computer itself.
    pub(super) token: Option<String>,
    pub(super) revoked: Arc<tokio::sync::Notify>,
    /// Came in from another computer on the network, not through this one.
    pub(super) lan: bool,
}

// -------------------- WebSocket --------------------

pub(super) async fn handle_ws(
    ws: WebSocketUpgrade,
    State(state): State<Arc<AppState>>,
    ConnectInfo(remote_addr): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    uri: Uri,
    Query(q): Query<HashMap<String, String>>,
) -> Response {
    if !is_authorized_request(&headers, &uri, remote_addr, &state.store) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    let explicit_subs = q.get("subscriptions").map(|s| s.as_str()) == Some("explicit");
    let last_event_seq = q.get("lastEventSeq").and_then(|s| s.parse::<i64>().ok());
    let allowed_drivers = compat::client_drivers(&headers, &uri);
    let token = extract_auth_token(&headers, &uri).filter(|token| {
        token.starts_with("mobile_")
            || (!is_direct_local_request(&headers, remote_addr) && state.store.get_app_settings().remote_auth_enabled)
    });
    let lan = !is_loopback_ip(remote_addr.ip());
    ws.on_upgrade(move |socket| {
        ws_connection_loop(socket, state, explicit_subs, last_event_seq, allowed_drivers, token, lan)
    })
}

async fn ws_connection_loop(
    socket: WebSocket,
    state: Arc<AppState>,
    explicit_subscriptions: bool,
    last_event_seq: Option<i64>,
    allowed_drivers: DriverSet,
    token: Option<String>,
    lan: bool,
) {
    let revoked = Arc::new(tokio::sync::Notify::new());
    let client_id = state.next_ws_id.fetch_add(1, Ordering::Relaxed) as u64;
    let (tx, mut rx) = mpsc::unbounded_channel::<String>();
    {
        state.ws_clients.lock().insert(
            client_id,
            WsClientEntry {
                tx: tx.clone(),
                subscribed_threads: HashSet::new(),
                explicit_subscriptions,
                allowed_drivers,
                token,
                revoked: revoked.clone(),
                lan,
            },
        );
    }

    let env = state.peers.get_local_environment().await;
    let hello = WsServerMessage::<Value>::Hello {
        environment_id: env.id,
        environment_name: env.name,
        version: DAEMON_VERSION.to_string(),
        supports_thread_resync: true,
    };
    if let Ok(s) = serde_json::to_string(&hello) {
        let _ = tx.send(s);
    }

    if let Some(after_seq) = last_event_seq.filter(|&n| n >= 0) {
        for ev in state.store.get_events_since(after_seq) {
            if let Some(s) = compat::encode_ws_message(
                &WsServerMessage::ThreadEvent { event: ev },
                allowed_drivers,
                &state.store,
            ) {
                let _ = tx.send(s);
            }
        }
    }

    let (mut ws_sink, mut ws_stream) = socket.split();
    let send_task = tokio::spawn(async move {
        while let Some(text) = rx.recv().await {
            if ws_sink.send(Message::Text(text.into())).await.is_err() {
                break;
            }
        }
    });

    loop {
        let msg = tokio::select! {
            _ = revoked.notified() => break,
            next = ws_stream.next() => match next {
                Some(Ok(msg)) => msg,
                _ => break,
            },
        };
        match msg {
            Message::Text(text) => {
                let Ok(client_msg) = serde_json::from_str::<WsClientMessage>(&text) else {
                    continue;
                };
                match client_msg {
                    WsClientMessage::Ping => {
                        if let Ok(s) = serde_json::to_string(&WsServerMessage::<Value>::Pong) {
                            let _ = tx.send(s);
                        }
                    }
                    WsClientMessage::SubscribeThread {
                        thread_id,
                        after_seq,
                    } => {
                        if thread_id.is_empty()
                            || !compat::thread_visible(&state.store, &thread_id, allowed_drivers)
                        {
                            continue;
                        }
                        {
                            if let Some(entry) = state.ws_clients.lock().get_mut(&client_id) {
                                entry.subscribed_threads.insert(thread_id.clone());
                            }
                        }
                        if let Some(after) = after_seq {
                            let limit = if explicit_subscriptions { 1001 } else { 1000 };
                            let missed = state.store.get_thread_events(&thread_id, after, limit, 0);
                            if missed.len() > 1000 {
                                if let Some(entry) = state.ws_clients.lock().get_mut(&client_id) {
                                    entry.subscribed_threads.remove(&thread_id);
                                }
                                if let Ok(s) = serde_json::to_string(&WsServerMessage::<Value>::ThreadResync {
                                    thread_id: thread_id.clone(),
                                }) {
                                    let _ = tx.send(s);
                                }
                                continue;
                            }
                            for ev in missed {
                                if let Ok(s) =
                                    serde_json::to_string(&WsServerMessage::ThreadEvent { event: ev })
                                {
                                    let _ = tx.send(s);
                                }
                            }
                        }
                        for live_ev in state.sessions.get_live_turn_events(&thread_id).await {
                            if let Ok(s) =
                                serde_json::to_string(&WsServerMessage::ThreadEvent { event: live_ev })
                            {
                                let _ = tx.send(s);
                            }
                        }
                    }
                    WsClientMessage::UnsubscribeThread { thread_id } => {
                        if let Some(entry) = state.ws_clients.lock().get_mut(&client_id) {
                            entry.subscribed_threads.remove(&thread_id);
                        }
                    }
                }
            }
            Message::Close(_) => break,
            _ => {}
        }
    }

    state.ws_clients.lock().remove(&client_id);
    send_task.abort();
}
