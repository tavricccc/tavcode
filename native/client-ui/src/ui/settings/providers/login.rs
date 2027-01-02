use super::*;

const LOGIN_WAIT: Duration = Duration::from_secs(180);

/// An account as it was when its sign-in window opened.
pub struct WaitingLogin {
    pub(super) signed_in: bool,
    pub(super) email: Option<String>,
    pub(super) until: Instant,
}

impl WaitingLogin {
    pub(super) fn finished_by(&self, instance: &ProviderInstance) -> bool {
        if self.signed_in {
            instance.account_email != self.email
        } else {
            instance.signed_in == Some(true)
        }
    }
}

pub fn wait_for_login(app: &mut TavcodeApp, env_id: String, id: String) {
    let instances =
        if env_id == local_env_id(app) { &app.instances } else { &app.modal_state.remote_instances };
    let Some(instance) = instances.iter().find(|i| i.id == id) else { return };
    let waiting = WaitingLogin {
        signed_in: instance.signed_in == Some(true),
        email: instance.account_email.clone(),
        until: Instant::now() + LOGIN_WAIT,
    };
    app.modal_state.waiting_logins.insert((env_id, id), waiting);
    schedule_login_tick(app);
}

pub fn schedule_login_tick(app: &mut TavcodeApp) {
    if app.modal_state.waiting_logins.is_empty() || app.modal_state.login_ticking {
        return;
    }
    app.modal_state.login_ticking = true;
    let tx = app.ui_tx.clone();
    app.rt.spawn(async move {
        tokio::time::sleep(Duration::from_secs(10)).await;
        let _ = tx.send(UiSignal::ModalSignal(ModalSignal::LoginTick));
    });
}

/// Asks the devices whether the sign-ins under way are done. Also runs when the window gets focus,
/// which is when someone comes back from the browser.
pub fn check_waiting_logins(app: &mut TavcodeApp) {
    let now = Instant::now();
    app.modal_state.waiting_logins.retain(|_, waiting| waiting.until > now);
    for (env_id, id) in app.modal_state.waiting_logins.keys().cloned() {
        let base = target_base_url_for_device(app, &env_id);
        if base.as_deref() == Some("offline://device") {
            continue;
        }
        let (api, tx) = (app.api.clone(), app.ui_tx.clone());
        app.rt.spawn(async move {
            let Ok(mut answer) = api.refresh_instance(&id, base.as_deref()).await else { return };
            if let Ok(instance) = serde_json::from_value(answer["instance"].take()) {
                let instance = Box::new(instance);
                let _ = tx.send(UiSignal::ModalSignal(ModalSignal::LoginChecked { env_id, instance }));
            }
        });
    }
}

pub fn login_checked(app: &mut TavcodeApp, env_id: String, instance: ProviderInstance) {
    let instances = if env_id == local_env_id(app) {
        Some(&mut app.instances)
    } else if env_id == app.modal_state.provider_device_id {
        Some(&mut app.modal_state.remote_instances)
    } else {
        None
    };
    if let Some(slot) = instances.and_then(|list| list.iter_mut().find(|i| i.id == instance.id)) {
        *slot = instance.clone();
    }
    let key = (env_id, instance.id.clone());
    if app.modal_state.waiting_logins.get(&key).is_some_and(|waiting| waiting.finished_by(&instance)) {
        app.modal_state.waiting_logins.remove(&key);
        app.toast(format!("{} 已登入", instance.display_name), false);
    }
}

pub(crate) fn launch_provider_login(
    app: &mut TavcodeApp,
    device_id: &str,
    id: &str,
    cx: &mut Context<TavcodeApp>,
) {
    let base = target_base_url_for_device(app, device_id);
    if base.as_deref() == Some("offline://device") {
        app.toast("目標裝置目前離線", true);
        cx.notify();
        return;
    }
    app.modal_state.provider_login_busy = true;
    let api = app.api.clone();
    let tx = app.ui_tx.clone();
    let iid = id.to_string();
    let env_id = device_id.to_string();
    app.rt.spawn(async move {
        match api.login_instance(&iid, base.as_deref()).await {
            Ok(v) => {
                let ok = v.get("ok").and_then(|b| b.as_bool()).unwrap_or(true);
                let msg = v
                    .get("message")
                    .and_then(|m| m.as_str())
                    .unwrap_or("已啟動登入視窗，完成後會自動更新狀態");
                let _ = tx.send(UiSignal::ModalSignal(ModalSignal::ProviderBusyDone));
                if ok {
                    let _ = tx.send(UiSignal::ModalSignal(ModalSignal::LoginStarted { env_id, id: iid }));
                }
                let _ = tx.send(UiSignal::Toast {
                    text: if ok {
                        "已啟動登入視窗，完成後會自動更新狀態".to_string()
                    } else {
                        msg.to_string()
                    },
                    is_error: !ok,
                });
            }
            Err(e) => {
                let _ = tx.send(UiSignal::ModalSignal(ModalSignal::ProviderBusyDone));
                let _ = tx.send(UiSignal::Toast {
                    text: format!("啟動登入失敗：{e}"),
                    is_error: true,
                });
            }
        }
    });
    cx.notify();
}
