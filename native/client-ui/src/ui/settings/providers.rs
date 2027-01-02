//! Providers settings section: accounts, their runtimes, the tools agents need and where accounts
//! keep their files.

mod list;
mod account;
mod login;
mod runtime;
#[cfg(test)]
mod tests;

pub(crate) use list::*;
pub(crate) use account::*;
pub(crate) use login::*;
pub(crate) use runtime::*;

use crate::ui::shapes::Smooth;
use crate::ui::parts::Tactile;
use crate::ui::parts::{driver_mark, icon};
use crate::protocol::*;
use crate::platform::platform;
use crate::text_input::TextInput;
use crate::theme::{FONT_MONO, ThemeTokens};
use crate::ui::modals::settings::{
    BtnVariant, ConfirmActionKind, EnvPairInput, ModalSignal, PendingConfirm, ProviderDetail,
    ProviderDraftState, SelectOption, StatusTone, is_selected_device_local, local_env_id,
    mix_color, render_md_btn, render_md_icon_btn, render_md_segmented, render_md_select,
    render_md_status, render_pill_input, render_switch, schedule_tool_poll,
    target_base_url_for_device, with_alpha,
};
use crate::ui::{TavcodeApp, UiSignal};
use gpui::{
    AnyElement, ClipboardItem, Context, FontWeight, SharedString, div, prelude::*, px, svg,
};
use std::collections::HashMap;
use std::time::{Duration, Instant};

pub fn fetch_tools_for_device(app: &TavcodeApp, device_id: &str) {
    let base = target_base_url_for_device(app, device_id);
    if base.as_deref() == Some("offline://device") {
        return;
    }
    let api = app.api.clone();
    let tx = app.ui_tx.clone();
    let env_id = device_id.to_string();
    app.rt.spawn(async move {
        if let Ok(tools) = api.list_tools(base.as_deref()).await {
            let _ = tx.send(UiSignal::ModalSignal(ModalSignal::ToolsLoaded {
                env_id,
                tools,
            }));
        }
    });
}

pub fn fetch_instance_storage(app: &mut TavcodeApp, device_id: &str, instance_id: &str) {
    let base = target_base_url_for_device(app, device_id);
    if base.as_deref() == Some("offline://device") {
        return;
    }
    app.modal_state.storage_loading = true;
    let api = app.api.clone();
    let tx = app.ui_tx.clone();
    let env_id = device_id.to_string();
    let iid = instance_id.to_string();
    app.rt.spawn(async move {
        if let Ok(locations) = api.get_instance_storage(&iid, base.as_deref()).await {
            let _ = tx.send(UiSignal::ModalSignal(ModalSignal::InstanceStorageLoaded {
                env_id,
                instance_id: iid,
                locations,
            }));
        }
    });
}

pub fn select_provider_device(app: &mut TavcodeApp, env_id: String, cx: &mut Context<TavcodeApp>) {
    app.modal_state.provider_device_id = env_id.clone();
    app.modal_state.provider_detail = None;
    app.modal_state.signed_out_shown = false;
    app.modal_state.remote_error.clear();
    let base = target_base_url_for_device(app, &env_id);
    if base.is_none() {
        app.modal_state.remote_loading = false;
        fetch_tools_for_device(app, &env_id);
        cx.notify();
        return;
    }
    if base.as_deref() == Some("offline://device") {
        app.modal_state.remote_loading = false;
        app.modal_state.remote_error = "此裝置目前離線".to_string();
        app.modal_state.remote_instances.clear();
        app.modal_state.remote_runtimes.clear();
        app.modal_state.remote_tools.clear();
        cx.notify();
        return;
    }
    app.modal_state.remote_loading = true;
    let api = app.api.clone();
    let tx = app.ui_tx.clone();
    app.rt.spawn(async move {
        match tokio::try_join!(
            api.list_instances(base.as_deref()),
            api.list_runtimes(base.as_deref()),
        ) {
            Ok((instances, runtimes)) => {
                let tools = api.list_tools(base.as_deref()).await.unwrap_or_default();
                let _ = tx.send(UiSignal::ModalSignal(ModalSignal::RemoteProvidersLoaded {
                    env_id,
                    instances,
                    runtimes,
                    tools,
                }));
            }
            Err(e) => {
                let _ = tx.send(UiSignal::ModalSignal(ModalSignal::RemoteProvidersError {
                    env_id,
                    error: format!("無法連線到此裝置：{e}"),
                }));
            }
        }
    });
    cx.notify();
}

fn reload_current_target(app: &mut TavcodeApp, device_id: &str, also_usage: bool) {
    let local_id = local_env_id(app);
    let base = target_base_url_for_device(app, device_id);
    if base.as_deref() == Some("offline://device") {
        return;
    }
    app.modal_state.provider_refreshing = true;
    let api = app.api.clone();
    let tx = app.ui_tx.clone();
    let env_id = device_id.to_string();
    let is_local = env_id == local_id;
    app.rt.spawn(async move {
        if also_usage {
            let signal = match api.refresh_usage(base.as_deref()).await {
                Ok(rows) if is_local => UiSignal::UsageRefreshed(rows),
                Ok(rows) => UiSignal::PeerUsage(env_id.clone(), rows),
                Err(e) => UiSignal::UsageRefreshFailed(e.to_string()),
            };
            let _ = tx.send(signal);
        }
        match tokio::try_join!(
            api.list_instances(base.as_deref()),
            api.list_runtimes(base.as_deref()),
        ) {
            Ok((instances, runtimes)) => {
                let tools = api.list_tools(base.as_deref()).await.unwrap_or_default();
                if is_local {
                    let _ = tx.send(UiSignal::ModalSignal(ModalSignal::LocalInstancesReloaded(
                        instances,
                    )));
                    let _ = tx.send(UiSignal::ModalSignal(ModalSignal::LocalRuntimesReloaded(
                        runtimes,
                    )));
                    let _ = tx.send(UiSignal::ModalSignal(ModalSignal::ToolsLoaded {
                        env_id,
                        tools,
                    }));
                } else {
                    let _ = tx.send(UiSignal::ModalSignal(ModalSignal::RemoteProvidersLoaded {
                        env_id,
                        instances,
                        runtimes,
                        tools,
                    }));
                }
            }
            Err(e) => {
                let _ = tx.send(UiSignal::ModalSignal(ModalSignal::ProviderBusyDone));
                let _ = tx.send(UiSignal::Toast {
                    text: format!("重新整理失敗：{e}"),
                    is_error: true,
                });
            }
        }
    });
}

