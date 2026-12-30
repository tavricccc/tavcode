//! Finds conversations by title and content.
use crate::db::{DaemonStore, ThreadListFilter};
use crate::types::Thread;
use serde_json::{json, Value};
use std::collections::HashMap;

/// As many threads as the content search returns at once.
const CONTENT_LIMIT: usize = 200;

struct Hit {
    in_title: bool,
    snippet: String,
    count: usize,
}

fn find(store: &DaemonStore, threads: &HashMap<String, Thread>, text: &str) -> HashMap<String, Hit> {
    let lower = text.to_lowercase();
    let mut hits: HashMap<String, Hit> = store
        .search_threads_by_content(text, CONTENT_LIMIT)
        .into_iter()
        .filter(|h| threads.contains_key(&h.thread_id))
        .map(|h| (h.thread_id, Hit { in_title: false, snippet: h.snippet, count: h.match_count }))
        .collect();
    for thread in threads.values().filter(|t| t.title.to_lowercase().contains(&lower)) {
        hits.entry(thread.id.clone())
            .or_insert(Hit { in_title: false, snippet: String::new(), count: 0 })
            .in_title = true;
    }
    hits
}

/// Title matches first, then the most recent. When the whole phrase is nowhere, looks for all of its words.
pub(super) fn search_all_threads(
    store: &DaemonStore,
    query: &str,
    project_id: Option<&str>,
    exclude: Option<&str>,
    limit: usize,
) -> Vec<Value> {
    let threads: HashMap<String, Thread> = store
        .list_threads(&ThreadListFilter { project_id: project_id.map(String::from), ..Default::default() })
        .into_iter()
        .filter(|t| Some(t.id.as_str()) != exclude)
        .map(|t| (t.id.clone(), t))
        .collect();
    let mut hits = find(store, &threads, query);
    let words: Vec<&str> = query.split_whitespace().collect();
    if hits.is_empty() && words.len() > 1 {
        hits = find(store, &threads, words[0]);
        for word in &words[1..] {
            let more = find(store, &threads, word);
            hits.retain(|id, hit| {
                let Some(other) = more.get(id) else { return false };
                hit.in_title |= other.in_title;
                hit.count += other.count;
                if hit.snippet.is_empty() {
                    hit.snippet = other.snippet.clone();
                }
                true
            });
        }
    }
    let mut found: Vec<(&Thread, Hit)> = hits.into_iter().map(|(id, hit)| (&threads[&id], hit)).collect();
    found.sort_by(|(a, x), (b, y)| {
        y.in_title.cmp(&x.in_title).then_with(|| b.last_message_at.cmp(&a.last_message_at))
    });
    found
        .into_iter()
        .take(limit)
        .map(|(t, hit)| {
            json!({
                "id": t.id,
                "title": t.title,
                "projectId": t.project_id,
                "projectName": t.project_name,
                "parentThreadId": t.parent_thread_id,
                "status": t.status,
                "settled": t.settled,
                "lastMessageAt": t.last_message_at,
                "matchCount": hit.count,
                "snippet": hit.snippet,
            })
        })
        .collect()
}
