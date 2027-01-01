//! Decides what the pet does from what the agents do.

use super::scenes::{Act, Scene, Scenes};
use crate::protocol::{ThreadEvent, ThreadStatus};
use chrono::Datelike;
use serde_json::Value;
use std::time::{Duration, Instant};

/// How long nothing has to happen before the pet falls asleep.
const REST: Duration = Duration::from_secs(90);
const YAWN: Duration = Duration::from_secs(4);
/// Tools can follow each other faster than anyone can watch.
const SHORTEST: Duration = Duration::from_secs(4);
/// While idle, a pastime is every third of these.
const SPELL: Duration = Duration::from_secs(8);

/// What an agent is busy with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Job {
    Think,
    Subagents,
    Read,
    Edit,
    Run,
    Browse,
    Reply,
    Other,
}

impl Job {
    /// From the newest events of a conversation that is running.
    pub fn of(events: &[ThreadEvent]) -> Self {
        // Updates of a tool do not say what it does.
        let telling = events.iter().rev().take(40).find_map(|event| match event.kind.as_str() {
            "thinking_delta" => Some(Self::Think),
            "assistant_delta" => Some(Self::Reply),
            "tool_call" => Some(match event.payload.get("kind").and_then(Value::as_str) {
                Some("read" | "search") => Self::Read,
                Some("edit" | "delete" | "move") => Self::Edit,
                Some("execute") => Self::Run,
                Some("fetch") => Self::Browse,
                Some("think") => Self::Think,
                _ => Self::Other,
            }),
            "user_message" => Some(Self::Other),
            _ => None,
        });
        telling.unwrap_or(Self::Other)
    }

    fn act(self) -> Act {
        match self {
            Self::Think => Act::Think,
            Self::Subagents => Act::Subagents,
            Self::Read => Act::Read,
            Self::Edit => Act::Edit,
            Self::Run => Act::Run,
            Self::Browse => Act::Browse,
            Self::Reply => Act::Reply,
            Self::Other => Act::Work,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Mood {
    #[default]
    Calm,
    Busy(Job),
    /// The user has to answer something.
    Waiting,
    Failed,
    /// The quota is used up.
    Tired,
    /// Ended by the user, which is nothing to celebrate.
    Stopped,
    /// No device can be reached.
    Offline,
}

impl Mood {
    pub fn of(status: ThreadStatus, events: &[ThreadEvent]) -> Self {
        match status {
            ThreadStatus::Running => Self::Busy(Job::of(events)),
            ThreadStatus::WaitingSubagent => Self::Busy(Job::Subagents),
            ThreadStatus::NeedsApproval => Self::Waiting,
            ThreadStatus::Error => {
                let error = events.iter().rev().find(|event| event.kind == "error");
                let reason = error.and_then(|event| event.payload.get("reason")).and_then(Value::as_str);
                if matches!(reason, Some("rate_limit" | "limit_reached")) { Self::Tired } else { Self::Failed }
            }
            ThreadStatus::Stopped => Self::Stopped,
            ThreadStatus::Idle => Self::Calm,
        }
    }
}

/// What the pet is doing besides following the agents.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Body {
    Still,
    Walking,
    Held,
}

pub struct Mind {
    /// The conversation it watches.
    subject: Option<String>,
    mood: Mood,
    /// Changes whenever the user does something, such as typing.
    activity: usize,
    stirred: Instant,
    /// What it does for a moment, and until when.
    reaction: Option<(Act, Instant)>,
    playing: (Act, Instant),
    /// Counts what it has done, so that the next time begins with another scene.
    turn: usize,
}

/// What to show now.
pub struct Shown {
    pub act: Act,
    turn: usize,
    pub elapsed: Duration,
}

impl Shown {
    pub fn scene(&self) -> &'static Scene {
        Scenes::get().of(self.act, self.turn, self.elapsed)
    }

    /// Until the next picture. Calm scenes need fewer, which saves power.
    pub fn pause(&self) -> Duration {
        Duration::from_millis(match self.act {
            Act::Sleep => 200,
            Act::Idle | Act::Offline => 125,
            _ => 50,
        })
    }
}

/// A special day.
fn season(month: u32, day: u32) -> Option<Act> {
    match (month, day) {
        (12, 31) | (1, 1..=3) => Some(Act::NewYear),
        (2, 14) => Some(Act::Valentine),
        (10, 25..=31) => Some(Act::Halloween),
        (12, 18..=26) => Some(Act::Christmas),
        _ => None,
    }
}

impl Mind {
    /// `turn` is any number, so that it does not begin the same way every time.
    pub fn new(now: Instant, turn: usize) -> Self {
        Self { subject: None, mood: Mood::Calm, activity: 0, stirred: now, reaction: None, playing: (Act::Idle, now), turn }
    }

