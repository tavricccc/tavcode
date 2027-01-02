use super::*;

/// How much of a log the token statistics already cover.
pub struct TokenFile {
    pub stamp: String,
    pub offset: u64,
}

impl DaemonStore {
    // -------------------- Usage Snapshots --------------------

    pub fn list_usage_snapshots(&self) -> Vec<ProviderUsageSnapshot> {
        let conn = self.read_conn();
        let mut stmt = match conn.prepare_cached(
            "SELECT provider_instance_id, environment_id, environment_name, provider_instance_name,
                    driver, display_name, badge, available, reason, message, windows_json, checked_at
             FROM usage_snapshots ORDER BY display_name ASC",
        ) {
            Ok(s) => s,
            Err(_) => return vec![],
        };
        stmt.query_map([], map_usage_snapshot)
            .ok()
            .map(|it| it.filter_map(Result::ok).collect())
            .unwrap_or_default()
    }

    pub fn upsert_usage_snapshot(&self, s: &ProviderUsageSnapshot) {
        let conn = self.writer.lock();
        let windows_json = serde_json::to_string(&s.windows).unwrap_or_else(|_| "[]".to_string());
        let _ = conn.execute(
            "INSERT INTO usage_snapshots (
                provider_instance_id, environment_id, environment_name, provider_instance_name,
                driver, display_name, badge, available, reason, message, windows_json, checked_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)
             ON CONFLICT(provider_instance_id) DO UPDATE SET
                environment_id = excluded.environment_id,
                environment_name = excluded.environment_name,
                provider_instance_name = excluded.provider_instance_name,
                driver = excluded.driver,
                display_name = excluded.display_name,
                badge = excluded.badge,
                available = excluded.available,
                reason = excluded.reason,
                message = excluded.message,
                windows_json = excluded.windows_json,
                checked_at = excluded.checked_at",
            params![
                s.provider_instance_id,
                s.environment_id,
                s.environment_name,
                s.provider_instance_name,
                s.driver.as_str(),
                s.display_name,
                s.badge,
                if s.available { 1 } else { 0 },
                s.reason,
                s.message,
                windows_json,
                s.checked_at
            ],
        );
    }

    // -------------------- Token statistics --------------------

    pub fn save_token_source(&self, id: &str, driver: DriverKind, label: &str) {
        let _ = self.writer.lock().execute(
            "INSERT INTO token_sources (id, driver, label) VALUES (?1, ?2, ?3)
             ON CONFLICT(id) DO UPDATE SET label = excluded.label WHERE label <> excluded.label",
            params![id, driver.as_str(), label],
        );
    }

    pub fn token_files(&self, source: &str) -> HashMap<String, TokenFile> {
        let conn = self.read_conn();
        let Ok(mut stmt) = conn.prepare("SELECT path, stamp, offset FROM token_files WHERE source = ?1") else {
            return HashMap::new();
        };
        stmt.query_map([source], |r| {
            Ok((r.get(0)?, TokenFile { stamp: r.get(1)?, offset: r.get::<_, i64>(2)? as u64 }))
        })
        .map(|rows| rows.filter_map(Result::ok).collect())
        .unwrap_or_default()
    }

    /// Saves one log's responses together with how far it was read.
    pub fn save_token_records(&self, source: &TokenSource, path: &str, file: &TokenFile, records: &[TokenRecord]) {
        let mut conn = self.writer.lock();
        let mut save = || -> rusqlite::Result<()> {
            let tx = conn.transaction()?;
            {
                // A response repeats while it streams, each time with fuller counts. Uncached
                // input is the exception: a copy without cache counts reports the whole prompt.
                let mut stmt = tx.prepare_cached(
                    "INSERT INTO token_usage (driver, key, source, at, model, input, output, cache_read, cache_write, cache_write_1h)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
                     ON CONFLICT(driver, key) DO UPDATE SET
                        input = CASE
                            WHEN token_usage.cache_read + token_usage.cache_write > 0
                                AND excluded.cache_read + excluded.cache_write = 0 THEN token_usage.input
                            WHEN token_usage.cache_read + token_usage.cache_write = 0
                                AND excluded.cache_read + excluded.cache_write > 0 THEN excluded.input
                            ELSE max(token_usage.input, excluded.input) END,
                        output = max(token_usage.output, excluded.output),
                        cache_read = max(token_usage.cache_read, excluded.cache_read),
                        cache_write = max(token_usage.cache_write, excluded.cache_write),
                        cache_write_1h = max(token_usage.cache_write_1h, excluded.cache_write_1h)",
                )?;
                for r in records {
                    stmt.execute(params![
                        source.driver.as_str(), r.key, source.id, r.at, r.model,
                        r.input, r.output, r.cache_read, r.cache_write, r.cache_write_1h
                    ])?;
                }
            }
            tx.execute(
                "INSERT INTO token_files (source, path, stamp, offset) VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT(source, path) DO UPDATE SET stamp = excluded.stamp, offset = excluded.offset",
                params![source.id, path, file.stamp, file.offset as i64],
            )?;
            tx.commit()
        };
        if let Err(e) = save() {
            eprintln!("[tavcode-daemon] could not save token usage from {path}: {e}");
        }
    }

    pub fn token_usage_report(
        &self,
        days: u32,
        cost: impl Fn(&TokenRecord) -> Option<f64>,
    ) -> TokenUsageReport {
        let today = chrono::Local::now().date_naive();
        let since = today - chrono::Days::new(u64::from(days.saturating_sub(1)));
        let start = since.and_time(chrono::NaiveTime::MIN).and_local_timezone(chrono::Local).earliest();
        let conn = self.read_conn();
        // A price can depend on the length of one prompt, so responses are added up here.
        let read = || -> rusqlite::Result<Vec<TokenUsageRow>> {
            let mut stmt = conn.prepare(
                "SELECT date(u.at / 1000, 'unixepoch', 'localtime') AS day, u.driver, u.source,
                        coalesce(s.label, ''), u.model, u.input, u.output, u.cache_read,
                        u.cache_write, u.cache_write_1h
                 FROM token_usage u LEFT JOIN token_sources s ON s.id = u.source
                 WHERE u.at >= ?1 ORDER BY day, u.driver, u.source, u.model",
            )?;
            let mut found = stmt.query([start.map_or(0, |t| t.timestamp_millis())])?;
            let mut rows: Vec<TokenUsageRow> = Vec::new();
            while let Some(r) = found.next()? {
                let record = TokenRecord {
                    key: String::new(),
                    at: 0,
                    model: r.get(4)?,
                    input: r.get(5)?,
                    output: r.get(6)?,
                    cache_read: r.get(7)?,
                    cache_write: r.get(8)?,
                    cache_write_1h: r.get(9)?,
                };
                let cost = cost(&record);
                let day: String = r.get(0)?;
                let driver =
                    DriverKind::from_str_opt(&r.get::<_, String>(1)?).unwrap_or(DriverKind::Claude);
                let source: String = r.get(2)?;
                if let Some(row) = rows.last_mut().filter(|row| {
                    row.day == day
                        && row.driver == driver
                        && row.source == source
                        && row.model == record.model
                }) {
                    row.input += record.input;
                    row.output += record.output;
                    row.cache_read += record.cache_read;
                    row.cache_write += record.cache_write;
                    row.cost = row.cost.zip(cost).map(|(a, b)| a + b);
                } else {
                    rows.push(TokenUsageRow {
                        day,
                        driver,
                        source,
                        account: r.get(3)?,
                        model: record.model,
                        input: record.input,
                        output: record.output,
                        cache_read: record.cache_read,
                        cache_write: record.cache_write,
                        cost,
                    });
                }
            }
            Ok(rows)
        };
        let rows = read().unwrap_or_else(|e| {
            eprintln!("[tavcode-daemon] could not read token usage: {e}");
            Vec::new()
        });
        drop(conn);
        TokenUsageReport {
            environment_id: self.get_environment_id(),
            environment_name: self.get_app_settings().environment_name,
            today: today.to_string(),
            rows,
        }
    }
}
