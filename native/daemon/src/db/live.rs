use super::*;

impl DaemonStore {
    /// Tasks end with the agent's process, so they are kept beside the database.
    pub fn set_background_tasks(&self, thread_id: &str, tasks: Vec<ThreadBackgroundTask>) {
        let mut all = self.background_tasks.write();
        if tasks.is_empty() {
            all.remove(thread_id);
        } else {
            all.insert(thread_id.to_owned(), tasks);
        }
    }

    pub(super) fn with_live_state(&self, mut thread: Thread) -> Thread {
        if let Some(tasks) = self.background_tasks.read().get(&thread.id) {
            thread.background_tasks = tasks.clone();
        }
        if let Some(tasks) = self.own_tasks.read().get(&thread.id) {
            thread.background_tasks.extend(tasks.iter().cloned());
        }
        thread.asks = self.questions.read().contains_key(&thread.id);
        thread
    }

    /// Whether this changed anything.
    pub fn set_question(&self, thread_id: &str, request_id: &str, open: bool) -> bool {
        let mut all = self.questions.write();
        if open {
            return all.entry(thread_id.to_owned()).or_default().insert(request_id.to_owned());
        }
        let Some(asked) = all.get_mut(thread_id) else { return false };
        let removed = asked.remove(request_id);
        if asked.is_empty() {
            all.remove(thread_id);
        }
        removed
    }

    pub fn add_own_task(&self, thread_id: &str, task: ThreadBackgroundTask) {
        self.own_tasks.write().entry(thread_id.to_owned()).or_default().push(task);
    }

    pub fn remove_own_task(&self, thread_id: &str, task_id: &str) -> bool {
        let mut all = self.own_tasks.write();
        let Some(tasks) = all.get_mut(thread_id) else { return false };
        let before = tasks.len();
        tasks.retain(|task| task.id != task_id);
        let removed = tasks.len() < before;
        if tasks.is_empty() {
            all.remove(thread_id);
        }
        removed
    }

    /// Without what tavcode itself does.
    pub fn agent_tasks(&self, thread_id: &str) -> Vec<ThreadBackgroundTask> {
        self.background_tasks.read().get(thread_id).cloned().unwrap_or_default()
    }
}
