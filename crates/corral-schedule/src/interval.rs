use anyhow::{Context, Result, ensure};
use jiff::Timestamp;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Interval {
    pub every_hours: u32,
    pub anchor: String,
}

impl Interval {
    pub fn schedule(&self) -> Result<IntervalSchedule> {
        ensure!(self.every_hours > 0, "every_hours must be positive");
        let format = "anchor must be a valid UTC timestamp in YYYY-MM-DDTHH:MM:00Z form";
        ensure!(
            self.anchor.len() == 20 && self.anchor.ends_with(":00Z"),
            "{format}"
        );
        let anchor: Timestamp = self.anchor.parse().context(format)?;
        // Reject alternate spellings and any normalization by the timestamp parser.
        ensure!(anchor.to_string() == self.anchor, "{format}");
        Ok(IntervalSchedule {
            anchor_minute: anchor.as_second().div_euclid(60),
            every_minutes: i64::from(self.every_hours) * 60,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IntervalSchedule {
    anchor_minute: i64,
    every_minutes: i64,
}

impl IntervalSchedule {
    /// The most recent slot at or before this minute, if the anchor has passed.
    pub fn slot_at_or_before(self, utc_minute: i64) -> Option<i64> {
        let elapsed = utc_minute.checked_sub(self.anchor_minute)?;
        (elapsed >= 0).then(|| utc_minute - elapsed % self.every_minutes)
    }

    /// First representable scheduled slot strictly after the supplied UTC minute.
    pub fn next_after(self, utc_minute: i64) -> Option<Timestamp> {
        Timestamp::from_second(self.next_minute_after(utc_minute)?.checked_mul(60)?).ok()
    }

    /// First scheduled Unix minute strictly after the supplied one.
    pub fn next_minute_after(self, utc_minute: i64) -> Option<i64> {
        let minute = if utc_minute < self.anchor_minute {
            self.anchor_minute
        } else {
            self.slot_at_or_before(utc_minute)?
                .checked_add(self.every_minutes)?
        };
        // A slot past the calendar jiff can represent never comes.
        Timestamp::from_second(minute.checked_mul(60)?)
            .is_ok()
            .then_some(minute)
    }
}
