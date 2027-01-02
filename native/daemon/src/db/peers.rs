use super::*;

#[derive(Debug, Clone)]
pub struct StoredPeer {
    pub peer: EnvironmentPeer,
    pub token: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

impl DaemonStore {
    // -------------------- Peers --------------------

    pub fn list_peers(&self) -> Vec<StoredPeer> {
        let conn = self.read_conn();
        let mut stmt = match conn.prepare_cached(
            "SELECT id, name, is_local, urls_json, active_url, status, version, last_seen_at,
                    tunnel_hostname, tunnel_running, token, created_at, updated_at
             FROM peers ORDER BY created_at ASC",
        ) {
            Ok(s) => s,
            Err(_) => return vec![],
        };
        stmt.query_map([], map_peer)
            .ok()
            .map(|it| it.filter_map(Result::ok).collect())
            .unwrap_or_default()
    }

    pub fn get_peer(&self, id: &str) -> Option<StoredPeer> {
        let conn = self.read_conn();
        let res = conn.prepare_cached(
            "SELECT id, name, is_local, urls_json, active_url, status, version, last_seen_at,
                    tunnel_hostname, tunnel_running, token, created_at, updated_at
             FROM peers WHERE id = ?1",
        )
        .ok()?
        .query_row(params![id], map_peer)
        .optional()
        .ok()
        .flatten();
        res
    }

    pub fn upsert_peer(&self, peer: &StoredPeer) -> StoredPeer {
        let ts = now_iso();
        let existing = self.get_peer(&peer.peer.id);
        let urls_json = serde_json::to_string(&peer.peer.urls).unwrap_or_else(|_| "[]".to_string());
        {
            let conn = self.writer.lock();
            let _ = conn.execute(
                "INSERT INTO peers (
                    id, name, is_local, urls_json, active_url, status, version, last_seen_at,
                    tunnel_hostname, tunnel_running, token, created_at, updated_at
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)
                 ON CONFLICT(id) DO UPDATE SET
                    name = excluded.name,
                    urls_json = excluded.urls_json,
                    active_url = excluded.active_url,
                    status = excluded.status,
                    version = excluded.version,
                    last_seen_at = excluded.last_seen_at,
                    tunnel_hostname = excluded.tunnel_hostname,
                    tunnel_running = excluded.tunnel_running,
                    token = COALESCE(excluded.token, peers.token),
                    updated_at = excluded.updated_at",
                params![
                    peer.peer.id,
                    peer.peer.name,
                    if peer.peer.is_local { 1 } else { 0 },
                    urls_json,
                    peer.peer.active_url,
                    peer.peer.status,
                    peer.peer.version,
                    peer.peer.last_seen_at,
                    peer.peer.tunnel_hostname,
                    if peer.peer.tunnel_running { 1 } else { 0 },
                    peer.token,
                    existing.map(|e| e.created_at).unwrap_or_else(|| ts.clone()),
                    ts
                ],
            );
        }
        self.get_peer(&peer.peer.id).unwrap()
    }

    pub fn delete_peer(&self, id: &str) -> bool {
        let conn = self.writer.lock();
        conn.execute("DELETE FROM peers WHERE id = ?1", params![id])
            .map(|n| n > 0)
            .unwrap_or(false)
    }
}
