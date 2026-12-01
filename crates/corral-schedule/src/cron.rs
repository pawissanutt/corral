use anyhow::{Context, Result, ensure};
use chrono::{DateTime, Utc};
use croner::Cron;

/// A validated five-field numeric UTC cron expression.
#[derive(Debug, Clone)]
pub struct CronSchedule {
    cron: Cron,
}

impl CronSchedule {
    /// Accept only the numeric five-field dialect the scheduler fires by.
    pub fn parse(expression: &str) -> Result<Self> {
        let fields: Vec<_> = expression.split_whitespace().collect();
        ensure!(fields.len() == 5, "expected five UTC cron fields");
        for field in &fields {
            ensure!(
                field
                    .bytes()
                    .all(|b| b.is_ascii_digit() || b"*,-/".contains(&b)),
                "expected numeric cron fields, lists, ranges or steps"
            );
        }
        let cron: Cron = fields
            .join(" ")
            .parse()
            .context("invalid cron expression")?;
        Ok(Self { cron })
    }

    /// Whether the scheduler fires in this Unix minute (UTC).
    pub fn matches_minute(&self, unix_minute: i64) -> Result<bool> {
        let utc = minute_time(unix_minute)?;
        self.cron
            .is_time_matching(&utc)
            .context("evaluate UTC cron")
    }

    /// The first matching Unix minute strictly after `unix_minute`, if the parser finds one.
    pub fn next_after(&self, unix_minute: i64) -> Option<i64> {
        let utc = minute_time(unix_minute).ok()?;
        let next = self.cron.find_next_occurrence(&utc, false).ok()?;
        let minute = next.timestamp().div_euclid(60);
        (minute > unix_minute).then_some(minute)
    }

    /// The parser's own words for the pattern.
    pub fn describe(&self) -> String {
        self.cron.describe()
    }
}

fn minute_time(unix_minute: i64) -> Result<DateTime<Utc>> {
    let seconds = unix_minute.checked_mul(60).context("UTC minute overflow")?;
    DateTime::from_timestamp(seconds, 0).context("UTC minute outside calendar")
}

/// Match a Unix minute in UTC, accepting only the numeric five-field dialect.
pub fn matches_minute(expression: &str, unix_minute: i64) -> Result<bool> {
    CronSchedule::parse(expression)?.matches_minute(unix_minute)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn automation_cron_matches_in_utc_with_either_day_field() -> Result<()> {
        // Unix epoch: a Thursday and the first of the month.
        assert!(matches_minute("0 0 1 * 1-3", 0)?);
        assert!(matches_minute("0 0 2 * 4", 0)?);
        assert!(!matches_minute("0 0 2 * 5", 0)?);
        for sunday in ["0", "7"] {
            assert!(matches_minute(
                &format!("*/15 0,12 * * {sunday}"),
                3 * 1440 + 15
            )?);
        }
        assert!(matches_minute("0 0 ? * *", 0).is_err());
        Ok(())
    }

    /// The preview's next minutes are exactly the minutes the scheduler would match.
    #[test]
    fn next_after_agrees_with_minute_matching() -> Result<()> {
        for expression in [
            "0 0 1 * 1-3",
            "*/15 0,12 * * 0",
            "30 23 * * 1-5",
            "0 9 29 2 *",
        ] {
            let cron = CronSchedule::parse(expression)?;
            let mut at = 0;
            for _ in 0..4 {
                let next = cron.next_after(at).context("a next minute")?;
                assert!(cron.matches_minute(next)?, "{expression} at {next}");
                // Only the leap-day rule skips years; check the gap exhaustively otherwise.
                if next - at < 20_000 {
                    for minute in at + 1..next {
                        assert!(
                            !cron.matches_minute(minute)?,
                            "{expression} skipped {minute}"
                        );
                    }
                }
                at = next;
            }
        }
        Ok(())
    }
}
