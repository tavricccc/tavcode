//! Pure, UI-independent chat bubble mode projection over [`opencode_kit::model`] messages.
//!
//! Matches GPUI's bubble-mode semantics (`native/client-ui/src/ui/messages.rs`):
//! - Each completed, non-blank assistant text segment becomes its own independent bubble;
//!   in-flight streaming segments stay hidden until the segment finishes (a later part starts,
//!   the provider finishes streaming the step, the step completes, or another message follows).
//! - Thinking (`Part::Reasoning`), tool calls (`Part::Tool`), single tool errors
//!   (`ToolStatus::Error`), shell notes (`Message::Note`), and routine session notices
//!   (agent/model switches, restarts, background shell/subagent completions) are hidden.
//! - Whole-turn failures become a calm [`BubbleItem::ReplyFailed`] bubble without raw
//!   diagnostics, except usage-limit / budget refusals which stay [`BubbleItem::UsageLimit`].
//! - Items the user must see or act on remain visible: user messages, pending approvals and
//!   forms, answered/dismissed question records, context compactions, and text notices.
//! - Toggling bubble mode never mutates the underlying [`Message`] slice; switching back to
//!   normal mode projects the full transcript intact.

use std::ops::Range;

use opencode_kit::model::{
    self, Assistant, Message, NoticeKind, Part, Pending, StepError, ToolPayload, ToolStatus,
};

pub use super::bubbles_status::{
    BubbleEntranceTracker, BubbleSubagent, EntranceObserve, SubagentLabel, SubagentSummary,
    clean_single_line, working_subagents_summary,
};

/// One visible item in chat bubble mode, referencing indices into the source `messages` or
/// `pending` slice without cloning message text or depending on UI types.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BubbleItem {
    /// User message (right-aligned bubble, plus any attachments/comments).
    User { message: usize },
    /// One finished, non-blank assistant text segment (left-aligned bubble).
    /// `text_ordinal` matches the `t-{id}-{n}` row key ordinal used by normal mode and Find.
    AssistantText {
        message: usize,
        part: usize,
        text_ordinal: u32,
    },
    /// Answered or user-dismissed `question` tool call preserved in the timeline.
    Question { message: usize, part: usize },
    /// Whole-turn failure rendered as a calm localized "Reply failed" / "回覆失敗" bubble.
    ReplyFailed { message: usize },
    /// Usage-limit / budget refusal kept as its dedicated notice rather than "Reply failed".
    UsageLimit { message: usize },
    /// Context compaction (running, completed, or failed).
    Compaction { message: usize },
    /// User-facing system text notice (`NoticeKind::Text`).
    SystemText { message: usize },
    /// Unresolved tool/action approval waiting on the user (`Pending::Permission`).
    PendingApproval { index: usize },
    /// Unresolved question/elicitation form waiting on the user (`Pending::Form`).
    PendingForm { index: usize },
}

/// Whether `err` is a usage-limit, rate-limit, or budget refusal that should remain its own
/// dedicated notice rather than collapsing into "Reply failed".
pub fn is_usage_limit_error(err: &StepError) -> bool {
    matches!(
        err.kind.as_str(),
        "provider.free-limit"
            | "provider.go-limit"
            | "provider.budget-limit"
            | "provider.model-budget-limit"
            | "provider.go-access"
            | "rate_limit"
            | "limit_reached"
    ) || err.status == Some(402)
}

/// Whether `msg` carries a usage-limit / budget error (used by row rendering to distinguish
/// limit notices from the generic "Reply failed" bubble).
pub fn is_message_usage_limit(msg: &Message) -> bool {
    match msg {
        Message::Assistant(a) => a.failure().is_some_and(is_usage_limit_error),
        Message::Notice(n) => n.idle_error().is_some_and(is_usage_limit_error),
        _ => false,
    }
}

