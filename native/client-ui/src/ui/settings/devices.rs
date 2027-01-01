//! Devices & Connections settings section — exact parity with `EnvironmentsSection` in `SettingsEnvironments.tsx`.

use crate::ui::shapes::{Smooth, group_corners};
use crate::ui::parts::Tactile;
use crate::theme::ThemeTokens;
use crate::ui::modals::settings::qr::encode_qr;
use crate::ui::modals::settings::{
    BtnVariant, ConfirmActionKind, ModalSignal, PendingConfirm, StatusTone, render_md_btn,
    render_md_icon_btn, render_md_status, render_pill_input, render_switch,
};
use crate::connection::DaemonConfig;
use crate::protocol::CreateThreadInput;
use crate::ui::modals::settings::leave::{Leave, leave_now};
use crate::ui::{TavcodeApp, UiSignal};
use chrono::{DateTime, Local};
use gpui::{
    AnyElement, ClipboardItem, Context, FontWeight, SharedString, div, prelude::*, px, rgb, svg,
};
use serde_json::json;

pub fn render_devices_section(
    app: &TavcodeApp,
    t: &ThemeTokens,
    cx: &mut Context<TavcodeApp>,
) -> AnyElement {
    let local_env = app
        .primary_environment
        .as_ref()
        .or(app.local_environment.as_ref());
    let managed_id = app.remote.managed_id.as_deref();
    let managed = managed_id.filter(|id| !app.is_primary_env(id));
    let selected = managed.and_then(|id| app.peers.iter().find(|peer| peer.id == id)).or(local_env);
    let tunnel_running = selected.is_some_and(|e| e.tunnel_running);
    let settings = managed.and_then(|id| app.remote.member_settings.get(id)).unwrap_or(&app.settings);

    let mut remote_peers: Vec<_> = app.peers.iter().filter(|p| !p.is_local && !app.is_primary_env(&p.id)).cloned().collect();
    if let Some(mut peer) = local_env.cloned() {
        peer.active_url = Some(app.daemon_cfg.base_url.clone());
        peer.status = if app.ws_state == crate::ws::WsConnectionState::Connected { "online" } else { "offline" }.into();
        remote_peers.push(peer);
    }
    remote_peers.sort_by(|a, b| a.name.cmp(&b.name));
    let pwa_origin = app.modal_state.pwa_origin_input.read(cx).text().trim().to_string();
    let pair_url_text = app.peer_url_input.read(cx).text().trim().to_string();
    let pair_code_text = app.peer_code_input.read(cx).text().trim().to_string();

    let qr_payload = app.active_pair_bundle.as_ref().and_then(|bundle| {
        let host = bundle
            .urls
            .iter()
            .find(|u| u.starts_with("https://"))
            .or_else(|| bundle.urls.iter().find(|u| !u.contains("127.0.0.1")))?;
        let origin = if pwa_origin.is_empty() {
            host.trim_end_matches('/').to_string()
        } else {
            pwa_origin.trim_end_matches('/').to_string()
        };
        let encoded_host: String =
            url::form_urlencoded::byte_serialize(host.as_bytes()).collect();
        let encoded_pair: String =
            url::form_urlencoded::byte_serialize(bundle.pairing_code.as_bytes()).collect();
        Some(format!("{origin}/#host={encoded_host}&pair={encoded_pair}"))
    });
    let pwa_valid = pwa_origin.is_empty()
        || (pwa_origin.starts_with("https://") && !pwa_origin.contains(char::is_whitespace));

    let link_open = app.modal_state.devices_link_open;
    let tunnel_open = app.modal_state.devices_tunnel_open;
    let pwa_open = app.modal_state.devices_pwa_open;

    div()
        .flex()
        .flex_col()
        .gap(px(12.0))
        // === 群組內的電腦 ===
        .when(!remote_peers.is_empty(), |el| {
            let count = remote_peers.len();
            let (outer, inner) = (t.radius(t.dialog().row_outer_radius), t.dialog().row_inner_radius);
            el.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(12.0))
                    .child(
                        div()
                            .text_size(t.font(15.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(t.text)
                            .child("群組內的電腦"),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(t.dialog().row_gap))
                            .children(remote_peers.into_iter().enumerate().map(|(i, peer)| {
                                let removable = !app.is_primary_env(&peer.id)
                                    || (app.remote.connected && app.online_devices().iter().any(|id| id != &peer.id));
                                let pid = peer.id.clone();
                                let manage = peer.id.clone();
                                let pname = peer.name.clone();
                                let (tone, st_icon, st_label) = match peer.status.as_str() {
                                    "online" => (StatusTone::Success, Some("icons/circle-check.svg"), "線上"),
                                    "connecting" => (StatusTone::Accent, None, "連線中"),
                                    _ => (StatusTone::Muted, Some("icons/circle-dashed.svg"), "離線"),
                                };
                                let url_str = peer
                                    .active_url
                                    .clone()
                                    .or_else(|| peer.urls.first().cloned())
                                    .unwrap_or_else(|| "離線".to_string());

                                div()
                                    .px(px(t.dialog().row_padding_x))
                                    .py(px(14.0))
                                    .smooth_corners(group_corners(i, count, outer, inner), t.muted)
                                    .children(super::row_line(i == 0, t.dialog().row_padding_x, t))
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap(px(12.0))
                                    .text_size(t.font(13.0))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .flex()
                                            .flex_col()
                                            .gap(px(2.0))
                                            .child(
                                                div()
                                                    .flex()
                                                    .items_center()
                                                    .gap(px(8.0))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .child(
                                                        div()
                                                            .truncate()
                                                            .child(SharedString::from(peer.name)),
                                                    )
                                                    .child(render_md_status(
                                                        st_label, st_icon, tone, t,
                                                    )),
                                            )
                                            .child(
                                                div()
                                                    .text_size(t.font(12.0))
                                                    .text_color(t.text_muted)
                                                    .truncate()
                                                    .child(if app.is_this_machine(&pid) {
                                                        "本機"
                                                    } else if peer.status != "online" {
                                                        "尚未連線"
                                                    } else if !crate::pairing::direct_route(&url_str) {
                                                        "Tunnel"
                                                    } else {
                                                        "區域網路 / Tailscale"
                                                    }),
                                            ),
                                    )
                                    .when(peer.status == "online", |el| el.child(render_md_btn(
                                        SharedString::from(format!("manage-{i}")),
                                        if selected.is_some_and(|env| env.id == manage) { "管理中" } else { "管理" }, None,
                                        BtnVariant::Tonal, true,
                                        app.modal_state.devices_generating_pair || app.modal_state.devices_tunnel_busy
                                            || (!app.is_primary_env(&manage) && !app.remote.member_settings.contains_key(&manage)), t,
                                        cx.listener(move |app, _, _, cx| {
                                            let hostname = if app.is_primary_env(&manage) {
                                                app.settings.tunnel_hostname.clone()
                                            } else if let Some(settings) = app.remote.member_settings.get(&manage) {
                                                settings.tunnel_hostname.clone()
                                            } else { return };
                                            app.remote.managed_id = Some(manage.clone());
                                            app.tunnel_hostname_input.update(cx, |i, cx| i.set_text(hostname, cx));
                                            app.tunnel_token_input.update(cx, |i, cx| i.clear(cx));
                                            app.active_pair_bundle = None;
                                            cx.notify();
                                        }),
                                    )))
                                    .when(removable, |el| el.child(render_md_icon_btn(
                                        SharedString::from(format!("dev-rm-peer-{i}")),
                                        "icons/trash-2.svg",
                                        BtnVariant::Danger,
                                        true,
                                        false,
                                        t,
                                        cx.listener(move |this, _, _, cx| {
                                            this.modal_state.confirm = Some(PendingConfirm {
                                                message: format!("移除「{pname}」？"),
                                                confirm_label: "移除".to_string(),
                                                action: ConfirmActionKind::DeletePeer {
                                                    id: pid.clone(),
                                                },
                                            });
                                            cx.notify();
                                        }),
                                    )))
                            })),
                    ),
            )
        })
        .when(!app.remote.mobiles.is_empty(), |el| el
            .child(div().font_weight(FontWeight::SEMIBOLD).child("已加入的行動裝置"))
            .children(app.remote.mobiles.iter().enumerate().map(|(i, id)| {
                let id = id.clone();
                let label = format!("行動裝置 · {}", id.trim_start_matches("mobile_").chars().take(6).collect::<String>());
                div().flex().items_center().justify_between().px(px(16.0)).py(px(10.0))
                    .smooth(t.card_radius(), t.muted).child(label.clone())
                    .child(render_md_icon_btn(
                        SharedString::from(format!("remove-mobile-{i}")), "icons/trash-2.svg",
                        BtnVariant::Danger, true, false, t,
                        cx.listener(move |app, _, _, cx| {
                            app.modal_state.confirm = Some(PendingConfirm {
                                message: format!("移除「{label}」？"),
                                confirm_label: "移除".into(),
                                action: ConfirmActionKind::DeletePeer { id: id.clone() },
                            });
                            cx.notify();
                        }),
                    ))
            })))
        // === Pairing & QR card ===
        .child(
            div()
                .p(px(16.0))
                .smooth(t.card_radius(), t.muted)
                .flex()
                .flex_col()
                .gap(px(12.0))
                .text_size(t.font(13.0))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(8.0))
                        .child(div().font_weight(FontWeight::SEMIBOLD).child(
                            app.remote.managed_id.as_ref().and_then(|id| app.devices().into_iter().find(|(key, _)| key == id))
                                .map(|(_, name)| format!("透過 {name} 邀請")).unwrap_or_else(|| "邀請加入群組".to_owned())
                        ))
                        .child(render_md_btn(
                            "dev-gen-pair",
                            if app.modal_state.devices_generating_pair {
                                "產生中…"
                            } else if app.active_pair_bundle.is_some() {
                                "重新產生"
                            } else {
                                "產生配對碼"
                            },
                            None,
                            BtnVariant::Tonal,
                            true,
                            app.modal_state.devices_generating_pair,
                            t,
                            cx.listener(|this, _, _, cx| {
                                let base = match this.remote.managed_id.as_deref().map(|id| this.base_url_for_env(id)).transpose() {
                                    Ok(base) => base.flatten(),
                                    Err(error) => { this.toast(error, true); return; }
                                };
                                this.modal_state.devices_generating_pair = true;
                                let api = this.api.clone();
                                let tx = this.ui_tx.clone();
                                this.rt.spawn(async move {
                                    match api.generate_pair_code_for(base.as_deref()).await {
                                        Ok(bundle) => {
                                            let _ = tx.send(UiSignal::PairCodeGenerated(bundle));
                                        }
                                        Err(e) => {
                                            let _ = tx.send(UiSignal::Toast {
                                                text: format!("產生配對碼失敗：{e}"),
                                                is_error: true,
                                            });
                                        }
                                    }
                                    let _ = tx.send(UiSignal::ModalSignal(
                                        ModalSignal::DevicesBusyDone,
                                    ));
                                });
                                cx.notify();
                            }),
                        )),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(8.0))
                        .child("允許同一個網路的裝置直接連線")
                        .child(render_switch(
                            "dev-lan",
                            settings.lan_enabled,
                            app.modal_state.devices_tunnel_busy,
                            t,
                            cx.listener(|this, _, _, cx| {
                                let enabled = !this.remote.managed_id.as_deref()
                                    .filter(|id| !this.is_primary_env(id))
                                    .and_then(|id| this.remote.member_settings.get(id))
                                    .unwrap_or(&this.settings).lan_enabled;
                                patch_connection(this, json!({ "lanEnabled": enabled }), "設定區域網路連線失敗");
                                cx.notify();
                            }),
                        )),
                )
                .when_some(app.active_pair_bundle.as_ref(), |el, bundle| {
                    let code_copy = bundle.pairing_code.clone();
                    let expires = DateTime::parse_from_rfc3339(&bundle.expires_at)
                        .ok()
                        .map(|d| d.with_timezone(&Local).format("%H:%M:%S").to_string())
                        .unwrap_or_else(|| bundle.expires_at.clone());
                    el.child(
                        div()
                            .pt(px(4.0))
                            .flex()
                            .flex_col()
                            .items_center()
                            .gap(px(12.0))
                            .child(match (&qr_payload, pwa_valid) {
                                (Some(payload), true) => render_qr_widget(payload, 148.0, t.nested_radius(t.card_radius(), 16.0)),
                                _ => div()
                                    .text_size(t.font(13.0))
                                    .text_color(t.text_muted)
                                    .child("請先開啟網路直接連線或 Cloudflare Tunnel")
                                    .into_any_element(),
                            })
                            .child(render_md_btn(
                                "dev-copy-pair",
                                bundle.pairing_code.clone(),
                                Some("icons/copy.svg"),
                                BtnVariant::Tonal,
                                false,
                                false,
                                t,
                                cx.listener(move |this, _, _, cx| {
                                    cx.write_to_clipboard(ClipboardItem::new_string(
                                        code_copy.clone(),
                                    ));
                                    this.toast("已複製配對碼", false);
                                    cx.notify();
                                }),
                            ))
                            .child(
                                div()
                                    .text_size(t.font(12.0))
                                    .text_color(t.text_muted)
                                    .child(SharedString::from(format!("有效期限：{expires}"))),
                            ),
                    )
                }),
        )
        // === Collapsible: 輸入配對碼連結其他電腦 ===
        .child(
            div()
                .px(px(16.0))
                .when(link_open, |s| s.pb(px(16.0)))
                .smooth(t.card_radius(), t.muted)
                .flex()
                .flex_col()
                .gap(px(10.0))
                .text_size(t.font(13.0))
                .child(
                    div()
                        .id("dev-link-disclosure")
                        .min_h(px(50.0))
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(8.0))
                        .font_weight(FontWeight::MEDIUM)
                        .on_tap(cx.listener(|this, _, _, cx| {
                            this.modal_state.devices_link_open =
                                !this.modal_state.devices_link_open;
                            cx.notify();
                        }))
                        .child("輸入配對碼連結其他電腦")
                        .child(
                            svg()
                                .path(crate::icons::svg_path(if link_open {
                                    "icons/chevron-down.svg"
                                } else {
                                    "icons/chevron-right.svg"
                                }))
                                .size(px(16.0))
                                .text_color(t.text_muted),
                        ),
                )
                .when(link_open, |el| {
                    el.child(render_pill_input(app.peer_url_input.clone(), None, t))
                        .child(render_pill_input(app.peer_code_input.clone(), None, t))
                        .child(render_pill_input(
                            app.modal_state.peer_name_input.clone(),
                            None,
                            t,
                        ))
                        .child(
                            div()
                                .pt(px(4.0))
                                .flex()
                                .justify_end()
                                .child(render_md_btn(
                                    "dev-link-peer-btn",
                                    if app.modal_state.devices_linking {
                                        "連結中…"
                                    } else {
                                        "連結"
                                    },
                                    None,
                                    BtnVariant::Filled,
                                    false,
                                    app.modal_state.devices_linking || pair_code_text.is_empty() || pair_url_text.is_empty(),
                                    t,
                                    cx.listener(|this, _, _, cx| {
                                        link_peer_from_settings(this, cx);
                                    }),
                                )),
                        )
                }),
        )
        // === Collapsible: Cloudflare Tunnel ===
        .child(
            div()
                .px(px(16.0))
                .when(tunnel_open, |s| s.pb(px(16.0)))
                .smooth(t.card_radius(), t.muted)
                .flex()
                .flex_col()
                .gap(px(10.0))
                .text_size(t.font(13.0))
                .child(
                    div()
                        .id("dev-tunnel-disclosure")
                        .min_h(px(50.0))
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .on_tap(cx.listener(|this, _, _, cx| {
                            this.modal_state.devices_tunnel_open =
                                !this.modal_state.devices_tunnel_open;
                            cx.notify();
                        }))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(10.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(
                                    svg()
                                        .path(crate::icons::svg_path("icons/globe.svg"))
                                        .size(px(16.0))
                                        .text_color(t.text_muted),
                                )
                                .child("Cloudflare Tunnel"),
                        )
                        .child(render_md_status(
                            if tunnel_running { "運行中" } else { "未啟動" },
                            Some(if tunnel_running {
                                "icons/circle-check.svg"
                            } else {
                                "icons/circle-dashed.svg"
                            }),
                            if tunnel_running {
                                StatusTone::Success
                            } else {
                                StatusTone::Muted
                            },
                            t,
                        ))
                        .child(
                            div().ml_auto().child(
                                svg()
                                    .path(crate::icons::svg_path(if tunnel_open {
                                        "icons/chevron-down.svg"
                                    } else {
                                        "icons/chevron-right.svg"
                                    }))
                                    .size(px(16.0))
                                    .text_color(t.text_muted),
                            ),
                        ),
                )
                .when(tunnel_open, |el| {
                    el.child(
                        div()
                            .flex()
                            .flex_row()
                            .gap(px(12.0))
                            .child(
                                div()
                                    .flex_1()
                                    .flex()
                                    .flex_col()
                                    .gap(px(6.0))
                                    .child(
                                        div()
                                            .text_size(t.font(12.0))
                                            .text_color(t.text_muted)
                                            .child(if settings.has_tunnel_token {
                                                "Tunnel Token (已設定，留空保留)"
                                            } else {
                                                "Tunnel Token"
                                            }),
                                    )
                                    .child(render_pill_input(
                                        app.tunnel_token_input.clone(),
                                        None,
                                        t,
                                    )),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .flex()
                                    .flex_col()
                                    .gap(px(6.0))
                                    .child(
                                        div()
                                            .text_size(t.font(12.0))
                                            .text_color(t.text_muted)
                                            .child("主機名稱"),
                                    )
                                    .child(render_pill_input(
                                        app.tunnel_hostname_input.clone(),
                                        None,
                                        t,
                                    )),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .justify_end()
                            .gap(px(8.0))
                            .child(render_md_btn(
                                "dev-tunnel-ai",
                                "請 AI 設定",
                                Some("icons/bot.svg"),
                                BtnVariant::Secondary,
                                false,
                                app.modal_state.devices_tunnel_busy,
                                t,
                                cx.listener(|this, _, _, cx| set_up_tunnel_with_ai(this, cx)),
                            ))
                            .when(tunnel_running, |el| el.child(render_md_btn(
                                "dev-tunnel-stop",
                                "停用",
                                None,
                                BtnVariant::Secondary,
                                false,
                                app.modal_state.devices_tunnel_busy,
                                t,
                                cx.listener(|this, _, _, cx| {
                                    this.modal_state.confirm = Some(PendingConfirm {
                                        message: "停用後，其他裝置會連不上這台電腦".to_string(),
                                        confirm_label: "停用".to_string(),
                                        action: ConfirmActionKind::StopTunnel,
                                    });
                                    cx.notify();
                                }),
                            )))
                            .child(render_md_btn(
                                "dev-tunnel-restart",
                                if app.modal_state.devices_tunnel_busy {
                                    "啟動中…"
                                } else if tunnel_running {
                                    "重新啟動"
                                } else {
                                    "啟動"
                                },
                                None,
                                BtnVariant::Tonal,
                                false,
                                app.modal_state.devices_tunnel_busy,
                                t,
                                cx.listener(|this, _, _, cx| {
                                    restart_tunnel_from_settings(this, cx);
                                }),
                            )),
                    )
                }),
        )
        // === Collapsible: 自訂 PWA 網址 ===
        .child(
            div()
                .px(px(16.0))
                .when(pwa_open, |s| s.pb(px(16.0)))
                .smooth(t.card_radius(), t.muted)
                .flex()
                .flex_col()
                .gap(px(10.0))
                .text_size(t.font(13.0))
                .child(
                    div()
                        .id("dev-pwa-disclosure")
                        .min_h(px(50.0))
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(8.0))
                        .font_weight(FontWeight::MEDIUM)
                        .on_tap(cx.listener(|this, _, _, cx| {
                            this.modal_state.devices_pwa_open =
                                !this.modal_state.devices_pwa_open;
                            cx.notify();
                        }))
                        .child("自訂 PWA 網址")
                        .child(
                            svg()
                                .path(crate::icons::svg_path(if pwa_open {
                                    "icons/chevron-down.svg"
                                } else {
                                    "icons/chevron-right.svg"
                                }))
                                .size(px(16.0))
                                .text_color(t.text_muted),
                        ),
                )
                .when(pwa_open, |el| {
                    el.child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(6.0))
                            .child(
                                div()
                                    .text_size(t.font(13.0))
                                    .font_weight(FontWeight::MEDIUM)
                                    .child("僅適用於自行部署的 HTTPS 網站"),
                            )
                            .child(render_pill_input(
                                app.modal_state.pwa_origin_input.clone(),
                                None,
                                t,
                            )),
                    )
                }),
        )
        .when(app.remote.connected || (app.local_environment.is_some() && (!app.remote.mobiles.is_empty() || app.peers.iter().any(|p| !p.is_local))), |el| el.child(render_unpair(app, t, cx)))
        .into_any_element()
}

