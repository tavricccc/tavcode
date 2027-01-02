//! Span projection for chat bubble mode, driven by the pure rules in [`super::bubbles`].

use std::ops::Range;

use opencode_kit::model::{self, Message, Part, Transcript};

use super::bubbles::{BubbleItem, project_messages_in};
use super::span::{
    Inputs, MsgIx, Open, ProjectHost, SpanBuilder, SpanOut, assistant_step_live, run_key, seal,
};
use super::{
    RowContent, RowSpec, TurnMeta, TurnRow, TurnRowKind, TurnTailDetail, attachments,
    prompt_images_in, prompts_join, rhythm,
};
use crate::compaction::Run;
use crate::turns::{self, Block};

fn user_message_has_words(m: &Message) -> bool {
    matches!(m, Message::User { text, .. } if !text.is_blank())
}

#[inline(never)]
pub(super) fn project_bubbles_span(
    host: &ProjectHost<'_>,
    t: &Transcript,
    inp: &Inputs<'_>,
    range: Range<usize>,
    last: bool,
) -> SpanOut {
    let base = range.start > 0;
    let older = inp.older() || base;
    let mut out = SpanBuilder::new_with_bubbles(inp.timeline_tiles(), older, true);
    let shown = inp.shown();
    let fork_at = inp.fork_at();
    let messages = &t.messages[..shown];
    let tiles = inp.timeline_tiles();
    let mut open = Open {
        turn: messages
            .get(range.start)
            .map_or_else(Box::<str>::default, |m| Box::from(m.id())),
        first: 0,
        reply: None,
        last_step: None,
        aborted: false,
        reply_emitted: false,
        can_reply: matches!(
            messages.get(range.start),
            Some(Message::User { .. } | Message::Assistant(_))
        ),
    };
    let mut prev_user_text = false;
    let mut mi = range.start;
    while mi < range.end {
        if fork_at == Some(mi) {
            seal(host.sources_enabled, t, &mut out, &open, inp.hint_footer);
            out.push(RowSpec {
                key: super::fork_origin::ROW_KEY.to_owned(),
                content: RowContent::ForkOrigin(Run::default()),
                streaming: false,
            });
            open = Open {
                turn: Box::from(messages[mi].id()),
                first: u32::try_from(out.len()).unwrap_or(u32::MAX),
                reply: None,
                last_step: None,
                aborted: false,
                reply_emitted: false,
                can_reply: matches!(messages[mi], Message::User { .. } | Message::Assistant(_)),
            };
            prev_user_text = false;
        }
        match &messages[mi] {
            Message::User { id, text } => {
                let joining_prev = prev_user_text && !text.is_blank() && !attachments::any(id);
                if !joining_prev {
                    seal(host.sources_enabled, t, &mut out, &open, inp.hint_footer);
                    open = Open {
                        turn: Box::from(id.as_str()),
                        first: u32::try_from(out.len()).unwrap_or(u32::MAX),
                        reply: None,
                        last_step: None,
                        aborted: false,
                        reply_emitted: false,
                        can_reply: true,
                    };
                } else {
                    open.turn = Box::from(id.as_str());
                }
                let next_user_joins = !text.is_blank()
                    && fork_at != Some(mi + 1)
                    && messages.get(mi + 1).is_some_and(|next| {
                        matches!(next, Message::User { id: nid, text: nt } if !nt.is_blank() && !attachments::any(nid))
                    });
                let next_pending_joins = !text.is_blank()
                    && mi + 1 == shown
                    && !inp.runs_off()
                    && fork_at != Some(shown)
                    && inp
                        .pending
                        .first()
                        .is_some_and(|p| prompts_join("x", p));
                let has_prior = out.has_prior();
                let top = prompt_images_in(&mut out.pending, id, older || has_prior, joining_prev);
                if !text.is_blank() || !model::user_comments(id).is_empty() {
                    out.push(RowSpec {
                        key: ["u-", id.as_str()].concat(),
                        content: RowContent::User {
                            message: mi,
                            above: joining_prev,
                            below: next_user_joins || next_pending_joins,
                            top,
                        },
                        streaming: false,
                    });
                }
                prev_user_text = !text.is_blank();
            }
            Message::Assistant(a) => {
                prev_user_text = false;
                open.can_reply = true;
                open.last_step = MsgIx::new(mi);
                open.aborted = a.failure().is_some_and(|f| super::interrupted(&f.kind));
                for item in project_messages_in(messages, mi..mi + 1) {
                    match item {
                        BubbleItem::AssistantText {
                            message,
                            part,
                            text_ordinal,
                        } => {
                            open.reply = MsgIx::new(message);
                            let reply_head = open.can_reply && !open.reply_emitted;
                            open.reply_emitted |= reply_head;
                            out.push(RowSpec {
                                key: format!("t-{}-{text_ordinal}", a.id),
                                content: RowContent::TurnText {
                                    message,
                                    part,
                                    live: false,
                                    reply_head,
                                    pt: 0.0,
                                },
                                streaming: false,
                            });
                        }
                        BubbleItem::Question { message, part } => {
                            if let Some(Part::Tool(tool)) = a.parts.get(part) {
                                let reply_head = open.can_reply && !open.reply_emitted;
                                open.reply_emitted |= reply_head;
                                let loc = turns::Loc {
                                    entry: 0,
                                    part: part as u32,
                                    kind: turns::LocKind::Direct,
                                };
                                let block = Block::Question {
                                    id: &tool.id,
                                    status: &tool.status,
                                    payload: &tool.payload,
                                    at: loc,
                                };
                                out.push_turn(TurnMeta {
                                    start: message,
                                    end: message + 1,
                                    live: false,
                                });
                                out.push(RowSpec {
                                    key: ["q-", tool.id.as_ref()].concat(),
                                    content: RowContent::Turn {
                                        start: message,
                                        end: message + 1,
                                        pt: 0.0,
                                        detail: Box::new(TurnRow {
                                            block: 0,
                                            edges: rhythm::block_edges(&block, tiles),
                                            kind: TurnRowKind::Question { loc },
                                            live: false,
                                            shimmers: false,
                                            has_mcp_app: false,
                                            reply_head,
                                        }),
                                    },
                                    streaming: false,
                                });
                            }
                        }
                        BubbleItem::ReplyFailed { message }
                        | BubbleItem::UsageLimit { message } => {
                            let reply_head = open.can_reply && !open.reply_emitted;
                            open.reply_emitted |= reply_head;
                            out.push(RowSpec {
                                key: ["e-", a.id.as_str()].concat(),
                                content: RowContent::Error {
                                    message,
                                    pt: 24.0,
                                    reply_head,
                                },
                                streaming: false,
                            });
                        }
                        _ => {}
                    }
                }
            }
            Message::Notice(n) => {
                for item in project_messages_in(messages, mi..mi + 1) {
                    match item {
                        BubbleItem::ReplyFailed { message }
                        | BubbleItem::UsageLimit { message } => {
                            prev_user_text = false;
                            let reply_head = open.can_reply && !open.reply_emitted;
                            open.reply_emitted |= reply_head;
                            out.push(RowSpec {
                                key: ["e-", n.id.as_str()].concat(),
                                content: RowContent::Error {
                                    message,
                                    pt: 24.0,
                                    reply_head,
                                },
                                streaming: false,
                            });
                        }
                        BubbleItem::SystemText { message } => {
                            prev_user_text = false;
                            let pt = if crate::turn_errors::is_divider(n) {
                                0.0
                            } else {
                                rhythm::NOTICE_PT
                            };
                            out.push(RowSpec {
                                key: ["n-", n.id.as_str()].concat(),
                                content: RowContent::Notice {
                                    message: message as u32,
                                    alongside: None,
                                    from: None,
                                    run: Run::default(),
                                    pt,
                                },
                                streaming: false,
                            });
                        }
                        _ => {}
                    }
                }
            }
            Message::Compaction(c) => {
                prev_user_text = false;
                for piece in crate::compaction::pieces(c) {
                    out.push(RowSpec {
                        key: piece.key(&c.id),
                        content: RowContent::Compaction {
                            message: mi as u32,
                            piece,
                            run: Run::default(),
                        },
                        streaming: false,
                    });
                }
            }
            Message::Note { .. } => {
                prev_user_text = false;
            }
        }
        mi += 1;
    }

    if !last {
        seal(host.sources_enabled, t, &mut out, &open, inp.hint_footer);
        return out.finish(t);
    }

    match inp.actions {
        Some(last_ix) => {
            let last_i = last_ix.get();
            let has_pending_work = !inp.pending.is_empty()
                || inp.queued.is_some()
                || inp.executing()
                || host.has_host_waiting;
            let assistant_settled = !has_pending_work
                && matches!(&messages[last_i], Message::Assistant(a) if {
                    let idle_after = messages[last_i + 1..].iter().any(|m| matches!(m, Message::Notice(n) if n.is_idle()));
                    idle_after || !assistant_step_live(a, inp.executing())
                });
            let tail_busy = inp.busy() && inp.revert.is_none() && !assistant_settled;
            let at = out.tail_at(
                t,
                open.first as usize,
                open.reply.is_none() && open.last_step.is_none(),
                tail_busy,
            );
            let tail = out.tail_extra(t, at);
            let interrupted =
                !tail_busy && (inp.stopped() || crate::run_state::aborted(&t.messages[last_i]));
            let prompt_lead =
                if open.reply.is_some() || rhythm::last_prompt_key(&out.pending[..at]).is_none() {
                    rhythm::PromptLead::None
                } else if tail_busy || interrupted {
                    rhythm::PromptLead::Present
                } else {
                    rhythm::PromptLead::Retiring
                };
            out.pending.insert(
                at,
                RowSpec {
                    key: ["tail-", &open.turn].concat(),
                    content: RowContent::TurnTail {
                        reply: open.reply.map(MsgIx::get_u32),
                        anchor: last_ix.get_u32(),
                        detail: Box::new(TurnTailDetail {
                            run: run_key(t, shown, &open.turn, fork_at).into_boxed_str(),
                            tail: if prompt_lead == rhythm::PromptLead::None {
                                tail
                            } else {
                                tail - rhythm::PROMPT_LEAD
                            },
                            prompt_lead,
                            busy: tail_busy,
                        }),
                    },
                    streaming: false,
                },
            );
        }
        None => {
            seal(host.sources_enabled, t, &mut out, &open, inp.hint_footer);
        }
    }

    if fork_at == Some(shown) {
        out.push(RowSpec {
            key: super::fork_origin::ROW_KEY.to_owned(),
            content: RowContent::ForkOrigin(Run::default()),
            streaming: false,
        });
    }
    if let Some(id) = inp.queued {
        out.push(RowSpec {
            key: ["cmpq-", id].concat(),
            content: RowContent::CompactionQueued(Run::default()),
            streaming: false,
        });
    }
    let mut prev_has_text = messages
        .last()
        .is_some_and(|m| user_message_has_words(m) && !inp.runs_off() && fork_at != Some(shown));
    let pending = &inp.pending;
    for (k, item) in pending.iter().enumerate() {
        let above = prev_has_text && prompts_join("x", item);
        let below = pending
            .get(k + 1)
            .is_some_and(|n| prompts_join(&item.text, n));
        let has_prior = out.has_prior();
        let top = prompt_images_in(&mut out.pending, &item.id, older || has_prior, above);
        if !item.text.trim().is_empty()
            || !model::user_comments(&item.id).is_empty()
            || !attachments::any(&item.id)
        {
            out.push(RowSpec {
                key: ["u-", item.id.as_str()].concat(),
                content: RowContent::Pending {
                    id: item.id.clone(),
                    above,
                    below,
                    top,
                },
                streaming: false,
            });
        }
        prev_has_text = !item.text.trim().is_empty();
    }
    if !pending.is_empty() {
        out.push(RowSpec {
            key: ["pending-footer-", t.session.as_str()].concat(),
            content: RowContent::PendingFooter,
            streaming: false,
        });
    }
    out.finish(t)
}