/// Whether `Part::Text` at `(mi, pi)` in `messages` is still mid-stream and must stay hidden in
/// bubble mode until the segment finishes.
///
/// A text segment is considered still streaming only when:
/// 1. Its `Assistant` step is still open (`completed` and `streamed` are unset, no error/failure),
/// 2. No subsequent turn/message boundary (`Assistant`, `User`, `Note`, `Compaction`, or `Idle`)
///    has arrived after `mi`, and
/// 3. `pi` is the trailing part of `a.parts` (as soon as a tool call or later part appends, the
///    preceding text segment is complete and appears as its own bubble).
pub fn is_text_part_streaming(messages: &[Message], mi: usize, pi: usize) -> bool {
    let Some(Message::Assistant(a)) = messages.get(mi) else {
        return false;
    };
    if !matches!(a.parts.get(pi), Some(Part::Text { .. })) {
        return false;
    }
    let step_open = a.completed.is_none()
        && a.streamed.is_none()
        && !a.has_error()
        && a.failure().is_none();
    if !step_open || pi + 1 != a.parts.len() {
        return false;
    }
    !messages[mi + 1..].iter().any(|m| {
        matches!(
            m,
            Message::Assistant(_)
                | Message::User { .. }
                | Message::Note { .. }
                | Message::Compaction(_)
        ) || matches!(m, Message::Notice(n) if n.is_idle())
    })
}

/// Whether the left-aligned typing-dots bubble should show while the turn is running.
///
/// Matches GPUI's actual code (`timeline_view.rs:515-527`): shown when the session is running
/// and not blocked waiting on a user approval/form or an active compaction row.
pub fn show_typing_bubble(
    busy: bool,
    waiting_user_action: bool,
    live_compaction: bool,
) -> bool {
    busy && !waiting_user_action && !live_compaction
}

fn is_dismissed_question(status: &ToolStatus, payload: &ToolPayload) -> bool {
    if *status != ToolStatus::Error {
        return false;
    }
    payload
        .summary()
        .error()
        .is_some_and(|e| e.contains("dismissed this question"))
}

fn assistant_has_non_interrupted_error(a: &Assistant) -> bool {
    a.has_error()
        && a.retry().is_none()
        && !a
            .failure()
            .is_some_and(|f| super::interrupted(&f.kind))
}

fn has_later_assistant_in_turn(messages: &[Message], mi: usize) -> bool {
    for m in &messages[mi + 1..] {
        match m {
            Message::Assistant(_) => return true,
            Message::User { .. } | Message::Note { .. } => return false,
            Message::Notice(n) if n.is_idle() => return false,
            _ => {}
        }
    }
    false
}

fn last_run_step_has_error(before: &[Message]) -> bool {
    for m in before.iter().rev() {
        match m {
            Message::Assistant(a) => return assistant_has_non_interrupted_error(a),
            Message::User { .. } | Message::Note { .. } => return false,
            Message::Notice(n) if n.is_idle() => return false,
            _ => {}
        }
    }
    false
}

/// Projects `messages[range]` into visible bubble-mode items, using the full `messages` slice
/// to resolve streaming boundaries and run-level errors accurately across span boundaries.
pub fn project_messages_in(messages: &[Message], range: Range<usize>) -> Vec<BubbleItem> {
    let start = range.start.min(messages.len());
    let end = range.end.min(messages.len());
    let mut out = Vec::new();
    for mi in start..end {
        match &messages[mi] {
            Message::User { id, text } => {
                if !text.is_blank()
                    || !model::user_comments(id).is_empty()
                    || !model::user_files(id).is_empty()
                {
                    out.push(BubbleItem::User { message: mi });
                }
            }
            Message::Assistant(a) => {
                let mut text_ordinal = 0u32;
                for (pi, part) in a.parts.iter().enumerate() {
                    match part {
                        Part::Text { text } => {
                            let ord = text_ordinal;
                            text_ordinal += 1;
                            if !text.is_blank() && !is_text_part_streaming(messages, mi, pi) {
                                out.push(BubbleItem::AssistantText {
                                    message: mi,
                                    part: pi,
                                    text_ordinal: ord,
                                });
                            }
                        }
                        Part::Reasoning { .. } => {}
                        Part::Tool(tool) => {
                            if tool.name == "question"
                                && (tool.status == ToolStatus::Completed
                                    || is_dismissed_question(&tool.status, &tool.payload))
                            {
                                out.push(BubbleItem::Question {
                                    message: mi,
                                    part: pi,
                                });
                            }
                        }
                    }
                }
                if assistant_has_non_interrupted_error(a)
                    && !has_later_assistant_in_turn(messages, mi)
                {
                    if a.failure().is_some_and(is_usage_limit_error) {
                        out.push(BubbleItem::UsageLimit { message: mi });
                    } else {
                        out.push(BubbleItem::ReplyFailed { message: mi });
                    }
                }
            }
            Message::Notice(n) => match &n.kind {
                NoticeKind::Idle(Some(pair)) => {
                    let err = &pair.0;
                    if !super::interrupted(&err.kind) && !last_run_step_has_error(&messages[..mi]) {
                        if is_usage_limit_error(err) {
                            out.push(BubbleItem::UsageLimit { message: mi });
                        } else {
                            out.push(BubbleItem::ReplyFailed { message: mi });
                        }
                    }
                }
                NoticeKind::Text(body) if !body.trim().is_empty() => {
                    out.push(BubbleItem::SystemText { message: mi });
                }
                _ => {}
            },
            Message::Compaction(_) => {
                out.push(BubbleItem::Compaction { message: mi });
            }
            Message::Note { .. } => {}
        }
    }
    out
}