/// Forgets the computer this app was paired with. The second press confirms.
fn render_unpair(app: &TavcodeApp, t: &ThemeTokens, cx: &mut Context<TavcodeApp>) -> impl IntoElement + use<> {
    let asked = app.remote.confirm_forget;
    div().flex().child(render_md_btn(
        "unpair",
        if asked { "確認離開群組" } else { "離開群組" },
        None,
        BtnVariant::Danger,
        false,
        false,
        t,
        cx.listener(|this, _, _, cx| this.forget_pairing(cx)),
    ))
}

pub(crate) fn render_qr_widget(value: &str, size: f32, radius: f32) -> AnyElement {
    let Some(qr) = encode_qr(value) else {
        return div().into_any_element();
    };
    let cell = (size / qr.size as f32).floor().max(2.0);
    let inner_size = cell * qr.size as f32;
    div()
        .p(px(8.0))
        .smooth(radius, rgb(0xFFFFFF))
        .child(
            div()
                .w(px(inner_size))
                .h(px(inner_size))
                .flex()
                .flex_col()
                .children((0..qr.size).map(|r| {
                    div()
                        .h(px(cell))
                        .flex()
                        .flex_row()
                        .children((0..qr.size).map(|c| {
                            div()
                                .w(px(cell))
                                .h(px(cell))
                                .when(qr.get(r, c), |s| s.bg(rgb(0x0F172A)))
                        }))
                })),
        )
        .into_any_element()
}