    pub fn mood(&self) -> Mood {
        self.mood
    }

    /// Whether nothing would be missed if nobody saw it.
    pub fn is_resting(&self) -> bool {
        self.reaction.is_none() && matches!(self.mood, Mood::Calm | Mood::Offline)
    }

    pub fn watch(&mut self, subject: Option<&str>, mood: Mood, activity: usize, now: Instant) {
        if self.subject.as_deref() != subject {
            self.subject = subject.map(str::to_owned);
            // How another conversation ended is old news.
            self.reaction = None;
        } else if self.mood != mood {
            let moment = match mood {
                Mood::Calm if matches!(self.mood, Mood::Busy(_) | Mood::Waiting) => Some((Act::Done, 5)),
                Mood::Failed => Some((Act::Fail, 6)),
                Mood::Tired => Some((Act::Tired, 8)),
                Mood::Stopped => Some((Act::Stopped, 3)),
                _ => None,
            };
            self.reaction = moment.map(|(act, seconds)| (act, now + Duration::from_secs(seconds)));
        } else if self.activity == activity {
            return;
        }
        (self.mood, self.activity, self.stirred) = (mood, activity, now);
    }

    /// The user tapped it.
    pub fn greet(&mut self, now: Instant) {
        self.stirred = now;
        self.reaction = Some((Act::Greet, now + Duration::from_secs(4)));
        // Another tap shows something else, even during the last one.
        self.play(Act::Greet, now);
    }

    /// The user moved it.
    pub fn stir(&mut self, now: Instant) {
        self.stirred = now;
    }

    fn play(&mut self, act: Act, now: Instant) {
        self.playing = (act, now);
        self.turn = self.turn.wrapping_add(1);
    }

    /// What it does while nobody needs it.
    fn rest(&self, now: Instant) -> Act {
        let quiet = now.duration_since(self.stirred);
        if quiet >= REST + YAWN {
            return Act::Sleep;
        }
        if quiet >= REST {
            return Act::Yawn;
        }
        if (quiet.as_secs() / SPELL.as_secs()) % 3 != 2 {
            return Act::Idle;
        }
        if matches!(self.playing.0, Act::Pastime | Act::NewYear | Act::Valentine | Act::Halloween | Act::Christmas) {
            return self.playing.0;
        }
        let today = chrono::Local::now();
        season(today.month(), today.day()).filter(|_| self.turn.is_multiple_of(2)).unwrap_or(Act::Pastime)
    }