/// Projects an entire transcript's message slice into bubble-mode items.
pub fn project_messages(messages: &[Message]) -> Vec<BubbleItem> {
    project_messages_in(messages, 0..messages.len())
}

/// Projects `messages` together with unresolved `pending` user actions (permission approvals and
/// interactive forms/questions), preserving every item the user needs to see or act on.
pub fn project_bubbles(messages: &[Message], pending: &[Pending]) -> Vec<BubbleItem> {
    let mut items = project_messages(messages);
    for (index, item) in pending.iter().enumerate() {
        match item {
            Pending::Permission { .. } => items.push(BubbleItem::PendingApproval { index }),
            Pending::Form { .. } => items.push(BubbleItem::PendingForm { index }),
        }
    }
    items
}

#[cfg(test)]
mod tests {
    use opencode_kit::model::{
        Assistant, Compaction, CompactionStatus, Field, FieldKind, Message, Notice, NoticeKind,
        OptTimestamp, Part, Parts, Pending, ProseText, ReasoningText, StepError, ToolPayload,
        ToolStatus,
    };
    use serde_json::json;

    use super::{
        BubbleItem, is_text_part_streaming, is_usage_limit_error, project_bubbles,
        project_messages, show_typing_bubble,
    };
    use crate::turns::{self, Block};

    fn user(id: &str, text: &str) -> Message {
        Message::User {
            id: id.into(),
            text: ProseText::settled(text),
        }
    }

    fn text_part(s: &str) -> Part {
        Part::Text {
            text: ProseText::live(s.to_owned()),
        }
    }

    fn reasoning_part(s: &str) -> Part {
        Part::Reasoning {
            text: ReasoningText::settled(s),
            started: 1,
            completed: OptTimestamp::some(2),
        }
    }

    fn tool_part(id: &str, name: &str, status: ToolStatus) -> Part {
        Part::tool(id, name, status, Vec::new(), ToolPayload::default())
    }

    fn step(id: &str, parts: Vec<Part>, completed: Option<i64>) -> Assistant {
        Assistant {
            id: id.into(),
            completed: completed.map_or(OptTimestamp::NONE, OptTimestamp::some),
            parts: Parts::from_vec(parts),
            ..Assistant::default()
        }
    }

    #[test]
    fn streaming_incomplete_segment_hidden_until_finalized() {
        // Active step streaming text: trailing text part must stay hidden.
        let mut msgs = vec![
            user("u1", "Hello"),
            Message::Assistant(step("a1", vec![text_part("Still typing...")], None)),
        ];
        assert!(is_text_part_streaming(&msgs, 1, 0));
        assert_eq!(project_messages(&msgs), vec![BubbleItem::User { message: 0 }]);

        // Once a tool call starts after the text, the preceding text segment is complete and
        // appears as its own bubble while the tool stays hidden.
        if let Message::Assistant(a) = &mut msgs[1] {
            a.parts
                .push(tool_part("t1", "read", ToolStatus::Running));
        }
        assert!(!is_text_part_streaming(&msgs, 1, 0));
        assert_eq!(
            project_messages(&msgs),
            vec![
                BubbleItem::User { message: 0 },
                BubbleItem::AssistantText {
                    message: 1,
                    part: 0,
                    text_ordinal: 0,
                },
            ]
        );

        // A second text segment streaming after the tool stays hidden until `streamed` or
        // `completed` is set.
        if let Message::Assistant(a) = &mut msgs[1] {
            a.parts.push(text_part("Partial second segment"));
        }
        assert!(is_text_part_streaming(&msgs, 1, 2));
        assert_eq!(
            project_messages(&msgs),
            vec![
                BubbleItem::User { message: 0 },
                BubbleItem::AssistantText {
                    message: 1,
                    part: 0,
                    text_ordinal: 0,
                },
            ]
        );

        if let Message::Assistant(a) = &mut msgs[1] {
            a.streamed = OptTimestamp::some(100);
        }
        assert!(!is_text_part_streaming(&msgs, 1, 2));
        assert_eq!(
            project_messages(&msgs),
            vec![
                BubbleItem::User { message: 0 },
                BubbleItem::AssistantText {
                    message: 1,
                    part: 0,
                    text_ordinal: 0,
                },
                BubbleItem::AssistantText {
                    message: 1,
                    part: 2,
                    text_ordinal: 1,
                },
            ]
        );
    }