fn managed_api(app: &mut TavcodeApp) -> Option<crate::api::ApiClient> {
    match app.device_api(app.remote.managed_id.as_deref()) {
        Ok(api) => Some(api),
        Err(error) => { app.toast(error, true); None }
    }
}

fn link_peer_from_settings(app: &mut TavcodeApp, cx: &mut Context<TavcodeApp>) {
    let url = app.peer_url_input.read(cx).text().trim().to_string();
    let code = app.peer_code_input.read(cx).text().trim().to_string();
    let name = app
        .modal_state
        .peer_name_input
        .read(cx)
        .text()
        .trim()
        .to_string();
    // The fields are cleared once it worked, so a typo does not cost the whole form.
    let Some(api) = managed_api(app) else { return };
    app.modal_state.devices_linking = true;
    let tx = app.ui_tx.clone();
    app.rt.spawn(async move {
        let u = (!url.is_empty()).then_some(url.as_str());
        let n = (!name.is_empty()).then_some(name.as_str());
        match api.link_peer(u, &code, n).await {
            Ok(peer) => {
                let _ = tx.send(UiSignal::PeerLinked(Box::new(peer)));
            }
            Err(e) => {
                let _ = tx.send(UiSignal::Toast {
                    text: format!("連結失敗：{e}"),
                    is_error: true,
                });
            }
        }
        let _ = tx.send(UiSignal::ModalSignal(ModalSignal::DevicesBusyDone));
    });
    cx.notify();
}

