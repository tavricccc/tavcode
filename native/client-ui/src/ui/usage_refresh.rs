use super::*;

impl TavcodeApp {
    /// Opens the usage dialog on the quotas.
    pub(crate) fn open_quota(&mut self) {
        self.usage_tokens_open = false;
        self.active_modal = ActiveModal::Usage;
        self.refresh_old_usage();
    }

    /// Brings quotas on screen up to date without a message. New ones arrive as live updates.
    pub(crate) fn refresh_old_usage(&self) {
        let mut devices = vec![None];
        devices.extend(self.peer_links.keys().filter_map(|id| self.base_url_for_env(id).ok()?).map(Some));
        for base in devices {
            let api = self.api.clone();
            self.rt.spawn(async move {
                if let Err(error) = api.refresh_old_usage(base.as_deref()).await {
                    eprintln!("[usage] {error}");
                }
            });
        }
    }

    /// Shows what each device already counted, then what its newest logs add.
    pub(crate) fn refresh_token_usage(&mut self) {
        if self.modal_state.tokens_refreshing {
            return;
        }
        self.modal_state.tokens_refreshing = true;
        self.token_reports.retain(|id, _| {
            self.peer_links.contains_key(id)
                || self.primary_environment.as_ref().is_some_and(|env| env.id == *id)
        });
        let mut devices = vec![None];
        devices.extend(
            self.peer_links.keys().filter_map(|id| self.base_url_for_env(id).ok()?).map(Some),
        );
        let api = self.api.clone();
        let ui_tx = self.ui_tx.clone();
        self.rt.spawn(async move {
            let results = futures_util::future::join_all(devices.iter().map(|base| {
                let (api, tx, base) = (&api, &ui_tx, base.as_deref());
                async move {
                    let days = tokens::TOKEN_DAYS;
                    let _ = tx.send(UiSignal::TokenUsage(api.token_usage(days, base).await?));
                    let _ = tx.send(UiSignal::TokenUsage(api.refresh_token_usage(days, base).await?));
                    Ok::<_, anyhow::Error>(())
                }
            }))
            .await;
            let error = results.into_iter().find_map(Result::err).map(|e| e.to_string());
            let _ = ui_tx.send(UiSignal::TokenUsageDone(error));
        });
    }

    pub(crate) fn refresh_usage_now(&self) {
        let api = self.api.clone();
        let ui_tx = self.ui_tx.clone();
        let peers: Vec<_> = self.peer_links.keys().filter_map(|id| {
            let base = self.base_url_for_env(id).ok()??;
            Some((id.clone(), base))
        }).collect();
        self.rt.spawn(async move {
            let remote = futures_util::future::join_all(peers.into_iter().map(|(id, base)| {
                let api = api.clone();
                let tx = ui_tx.clone();
                async move {
                    let rows = api.refresh_usage(Some(&base)).await?;
                    let _ = tx.send(UiSignal::PeerUsage(id, rows));
                    Ok::<_, anyhow::Error>(())
                }
            }));
            let (local, results) = tokio::join!(api.refresh_usage(None), remote);
            let signal = match local {
                Err(e) => UiSignal::UsageRefreshFailed(e.to_string()),
                Ok(rows) => {
                    if let Some(error) = results.into_iter().find_map(Result::err) {
                        let _ = ui_tx.send(UiSignal::Toast {
                            text: format!("部分裝置額度更新失敗：{error}"), is_error: true,
                        });
                    }
                    UiSignal::UsageRefreshed(rows)
                }
            };
            let _ = ui_tx.send(signal);
        });
    }
}