    #[test]
    fn hides_thinking_tools_and_single_tool_error() {
        let failed_tool = Part::tool(
            "call_fail",
            "bash",
            ToolStatus::Error,
            Vec::new(),
            ToolPayload::new(
                "bash",
                json!({ "command": "false" }),
                json!({ "opencode-kit.error": "exit code 1" }),
            ),
        );
        let msgs = vec![
            user("u1", "Check build"),
            Message::Assistant(step(
                "a1",
                vec![
                    reasoning_part("Let me inspect the workspace first."),
                    text_part("I will check the build now."),
                    tool_part("call_ok", "read", ToolStatus::Completed),
                    failed_tool,
                    text_part("   \n  "),
                    text_part("Checked and recovered."),
                ],
                Some(200),
            )),
            Message::Notice(Notice {
                id: "n_agent".into(),
                kind: NoticeKind::Agent {
                    agent: "build".into(),
                    previous: None,
                },
            }),
        ];

        assert_eq!(
            project_messages(&msgs),
            vec![
                BubbleItem::User { message: 0 },
                BubbleItem::AssistantText {
                    message: 1,
                    part: 1,
                    text_ordinal: 0,
                },
                BubbleItem::AssistantText {
                    message: 1,
                    part: 5,
                    text_ordinal: 2,
                },
            ]
        );
    }

    #[test]
    fn whole_turn_failure_shows_reply_failed_while_usage_limit_stays_distinct() {
        let mut failed_step = step("a_err", vec![reasoning_part("thinking")], Some(10));
        failed_step.set_error(Some("upstream 500 internal error".into()));
        failed_step.set_failure(Some(StepError {
            kind: "provider.server".into(),
            message: "upstream 500 internal error".into(),
            status: Some(500),
            ..StepError::default()
        }));

        let mut limit_step = step("a_lim", Vec::new(), Some(20));
        limit_step.set_error(Some("Daily limit reached".into()));
        limit_step.set_failure(Some(StepError {
            kind: "provider.go-limit".into(),
            message: "Daily limit reached".into(),
            ..StepError::default()
        }));

        let mut aborted_step = step("a_abort", Vec::new(), Some(30));
        aborted_step.set_error(Some("Interrupted".into()));
        aborted_step.set_failure(Some(StepError {
            kind: "aborted".into(),
            message: "Interrupted".into(),
            ..StepError::default()
        }));

        let idle_failed = Message::Notice(Notice {
            id: "idle_err".into(),
            kind: NoticeKind::Idle(Some(Box::new((
                StepError {
                    kind: "provider.no-route".into(),
                    message: "No provider configured".into(),
                    ..StepError::default()
                },
                40,
            )))),
        });

        let msgs = vec![
            user("u1", "First"),
            Message::Assistant(failed_step),
            user("u2", "Second"),
            Message::Assistant(limit_step),
            user("u3", "Third"),
            Message::Assistant(aborted_step),
            user("u4", "Fourth"),
            idle_failed,
        ];

        assert!(is_usage_limit_error(&StepError {
            kind: "rate_limit".into(),
            ..StepError::default()
        }));
        assert_eq!(
            project_messages(&msgs),
            vec![
                BubbleItem::User { message: 0 },
                BubbleItem::ReplyFailed { message: 1 },
                BubbleItem::User { message: 2 },
                BubbleItem::UsageLimit { message: 3 },
                BubbleItem::User { message: 4 },
                // Aborted turn does not emit ReplyFailed.
                BubbleItem::User { message: 6 },
                BubbleItem::ReplyFailed { message: 7 },
            ]
        );
    }