pub(super) fn stop_tunnel(app: &mut TavcodeApp) {
    patch_connection(app, json!({ "tunnelEnabled": false }), "停用 Tunnel 失敗");
}

/// Changes how others reach this computer. A pairing code already shown holds the old addresses.
pub(crate) fn patch_connection(app: &mut TavcodeApp, patch: serde_json::Value, failure: &'static str) {
    app.active_pair_bundle = None;
    let Some(api) = managed_api(app) else { return };
    app.modal_state.devices_tunnel_busy = true;
    let tx = app.ui_tx.clone();
    app.rt.spawn(async move {
        if let Err(e) = api.patch_settings(&patch, None).await {
            let _ = tx.send(UiSignal::Toast { text: format!("{failure}：{e}"), is_error: true });
        }
        let _ = tx.send(UiSignal::ModalSignal(ModalSignal::DevicesBusyDone));
    });
}

/// Opens a conversation on the managed computer whose agent sets the tunnel up.
pub(crate) fn set_up_tunnel_with_ai(app: &mut TavcodeApp, cx: &mut Context<TavcodeApp>) {
    let Some(device) = app.remote.managed_id.clone().or_else(|| app.primary_environment.as_ref().map(|e| e.id.clone())) else {
        return;
    };
    let Some(choice) = app.model_for_device(&device) else {
        app.toast("這台電腦上沒有可用的服務供應商", true);
        cx.notify();
        return;
    };
    let api = match app.device_api(Some(&device)) {
        Ok(api) => api,
        Err(error) => {
            app.toast(error, true);
            cx.notify();
            return;
        }
    };
    let prompt = tunnel_prompt(&device, &app.daemon_cfg);
    let (auto_pull, runtime_mode) = (app.modal_state.auto_pull, app.selected_runtime_mode);
    let tx = app.ui_tx.clone();
    app.rt.spawn(async move {
        let created = async {
            // It belongs to no project, so it runs in the home folder.
            let home = api.browse_dirs("", false, None).await?;
            api.create_thread(&CreateThreadInput {
                auto_pull,
                environment_id: Some(device),
                project_id: None,
                parent_thread_id: None,
                title: Some("設定 Cloudflare Tunnel".to_string()),
                cwd: home.dir,
                isolation: Some("shared".to_string()),
                provider_instance_id: choice.instance_id.unwrap_or_default(),
                model: Some(choice.model),
                thinking_level: Some(choice.thinking),
                runtime_mode: Some(runtime_mode),
                initial_prompt: Some(prompt),
                attachments: None,
            }, None).await
        };
        let _ = tx.send(match created.await {
            Ok(thread) => UiSignal::ThreadCreated(Box::new(thread)),
            Err(e) => UiSignal::Toast { text: format!("建立對話失敗：{e}"), is_error: true },
        });
    });
    leave_now(app, Leave::Close, cx);
}

