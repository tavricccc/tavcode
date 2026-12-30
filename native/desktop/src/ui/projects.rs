//! Projects a new chat can start in (matching apps/web/src/lib/projectChoices.ts).

use super::peers::folder_name;
use crate::project_paths::is_managed_worktree;
use crate::protocol::{Project, Thread};

#[derive(Debug, Clone, PartialEq)]
pub struct ProjectChoice {
    key: String,
    pub name: String,
    /// Device and folder. A repository can be on several devices.
    pub locations: Vec<(String, String)>,
}

impl ProjectChoice {
    pub fn is_at(&self, env_id: &str, path: &str) -> bool {
        self.locations.iter().any(|(env, at)| env == env_id && at == path)
    }

    /// The chosen device always wins. Another one is used only when the project is not on it.
    pub fn locate(&self, env_id: &str, online: &[String]) -> Option<&(String, String)> {
        let on = |wanted: &dyn Fn(&String) -> bool| self.locations.iter().find(|(env, _)| wanted(env));
        on(&|env| env == env_id).or_else(|| on(&|env| online.contains(env))).or(self.locations.first())
    }

    pub fn place(&self, devices: &[(String, String)]) -> String {
        let name = |env: &str| devices.iter().find(|(id, _)| id == env).map(|(_, name)| name.as_str());
        match self.locations.as_slice() {
            [(env, path)] => match name(env) {
                Some(device) if devices.len() > 1 => format!("{device} · {path}"),
                _ => path.clone(),
            },
            many => many.iter().filter_map(|(env, _)| name(env)).collect::<Vec<_>>().join(" · "),
        }
    }
}

pub fn collect_project_choices(projects: &[Project], threads: &[Thread]) -> Vec<ProjectChoice> {
    let known = |env: &str, path: &str| projects.iter().find(|p| p.environment_id == env && p.path == path);
    let saved = projects
        .iter()
        // A folder that is gone from its device fails every time it is chosen.
        .filter(|p| !p.missing)
        .map(|p| (p.repo_key.as_deref(), p.name.clone(), p.environment_id.as_str(), p.path.as_str()));
    let used = threads
        .iter()
        .filter(|t| t.worktree_path.is_none() && !t.cwd.is_empty() && known(&t.environment_id, &t.cwd).is_none())
        .map(|t| {
            let name = t.project_name.clone().filter(|name| !name.is_empty());
            (None, name.unwrap_or_else(|| folder_name(&t.cwd)), t.environment_id.as_str(), t.cwd.as_str())
        });

    let mut choices: Vec<ProjectChoice> = Vec::new();
    for (repo, name, env, path) in saved.chain(used).filter(|(.., path)| !is_managed_worktree(path)) {
        let key = repo.map_or_else(|| format!("{env}\n{path}"), str::to_owned);
        let location = (env.to_owned(), path.to_owned());
        match choices.iter_mut().find(|choice| choice.key == key) {
            Some(choice) if choice.locations.contains(&location) => {}
            Some(choice) => choice.locations.push(location),
            None => choices.push(ProjectChoice { key, name, locations: vec![location] }),
        }
    }
    choices
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn project(env: &str, path: &str, repo: Option<&str>, missing: bool) -> Project {
        serde_json::from_value(json!({
            "id": path, "environmentId": env, "name": repo.unwrap_or("p"), "monogram": "P", "path": path,
            "repoKey": repo, "missing": missing,
        }))
        .unwrap()
    }

    fn thread(env: &str, cwd: &str) -> Thread {
        serde_json::from_value(json!({
            "id": cwd, "environmentId": env, "title": "t", "cwd": cwd, "providerInstanceId": "i",
            "providerDriver": "claude",
        }))
        .unwrap()
    }

    #[test]
    fn one_repository_on_two_devices_is_one_choice() {
        let projects = [
            project("pc", "C:\\repo", Some("org/repo"), false),
            project("pc", "C:\\repo\\.claude\\worktrees\\a", Some("org/repo"), false),
            project("mac", "/src/repo", Some("org/repo"), false),
            project("mac", "/gone", None, true),
        ];
        let threads = [thread("pc", "C:\\repo"), thread("mac", "/gone"), thread("mac", "/src/demo")];
        let choices = collect_project_choices(&projects, &threads);
        let names: Vec<_> = choices.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(names, ["org/repo", "demo"]);

        let repo = &choices[0];
        assert!(repo.is_at("mac", "/src/repo"));
        let devices = [("pc".to_owned(), "PC".to_owned()), ("mac".to_owned(), "Mac".to_owned())];
        assert_eq!(repo.place(&devices), "PC · Mac");
        assert_eq!(choices[1].place(&devices), "Mac · /src/demo");
        assert_eq!(repo.locate("mac", &[]).unwrap().1, "/src/repo");
        assert_eq!(repo.locate("phone", &["mac".to_owned()]).unwrap().1, "/src/repo");
    }
}