    #[test]
    fn approvals_questions_compaction_and_text_notices_remain_visible() {
        let answered_q = Part::tool(
            "q_done",
            "question",
            ToolStatus::Completed,
            Vec::new(),
            ToolPayload::new(
                "question",
                json!({ "questions": [{ "question": "Proceed?" }] }),
                json!({ "answers": [["Yes"]] }),
            ),
        );
        let dismissed_q = Part::tool(
            "q_dismissed",
            "question",
            ToolStatus::Error,
            Vec::new(),
            ToolPayload::new(
                "question",
                json!({}),
                json!({ "opencode-kit.error": "Error: The user dismissed this question" }),
            ),
        );
        let failed_q = Part::tool(
            "q_err",
            "question",
            ToolStatus::Error,
            Vec::new(),
            ToolPayload::new(
                "question",
                json!({}),
                json!({ "opencode-kit.error": "Error: transport timeout" }),
            ),
        );
        let msgs = vec![
            user("u1", "Deploy"),
            Message::Assistant(step("a1", vec![answered_q, dismissed_q, failed_q], Some(50))),
            Message::Compaction(Compaction {
                id: "cmp1".into(),
                status: CompactionStatus::Completed,
                ..Compaction::default()
            }),
            Message::Notice(Notice {
                id: "n_txt".into(),
                kind: NoticeKind::Text("Background update arrived".into()),
            }),
        ];
        let pending = vec![
            Pending::Permission {
                id: "perm1".into(),
                session: "s1".into(),
                action: "bash".into(),
                resources: vec!["rm -rf /tmp/demo".into()],
                message: "Run command?".into(),
                input: None,
                can_save: false,
                automation: None,
                required: false,
            },
            Pending::Form {
                id: "form1".into(),
                session: "s1".into(),
                directory: None,
                title: "Choose target".into(),
                fields: vec![Field {
                    key: "env".into(),
                    title: "Environment".into(),
                    description: String::new(),
                    kind: FieldKind::Text,
                    options: Vec::new(),
                    custom: true,
                    required: true,
                    min_items: None,
                    max_items: None,
                }],
                kind: Some("question".into()),
            },
        ];

        assert_eq!(
            project_bubbles(&msgs, &pending),
            vec![
                BubbleItem::User { message: 0 },
                BubbleItem::Question { message: 1, part: 0 },
                BubbleItem::Question { message: 1, part: 1 },
                BubbleItem::Compaction { message: 2 },
                BubbleItem::SystemText { message: 3 },
                BubbleItem::PendingApproval { index: 0 },
                BubbleItem::PendingForm { index: 1 },
            ]
        );
        assert!(show_typing_bubble(true, false, false));
        assert!(!show_typing_bubble(true, true, false));
        assert!(!show_typing_bubble(true, false, true));
        assert!(!show_typing_bubble(false, false, false));
    }

    #[test]
    fn switching_back_to_normal_mode_preserves_full_content() {
        let msgs = vec![
            user("u1", "Explain"),
            Message::Assistant(step(
                "a1",
                vec![
                    reasoning_part("Deep thought"),
                    tool_part("call_1", "read", ToolStatus::Completed),
                    text_part("Final answer"),
                ],
                Some(99),
            )),
        ];

        // Bubble mode projects only user prompt + final assistant text.
        let bubbles = project_messages(&msgs);
        assert_eq!(
            bubbles,
            vec![
                BubbleItem::User { message: 0 },
                BubbleItem::AssistantText {
                    message: 1,
                    part: 2,
                    text_ordinal: 0,
                },
            ]
        );

        // Underlying messages remain untouched: normal turn folding still receives thinking,
        // tool calls, and text.
        let Message::Assistant(a) = &msgs[1] else {
            unreachable!()
        };
        let blocks = turns::fold(&[a], false);
        assert!(
            blocks.iter().any(|b| !matches!(b, Block::Text { .. })),
            "normal mode should still project thinking/tool blocks"
        );
        assert!(
            blocks.iter().any(|b| matches!(b, Block::Text { .. })),
            "normal mode should still project text blocks"
        );
    }
}
