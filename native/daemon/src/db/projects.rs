use super::*;

impl DaemonStore {
    // -------------------- Projects --------------------

    pub fn list_projects(&self) -> Vec<Project> {
        let conn = self.read_conn();
        let mut stmt = match conn.prepare_cached(
            "SELECT id, environment_id, name, monogram, path, created_at, updated_at FROM projects ORDER BY updated_at DESC",
        ) {
            Ok(s) => s,
            Err(_) => return vec![],
        };
        stmt.query_map([], map_project)
            .ok()
            .map(|it| it.filter_map(Result::ok).collect())
            .unwrap_or_default()
    }

    pub fn get_project(&self, id: &str) -> Option<Project> {
        let conn = self.read_conn();
        let res = conn.prepare_cached(
            "SELECT id, environment_id, name, monogram, path, created_at, updated_at FROM projects WHERE id = ?1",
        )
        .ok()?
        .query_row(params![id], map_project)
        .optional()
        .ok()
        .flatten();
        res
    }

    pub fn find_project_by_path(&self, project_path: &str) -> Option<Project> {
        let norm = normalize_path_key(project_path);
        self.list_projects()
            .into_iter()
            .find(|p| normalize_path_key(&p.path) == norm)
    }

    pub fn ensure_project_for_cwd(&self, environment_id: &str, cwd: &str) -> Project {
        if let Some(existing) = self.find_project_by_path(cwd) {
            return existing;
        }
        let abs = std::fs::canonicalize(cwd)
            .unwrap_or_else(|_| PathBuf::from(cwd));
        let clean_abs = strip_win_verbatim(&abs);
        let name = clean_abs
            .file_name()
            .and_then(|s| s.to_str())
            .filter(|s| !s.is_empty())
            .unwrap_or("project")
            .to_string();
        self.create_project(environment_id, &name, &clean_abs.to_string_lossy(), None)
    }

    pub fn create_project(
        &self,
        environment_id: &str,
        name: &str,
        path_str: &str,
        monogram: Option<&str>,
    ) -> Project {
        let id = format!("prj_{}", random_hex(5));
        let ts = now_iso();
        let mono = monogram
            .map(|m| m.chars().take(2).collect::<String>().to_ascii_uppercase())
            .unwrap_or_else(|| derive_badge(name));
        {
            let conn = self.writer.lock();
            let _ = conn.execute(
                "INSERT INTO projects (id, environment_id, name, monogram, path, created_at, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                params![id, environment_id, name, mono, path_str, ts, ts],
            );
        }
        self.get_project(&id).unwrap()
    }
}

fn normalize_path_key(p: &str) -> String {
    let pb = PathBuf::from(p);
    let abs = std::fs::canonicalize(&pb).unwrap_or(pb);
    strip_win_verbatim(&abs)
        .to_string_lossy()
        .to_lowercase()
}

fn strip_win_verbatim(p: &Path) -> PathBuf {
    let s = p.to_string_lossy();
    if let Some(stripped) = s.strip_prefix(r"\\?\") {
        PathBuf::from(stripped)
    } else {
        p.to_path_buf()
    }
}