    pub fn show(&mut self, body: Body, now: Instant) -> Shown {
        self.reaction = self.reaction.filter(|(_, until)| now < *until);
        let act = match (body, self.reaction, self.mood) {
            (Body::Held, ..) => Act::Held,
            (Body::Walking, ..) => Act::Walk,
            (_, Some((act, _)), _) => act,
            (.., Mood::Waiting) => Act::Ask,
            (.., Mood::Busy(job)) => {
                let (playing, since) = self.playing;
                let busy = [Job::Think, Job::Subagents, Job::Read, Job::Edit, Job::Run, Job::Browse, Job::Reply, Job::Other];
                let hold = now.duration_since(since) < SHORTEST && busy.iter().any(|job| job.act() == playing);
                if hold { playing } else { job.act() }
            }
            (.., Mood::Offline) => Act::Offline,
            _ => self.rest(now),
        };
        if self.playing.0 != act {
            self.play(act, now);
        }
        Shown { act, turn: self.turn, elapsed: now.duration_since(self.playing.1) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const READ: Mood = Mood::Busy(Job::Read);

    fn shown(mind: &mut Mind, now: Instant) -> Act {
        mind.show(Body::Still, now).act
    }

    fn event(kind: &str, payload: Value) -> ThreadEvent {
        serde_json::from_value(json!({ "threadId": "a", "id": kind, "kind": kind, "payload": payload })).unwrap()
    }

    #[test]
    fn follows_a_conversation_and_celebrates_its_end() {
        let start = Instant::now();
        let mut mind = Mind::new(start, 0);
        mind.watch(Some("a"), READ, 0, start);
        assert_eq!(shown(&mut mind, start), Act::Read);
        mind.watch(Some("a"), Mood::Waiting, 0, start);
        assert_eq!(shown(&mut mind, start), Act::Ask);
        mind.watch(Some("a"), Mood::Calm, 0, start);
        assert_eq!(shown(&mut mind, start), Act::Done);
        assert_eq!(shown(&mut mind, start + Duration::from_secs(6)), Act::Idle);
    }

    #[test]
    fn does_not_react_to_old_news_and_never_celebrates_a_stop() {
        let start = Instant::now();
        let mut mind = Mind::new(start, 0);
        mind.watch(Some("a"), READ, 0, start);
        mind.watch(Some("b"), Mood::Failed, 0, start);
        assert_eq!(shown(&mut mind, start), Act::Idle);
        mind.watch(Some("b"), READ, 0, start);
        mind.watch(Some("b"), Mood::Stopped, 0, start);
        assert_eq!(shown(&mut mind, start), Act::Stopped);
    }

    #[test]
    fn quick_tools_do_not_make_it_flicker() {
        let start = Instant::now();
        let mut mind = Mind::new(start, 0);
        mind.watch(None, READ, 0, start);
        assert_eq!(shown(&mut mind, start), Act::Read);
        mind.watch(None, Mood::Busy(Job::Edit), 0, start);
        assert_eq!(shown(&mut mind, start + SHORTEST / 2), Act::Read);
        assert_eq!(shown(&mut mind, start + SHORTEST), Act::Edit);
    }

    #[test]
    fn plays_falls_asleep_and_wakes_when_the_user_types() {
        let start = Instant::now();
        let mut mind = Mind::new(start, 0);
        mind.watch(None, Mood::Calm, 0, start);
        assert_eq!(shown(&mut mind, start), Act::Idle);
        let pastime = shown(&mut mind, start + SPELL * 2);
        assert_ne!(pastime, Act::Idle);
        assert_eq!(shown(&mut mind, start + SPELL * 3 - Duration::from_millis(1)), pastime, "it keeps to one");
        assert_eq!(shown(&mut mind, start + SPELL * 3), Act::Idle);
        assert_eq!(shown(&mut mind, start + REST), Act::Yawn);
        let later = start + REST + YAWN;
        assert_eq!(shown(&mut mind, later), Act::Sleep);
        mind.watch(None, Mood::Calm, 1, later);
        assert_eq!(shown(&mut mind, later), Act::Idle);
    }

    #[test]
    fn being_carried_comes_before_everything() {
        let now = Instant::now();
        let mut mind = Mind::new(now, 0);
        mind.watch(None, Mood::Waiting, 0, now);
        assert_eq!(mind.show(Body::Held, now).act, Act::Held);
        assert_eq!(mind.show(Body::Walking, now).act, Act::Walk);
    }

    #[test]
    fn the_newest_telling_event_says_what_an_agent_does() {
        let mut events = vec![event("thinking_delta", json!({})), event("tool_call", json!({ "kind": "execute" }))];
        events.push(event("tool_update", json!({})));
        assert_eq!(Mood::of(ThreadStatus::Running, &events), Mood::Busy(Job::Run));
        events.push(event("assistant_delta", json!({})));
        assert_eq!(Job::of(&events), Job::Reply);
        assert_eq!(Job::of(&[]), Job::Other);
        let limit = [event("error", json!({ "reason": "rate_limit" }))];
        assert_eq!(Mood::of(ThreadStatus::Error, &limit), Mood::Tired);
        assert_eq!(Mood::of(ThreadStatus::Error, &[]), Mood::Failed);
    }

    #[test]
    fn special_days() {
        assert_eq!(season(1, 2), Some(Act::NewYear));
        assert_eq!(season(12, 25), Some(Act::Christmas));
        assert_eq!(season(6, 1), None);
    }
}
