//! Decides what the pet does from what the agents do.

use super::sprites::{Clip, Sprites};
use crate::protocol::ThreadStatus;
use std::time::{Duration, Instant};

/// How long nothing has to happen before the pet falls asleep.
const REST: Duration = Duration::from_secs(90);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Mood {
    #[default]
    Calm,
    Working,
    Thinking,
    /// The user has to answer something.
    Waiting,
    Failed,
    /// Ended by the user, which is nothing to celebrate.
    Stopped,
}

impl Mood {
    /// `thinking` tells whether the newest thing an agent did was to think.
    pub fn of(status: ThreadStatus, thinking: bool) -> Self {
        match status {
            ThreadStatus::Running if thinking => Self::Thinking,
            ThreadStatus::Running => Self::Working,
            ThreadStatus::WaitingSubagent => Self::Thinking,
            ThreadStatus::NeedsApproval => Self::Waiting,
            ThreadStatus::Error => Self::Failed,
            ThreadStatus::Stopped => Self::Stopped,
            ThreadStatus::Idle => Self::Calm,
        }
    }

    fn busy(self) -> bool {
        matches!(self, Self::Working | Self::Thinking | Self::Waiting)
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
    reaction: Option<(Clip, Instant)>,
    playing: (Clip, Instant),
}

impl Mind {
    pub fn new(now: Instant) -> Self {
        Self { subject: None, mood: Mood::Calm, activity: 0, stirred: now, reaction: None, playing: (Clip::Idle, now) }
    }

    pub fn mood(&self) -> Mood {
        self.mood
    }

    pub fn watch(&mut self, subject: Option<&str>, mood: Mood, activity: usize, now: Instant) {
        if self.subject.as_deref() != subject {
            self.subject = subject.map(str::to_owned);
            // How another conversation ended is old news.
            self.reaction = None;
        } else if self.mood != mood {
            self.reaction = match mood {
                Mood::Calm if self.mood.busy() => Some((Clip::Happy, now)),
                Mood::Failed => Some((Clip::Error, now)),
                _ => None,
            };
        } else if self.activity == activity {
            return;
        }
        (self.mood, self.activity, self.stirred) = (mood, activity, now);
    }

    /// The user tapped it.
    pub fn greet(&mut self, now: Instant) {
        self.stirred = now;
        self.reaction = Some((Clip::Happy, now));
    }

    /// The user moved it.
    pub fn stir(&mut self, now: Instant) {
        self.stirred = now;
    }

    /// The clip to show, and for how long it has been playing.
    pub fn clip(&mut self, body: Body, now: Instant) -> (Clip, Duration) {
        let sprites = Sprites::get();
        self.reaction = self.reaction.filter(|(clip, since)| {
            let times = if *clip == Clip::Error { 3 } else { 1 };
            now.duration_since(*since) < sprites.length(*clip) * times
        });
        let quiet = now.duration_since(self.stirred);
        let clip = match (body, self.reaction, self.mood) {
            (Body::Held, ..) => Clip::Held,
            (Body::Walking, ..) => Clip::Walk,
            (_, Some((clip, _)), _) => clip,
            (.., Mood::Waiting) => Clip::Alert,
            (.., Mood::Working) => Clip::Work,
            (.., Mood::Thinking) => Clip::Think,
            _ if quiet < REST => Clip::Idle,
            _ if quiet < REST + sprites.length(Clip::Sleep) => Clip::Sleep,
            _ => Clip::Doze,
        };
        if clip == Clip::Sleep {
            // Ends exactly where dozing begins.
            self.playing = (clip, self.stirred + REST);
        } else if self.playing.0 != clip {
            self.playing = (clip, now);
        }
        (clip, now.duration_since(self.playing.1))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shown(mind: &mut Mind, now: Instant) -> Clip {
        mind.clip(Body::Still, now).0
    }

    #[test]
    fn follows_a_conversation_and_celebrates_its_end() {
        let start = Instant::now();
        let mut mind = Mind::new(start);
        mind.watch(Some("a"), Mood::Working, 0, start);
        assert_eq!(shown(&mut mind, start), Clip::Work);
        mind.watch(Some("a"), Mood::Waiting, 0, start);
        assert_eq!(shown(&mut mind, start), Clip::Alert);
        mind.watch(Some("a"), Mood::Calm, 0, start);
        assert_eq!(shown(&mut mind, start), Clip::Happy);
        assert_eq!(shown(&mut mind, start + Duration::from_secs(5)), Clip::Idle);
    }

    #[test]
    fn does_not_react_to_old_news_or_to_being_stopped() {
        let start = Instant::now();
        let mut mind = Mind::new(start);
        mind.watch(Some("a"), Mood::Working, 0, start);
        mind.watch(Some("b"), Mood::Failed, 0, start);
        assert_eq!(shown(&mut mind, start), Clip::Idle);
        mind.watch(Some("b"), Mood::Working, 0, start);
        mind.watch(Some("b"), Mood::Stopped, 0, start);
        assert_eq!(shown(&mut mind, start), Clip::Idle);
    }

    #[test]
    fn falls_asleep_and_wakes_when_the_user_types() {
        let start = Instant::now();
        let mut mind = Mind::new(start);
        mind.watch(None, Mood::Calm, 0, start);
        assert_eq!(shown(&mut mind, start + REST / 2), Clip::Idle);
        let (clip, elapsed) = mind.clip(Body::Still, start + REST + Duration::from_millis(100));
        assert_eq!((clip, elapsed), (Clip::Sleep, Duration::from_millis(100)));
        let later = start + REST * 2;
        assert_eq!(shown(&mut mind, later), Clip::Doze);
        mind.watch(None, Mood::Calm, 1, later);
        assert_eq!(shown(&mut mind, later), Clip::Idle);
    }

    #[test]
    fn being_carried_comes_before_everything() {
        let now = Instant::now();
        let mut mind = Mind::new(now);
        mind.watch(None, Mood::Waiting, 0, now);
        assert_eq!(mind.clip(Body::Held, now).0, Clip::Held);
        assert_eq!(mind.clip(Body::Walking, now).0, Clip::Walk);
    }
}
