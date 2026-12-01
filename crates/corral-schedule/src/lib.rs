//! Automation timing: which UTC minutes a time trigger fires in.
//!
//! The engine's scheduler and the app's previews both read this crate, so a preview never needs
//! a second cron parser or an approximation of interval slots.

mod cron;
mod interval;

pub use cron::{CronSchedule, matches_minute};
pub use interval::{Interval, IntervalSchedule};

/// A validated time trigger.
#[derive(Debug, Clone)]
pub enum TimeTrigger {
    Cron(Box<CronSchedule>),
    Interval(IntervalSchedule),
}

impl TimeTrigger {
    /// The first scheduled Unix minute strictly after `unix_minute`.
    pub fn next_after(&self, unix_minute: i64) -> Option<i64> {
        match self {
            TimeTrigger::Cron(cron) => cron.next_after(unix_minute),
            TimeTrigger::Interval(interval) => interval.next_minute_after(unix_minute),
        }
    }

    /// Scheduled Unix minutes strictly after `after` and before `before`, at most `limit` of them.
    /// The flag says whether more remain in the window.
    pub fn slots(&self, after: i64, before: i64, limit: usize) -> (Vec<i64>, bool) {
        let mut slots = Vec::new();
        let mut at = after;
        while let Some(next) = self.next_after(at).filter(|next| *next < before) {
            if slots.len() == limit {
                return (slots, true);
            }
            slots.push(next);
            at = next;
        }
        (slots, false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slots_are_bounded_and_say_when_more_remain() -> anyhow::Result<()> {
        let every = TimeTrigger::Cron(Box::new(CronSchedule::parse("* * * * *")?));
        assert_eq!(every.slots(0, 4, 10), (vec![1, 2, 3], false));
        assert_eq!(every.slots(0, 100, 2), (vec![1, 2], true));
        let interval = Interval {
            every_hours: 48,
            anchor: "1970-01-02T00:00:00Z".into(),
        }
        .schedule()?;
        let slots = TimeTrigger::Interval(interval).slots(-1, 6 * 1440, 9);
        assert_eq!(slots, (vec![1440, 4320, 7200], false));
        Ok(())
    }
}
