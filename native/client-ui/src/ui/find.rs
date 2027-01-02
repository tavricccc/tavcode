//! Searching inside one conversation, also when it is opened from a result of the search in the list.

use super::*;
use crate::protocol::ThreadEvent;

#[derive(Debug, Clone)]
pub struct FindState {
    pub thread_id: String,
    pub query: String,
    pub match_index: usize,
    /// Where to go as soon as it is loaded.
    pub target: Option<FindTarget>,
}

/// The message that a result of the search in the list is about.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FindTarget {
    event_id: String,
    pub seq: i64,
}

impl FindTarget {
    /// The event as the conversation has it. Later news about a tool call are part of its first event.
    pub fn locate<'a>(&self, events: &'a [ThreadEvent]) -> Option<&'a ThreadEvent> {
        events.iter().find(|event| event.id == self.event_id).or_else(|| {
            let at = events.iter().rposition(|event| event.seq > 0 && event.seq <= self.seq)?;
            matches!(events[at].kind.as_str(), "tool_call" | "tool_update").then(|| &events[at])
        })
    }
}

impl TavcodeApp {
    pub(crate) fn toggle_find(&mut self, thread_id: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.find.as_ref().is_some_and(|f| f.thread_id == thread_id) {
            self.find = None;
        } else {
            self.find = Some(FindState {
                thread_id: thread_id.to_string(),
                query: String::new(),
                match_index: 0,
                target: None,
            });
            self.find_input.update(cx, |i, cx| i.clear(cx));
            let handle = self.find_input.read(cx).focus_handle(cx);
            window.focus(&handle, cx);
        }
        cx.notify();
    }

    /// After a result of the search in the list was opened: goes to what was found there.
    pub(super) fn find_search_result(&mut self, thread_id: &str, cx: &mut Context<Self>) {
        let query = self.filter_query.trim().to_owned();
        let Some(hit) = self.search_matches.get(thread_id).filter(|_| !query.is_empty()) else { return };
        let target = FindTarget { event_id: hit.event_id.clone(), seq: hit.seq };
        self.find_input.update(cx, |input, cx| input.set_text(query.clone(), cx));
        self.find = Some(FindState { thread_id: thread_id.to_owned(), query, match_index: 0, target: Some(target) });
        cx.notify();
    }

    pub(super) fn change_find_query(&mut self, query: &str) {
        // Filling the field for a search result is no change.
        if let Some(find) = self.find.as_mut().filter(|find| find.query != query) {
            find.query = query.to_owned();
            find.match_index = 0;
            find.target = None;
        }
    }

    fn find_target(&self, thread_id: &str) -> Option<&FindTarget> {
        self.find.as_ref().filter(|find| find.thread_id == thread_id)?.target.as_ref()
    }

    /// The event that older history has to reach back to.
    pub(super) fn find_reach(&self, thread_id: &str) -> Option<i64> {
        self.find_target(thread_id).map(|target| target.seq).filter(|seq| *seq > 0)
    }

    pub(super) fn give_up_find_target(&mut self, thread_id: &str) {
        if let Some(find) = self.find.as_mut().filter(|find| find.thread_id == thread_id) {
            find.target = None;
        }
    }

    /// Whether the place to go to is still being loaded. Asks for older messages until it is there.
    pub(super) fn await_find_target(&mut self, thread_id: &str) -> bool {
        let Some(seq) = self.find_target(thread_id).map(|target| target.seq) else { return false };
        if self.loading_history.contains_key(thread_id) {
            return true;
        }
        let Some(before) = self.history_before.get(thread_id).copied().filter(|before| seq > 0 && seq < *before) else {
            return false;
        };
        self.request_history(thread_id.to_owned(), Some(before));
        self.loading_history.contains_key(thread_id)
    }

    pub(crate) fn find_match_count(&self, thread_id: &str, query: &str) -> usize {
        self.timeline_state.find_match_count(thread_id, query).unwrap_or(0)
    }

    pub(crate) fn step_find_match(&mut self, delta: isize) {
        let Some(f) = &self.find else { return };
        let count = self.find_match_count(&f.thread_id, &f.query);
        if count == 0 {
            return;
        }
        if let Some(f) = &mut self.find {
            f.match_index = (f.match_index as isize + delta).rem_euclid(count as isize) as usize;
        }
    }
}

#[test]
fn a_search_result_leads_to_its_event() {
    let event = |id: &str, seq: i64, kind: &str| -> ThreadEvent {
        serde_json::from_value(serde_json::json!({ "id": id, "seq": seq, "threadId": "t", "kind": kind, "payload": {} })).unwrap()
    };
    let events = [event("a", 1, "user_message"), event("b", 2, "tool_call"), event("c", 9, "assistant_message")];
    let locate = |id: &str, seq| FindTarget { event_id: id.into(), seq }.locate(&events).map(|event| event.id.as_str());
    assert_eq!(locate("a", 1), Some("a"));
    // Output that arrived later belongs to the call before it.
    assert_eq!(locate("gone", 5), Some("b"));
    assert_eq!(locate("gone", 12), None);
    assert_eq!(locate("", 0), None);
}