/// The port of another computer is unknown here, so its agent starts from the usual one.
fn tunnel_prompt(device: &str, daemon: &DaemonConfig) -> String {
    let port = if daemon.is_trusted_local_endpoint { daemon.port } else { 4380 };
    include_str!("tunnel_setup.md")
        .replace("{{ADDRESS}}", &format!("http://127.0.0.1:{port}"))
        .replace("{{DEVICE}}", device)
}

#[test]
fn the_tunnel_prompt_names_the_computer() {
    let prompt = tunnel_prompt("env_1", &DaemonConfig {
        host: "127.0.0.1".into(), port: 5000, base_url: "http://127.0.0.1:5000".into(),
        auth_token: None, no_spawn: false, is_trusted_local_endpoint: true,
    });
    assert!(prompt.contains("http://127.0.0.1:5000") && prompt.contains("env_1"));
    assert!(!prompt.contains("{{"));
}

fn restart_tunnel_from_settings(app: &mut TavcodeApp, cx: &mut Context<TavcodeApp>) {
    let hostname = app.tunnel_hostname_input.read(cx).text().trim().to_string();
    let token = app.tunnel_token_input.read(cx).text().trim().to_string();
    let mut patch = json!({
        "tunnelEnabled": true,
        "tunnelHostname": hostname,
    });
    if !token.is_empty() {
        patch["tunnelToken"] = json!(token);
    }
    let Some(api) = managed_api(app) else { return };
    app.tunnel_token_input.update(cx, |i, cx| i.clear(cx));
    app.modal_state.devices_tunnel_busy = true;
    let tx = app.ui_tx.clone();
    app.rt.spawn(async move {
        if let Err(e) = api.patch_settings(&patch, None).await {
            let _ = tx.send(UiSignal::Toast {
                text: format!("啟動 Tunnel 失敗：{e}"),
                is_error: true,
            });
            let _ = tx.send(UiSignal::ModalSignal(ModalSignal::DevicesBusyDone));
            return;
        }
        match api.restart_tunnel().await {
            Ok(status) => {
                let failed = status.running == Some(false);
                let _ = tx.send(UiSignal::Toast {
                    text: if failed {
                        status.error.unwrap_or_else(|| "Tunnel 未啟動".to_string())
                    } else {
                        "已啟動 Cloudflare Tunnel".to_string()
                    },
                    is_error: failed,
                });
            }
            Err(e) => {
                let _ = tx.send(UiSignal::Toast {
                    text: format!("啟動 Tunnel 失敗：{e}"),
                    is_error: true,
                });
            }
        }
        let _ = tx.send(UiSignal::ModalSignal(ModalSignal::DevicesBusyDone));
    });
    cx.notify();
}
