use super::*;

pub(super) async fn handle_push_key(State(state): State<Arc<AppState>>) -> Response {
    Json(json!({ "key": state.notifications.keys().public_key })).into_response()
}

#[derive(Deserialize)]
pub(crate) struct PushActionBody {
    subscription: Option<PushSubscription>,
    pub(super) action: Option<String>,
}

pub(super) async fn handle_push_post(
    State(state): State<Arc<AppState>>,
    Json(body): Json<PushActionBody>,
) -> Response {
    let Some(sub) = body.subscription else {
        return err_json(StatusCode::BAD_REQUEST, "無效的推播訂閱");
    };
    let action = body.action.as_deref().unwrap_or("");
    if !valid_subscription(&sub) || !matches!(action, "enable" | "disable" | "check") {
        return err_json(StatusCode::BAD_REQUEST, "無效的推播訂閱");
    }
    let ep = sub.endpoint.clone();
    if action != "check" {
        state
            .notifications
            .update(&ep, if action == "enable" { Some(sub) } else { None });
    }
    let enabled = state
        .notifications
        .subscriptions()
        .iter()
        .any(|s| s.endpoint == ep);
    Json(json!({ "enabled": enabled })).into_response()
}

pub(super) async fn handle_push_relay(
    State(state): State<Arc<AppState>>,
    Json(payload): Json<WebPushPayload>,
) -> Response {
    let Some(peer) = state.store.get_peer(&payload.environment_id) else {
        return err_json(StatusCode::FORBIDDEN, "尚未配對的裝置");
    };
    state.notifications.deliver_relayed(payload, &peer.peer.name);
    Json(json!({ "ok": true })).into_response()
}
