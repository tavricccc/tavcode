//! Decides what the pet does from what the agents do.

use std::time::{Duration, Instant};

use super::scenes::{Act, Scene, Scenes};

/// How long nothing has to happen before the pet falls asleep.
pub(crate) const REST: Duration = Duration::from_secs(90);
pub(crate) const YAWN: Duration = Duration::from_secs(4);
/// Tools can follow each other faster than anyone can watch.
pub(crate) const SHORTEST: Duration = Duration::from_secs(4);
/// While idle, a pastime is every third of these.
pub(crate) const SPELL: Duration = Duration::from_secs(8);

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
    /// Classifies an OpenCode / agent tool name into a pet activity kind.
    pub fn from_tool_name(name: &str) -> Self {
        let lower = name.trim().to_ascii_lowercase();
        let tail = lower.rsplit(['.', ':', '/']).next().unwrap_or(lower.as_str());
        match tail {
            "read" | "grep" | "glob" | "search" | "list" | "ls" | "find" | "view" | "cat"
            | "rg" | "codesearch" => Self::Read,
            "edit" | "write" | "patch" | "apply_patch" | "multiedit" | "delete" | "remove"
            | "move" | "rename" | "notebookedit" => Self::Edit,
            "bash" | "shell" | "execute" | "exec" | "run" | "command" | "terminal" => Self::Run,
            "fetch" | "webfetch" | "web_fetch" | "websearch" | "web_search" | "browse"
            | "browser" | "navigate" | "open_url" => Self::Browse,
            "task" | "subagent" | "agent" | "delegate" | "delegate_task" | "batch" => {
                Self::Subagents
            }
            "think" | "thinking" | "reason" | "reasoning" | "plan" | "todowrite" | "todo" => {
                Self::Think
            }
            _ => Self::Other,
        }
    }

    pub(crate) fn act(self) -> Act {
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
    /// No server can be reached.
    Offline,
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
#[derive(Debug, Clone, Copy)]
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
pub(crate) fn season(month: u32, day: u32) -> Option<Act> {
    match (month, day) {
        (12, 31) | (1, 1..=3) => Some(Act::NewYear),
        (2, 14) => Some(Act::Valentine),
        (10, 25..=31) => Some(Act::Halloween),
        (12, 18..=26) => Some(Act::Christmas),
        _ => None,
    }
}

/// Local `(month, day)` from Unix epoch milliseconds.
pub(crate) fn local_month_day(now_ms: i64) -> (u32, u32) {
    let local = rune::LocalTime::at(now_ms);
    (local.month, local.day)
}

impl Mind {
    /// `turn` is any number, so that it does not begin the same way every time.
    pub fn new(now: Instant, turn: usize) -> Self {
        Self {
            subject: None,
            mood: Mood::Calm,
            activity: 0,
            stirred: now,
            reaction: None,
            playing: (Act::Idle, now),
            turn,
        }
    }

    pub fn mood(&self) -> Mood {
        self.mood
    }

    /// Read-only snapshot of the currently playing act and its elapsed time, for `view()`.
    pub fn current_shown(&self, now: Instant) -> Shown {
        Shown {
            act: self.playing.0,
            turn: self.turn,
            elapsed: now.saturating_duration_since(self.playing.1),
        }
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
                Mood::Calm if matches!(self.mood, Mood::Busy(_) | Mood::Waiting) => {
                    Some((Act::Done, 5))
                }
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
    fn rest(&self, now: Instant, date: (u32, u32)) -> Act {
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
        if matches!(
            self.playing.0,
            Act::Pastime | Act::NewYear | Act::Valentine | Act::Halloween | Act::Christmas
        ) {
            return self.playing.0;
        }
        season(date.0, date.1)
            .filter(|_| self.turn.is_multiple_of(2))
            .unwrap_or(Act::Pastime)
    }

    pub fn show(&mut self, body: Body, now: Instant, now_ms: i64) -> Shown {
        self.show_on(body, now, local_month_day(now_ms))
    }

    pub(crate) fn show_on(&mut self, body: Body, now: Instant, date: (u32, u32)) -> Shown {
        self.reaction = self.reaction.filter(|(_, until)| now < *until);
        let act = match (body, self.reaction, self.mood) {
            (Body::Held, ..) => Act::Held,
            (Body::Walking, ..) => Act::Walk,
            (_, Some((act, _)), _) => act,
            (.., Mood::Waiting) => Act::Ask,
            (.., Mood::Busy(job)) => {
                let (playing, since) = self.playing;
                let busy = [
                    Job::Think,
                    Job::Subagents,
                    Job::Read,
                    Job::Edit,
                    Job::Run,
                    Job::Browse,
                    Job::Reply,
                    Job::Other,
                ];
                let hold = now.duration_since(since) < SHORTEST
                    && busy.iter().any(|job| job.act() == playing);
                if hold { playing } else { job.act() }
            }
            (.., Mood::Offline) => Act::Offline,
            _ => self.rest(now, date),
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

    const READ: Mood = Mood::Busy(Job::Read);
    const ORDINARY_DAY: (u32, u32) = (6, 15);

    fn shown(mind: &mut Mind, now: Instant) -> Act {
        mind.show_on(Body::Still, now, ORDINARY_DAY).act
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
        assert_eq!(shown(&mut mind, start + Duration::from_secs(4)), Act::Idle);
    }

    #[test]
    fn reacts_to_failures_and_quota_exhaustion() {
        let start = Instant::now();
        let mut mind = Mind::new(start, 0);
        mind.watch(Some("a"), READ, 0, start);
        mind.watch(Some("a"), Mood::Failed, 0, start);
        assert_eq!(shown(&mut mind, start), Act::Fail);
        assert_eq!(shown(&mut mind, start + Duration::from_secs(7)), Act::Idle);

        mind.watch(Some("a"), READ, 0, start + Duration::from_secs(10));
        mind.watch(Some("a"), Mood::Tired, 0, start + Duration::from_secs(10));
        assert_eq!(shown(&mut mind, start + Duration::from_secs(10)), Act::Tired);
        assert_eq!(shown(&mut mind, start + Duration::from_secs(19)), Act::Idle);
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
        assert_eq!(
            shown(&mut mind, start + SPELL * 3 - Duration::from_millis(1)),
            pastime,
            "it keeps to one"
        );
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
        assert_eq!(mind.show_on(Body::Held, now, ORDINARY_DAY).act, Act::Held);
        assert_eq!(mind.show_on(Body::Walking, now, ORDINARY_DAY).act, Act::Walk);
    }

    #[test]
    fn greeting_overrides_idle_and_expires() {
        let now = Instant::now();
        let mut mind = Mind::new(now, 0);
        assert!(mind.is_resting());
        mind.greet(now);
        assert!(!mind.is_resting());
        assert_eq!(shown(&mut mind, now), Act::Greet);
        assert_eq!(shown(&mut mind, now + Duration::from_secs(5)), Act::Idle);
        assert!(mind.is_resting());
    }

    #[test]
    fn tool_names_map_to_expected_jobs() {
        assert_eq!(Job::from_tool_name("read"), Job::Read);
        assert_eq!(Job::from_tool_name("mcp.fs.grep"), Job::Read);
        assert_eq!(Job::from_tool_name("edit"), Job::Edit);
        assert_eq!(Job::from_tool_name("apply_patch"), Job::Edit);
        assert_eq!(Job::from_tool_name("bash"), Job::Run);
        assert_eq!(Job::from_tool_name("webfetch"), Job::Browse);
        assert_eq!(Job::from_tool_name("task"), Job::Subagents);
        assert_eq!(Job::from_tool_name("thinking"), Job::Think);
        assert_eq!(Job::from_tool_name("custom_tool"), Job::Other);
    }

    #[test]
    fn special_days() {
        assert_eq!(season(1, 2), Some(Act::NewYear));
        assert_eq!(season(12, 31), Some(Act::NewYear));
        assert_eq!(season(2, 14), Some(Act::Valentine));
        assert_eq!(season(10, 31), Some(Act::Halloween));
        assert_eq!(season(12, 25), Some(Act::Christmas));
        assert_eq!(season(6, 1), None);
    }

    #[test]
    fn pause_intervals_slow_down_when_calm() {
        let now = Instant::now();
        let mut mind = Mind::new(now, 0);
        assert_eq!(mind.show_on(Body::Still, now, ORDINARY_DAY).pause(), Duration::from_millis(125));
        assert_eq!(
            mind.show_on(Body::Still, now + REST + YAWN, ORDINARY_DAY).pause(),
            Duration::from_millis(200)
        );
        mind.watch(None, READ, 0, now);
        assert_eq!(mind.show_on(Body::Still, now, ORDINARY_DAY).pause(), Duration::from_millis(50));
    }
}
