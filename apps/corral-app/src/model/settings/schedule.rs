//! What the automation rules will do and when: the saved time rules' predicted slots, by day in
//! one time zone, and an unsaved draft's next slots. Every slot comes from `corral_schedule`, the
//! same code the scheduler fires by; this module only groups and words them. A slot is a
//! prediction, never a record that an agent ran.
use corral_protocol::rows::AutomationHealth;
use corral_schedule::{CronSchedule, Interval, TimeTrigger};
use jiff::civil::Date;
use jiff::tz::TimeZone;
use jiff::{Timestamp, ToSpan, Zoned};
use toml_edit::{DocumentMut, Item};

use super::automation::{self, path};
use super::document::{self, Path};

/// More than this many slots of one rule in one day fold into one entry.
pub const DENSE_AT: usize = 4;
/// Slots read per rule per day; a denser rule says it has at least this many.
pub const DAY_LIMIT: usize = 288;
/// Entries a day column of the week draws before it counts the rest.
pub const DAY_SHOWN: usize = 6;
/// How many next slots a rule's details and a draft preview list.
pub const NEXT: usize = 3;
pub const PREDICTION: &str = "Scheduled slots are predictions from the saved rules, not run history: a slot does not mean an agent ran or finished.";
pub const OBSERVED: &str = "Observed outcomes come from the host. \"sent\" means the host accepted the input, not that the work completed.";
pub const NEVER: &str = "No upcoming slot: the scheduler finds no time this trigger matches.";
pub const NOTHING: &str = "No time rule is scheduled in this week.";

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Zone {
    /// The device's own time zone.
    #[default]
    Local,
    Utc,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Layout {
    Week,
    Agenda,
}

/// One slot the owner selected: the rule and its Unix minute (UTC), so a zone change keeps it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pick {
    pub rule: String,
    pub minute: i64,
}

/// What the owner chose on this device, held in memory only.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct State {
    /// Weeks from the current one.
    pub week: i64,
    pub zone: Zone,
    /// None takes the form's default: the agenda when narrow, else the week.
    pub layout: Option<Layout>,
    pub picked: Option<Pick>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    Earlier,
    Later,
    Today,
    Zone(Zone),
    Layout(Layout),
    Pick(Pick),
    Close,
}

impl State {
    pub fn act(&mut self, action: Action) {
        match action {
            // A slot belongs to the week it was picked in.
            Action::Earlier => (self.week, self.picked) = (self.week - 1, None),
            Action::Later => (self.week, self.picked) = (self.week + 1, None),
            Action::Today => (self.week, self.picked) = (0, None),
            Action::Zone(zone) => self.zone = zone,
            Action::Layout(layout) => self.layout = Some(layout),
            Action::Pick(pick) => {
                let same = self.picked.as_ref() == Some(&pick);
                self.picked = (!same).then_some(pick);
            }
            Action::Close => self.picked = None,
        }
    }

    pub fn layout(&self, narrow: bool) -> Layout {
        self.layout
            .unwrap_or(if narrow { Layout::Agenda } else { Layout::Week })
    }

    pub fn zone(&self, local: &TimeZone) -> TimeZone {
        match self.zone {
            Zone::Local => local.clone(),
            Zone::Utc => TimeZone::UTC,
        }
    }
}

/// When a rule acts, read through the scheduler's own parser.
#[derive(Debug, Clone)]
pub enum When {
    /// Event-driven: no clock time.
    Blocked,
    Time {
        trigger: TimeTrigger,
        /// The recurrence in words.
        words: String,
        /// The trigger as written, to tell a draft from the saved rule.
        source: String,
    },
    /// Why no slot can be predicted.
    Unsupported(String),
}

#[derive(Debug, Clone)]
pub struct Rule {
    pub id: String,
    pub agent: String,
    pub enabled: bool,
    pub when: When,
}

impl Rule {
    fn time(&self) -> Option<&TimeTrigger> {
        match &self.when {
            When::Time { trigger, .. } if self.enabled => Some(trigger),
            _ => None,
        }
    }
}

pub fn when(doc: &DocumentMut, id: &str) -> When {
    let get = |key| document::get(doc, &path("rules", id, key));
    let set: Vec<_> = ["event", "cron", "interval"]
        .into_iter()
        .filter(|key| get(key).is_some())
        .collect();
    match set.as_slice() {
        [] => When::Unsupported("No trigger is set.".into()),
        ["event"] if get("event").and_then(Item::as_str) == Some("blocked") => When::Blocked,
        ["event"] => When::Unsupported("The event must be \"blocked\".".into()),
        ["cron"] => {
            let Some(source) = get("cron").and_then(Item::as_str) else {
                return When::Unsupported("The cron trigger must be text.".into());
            };
            match CronSchedule::parse(source) {
                Ok(cron) => When::Time {
                    words: format!("UTC: {}", cron.describe()),
                    trigger: TimeTrigger::Cron(Box::new(cron)),
                    source: source.to_owned(),
                },
                Err(error) => {
                    When::Unsupported(format!("This cron cannot be scheduled: {error:#}."))
                }
            }
        }
        ["interval"] => {
            let read = get("interval").map(automation::read_interval);
            let Some(Ok(interval)) = read else {
                let why = read
                    .and_then(Result::err)
                    .unwrap_or("The interval needs fixing");
                return When::Unsupported(format!("{why}."));
            };
            let schedule = u32::try_from(interval.every_hours)
                .map_err(|_| "every_hours is too large".to_owned())
                .and_then(|every_hours| {
                    Interval {
                        every_hours,
                        anchor: interval.anchor.clone(),
                    }
                    .schedule()
                    .map_err(|error| format!("{error:#}"))
                });
            match schedule {
                Ok(schedule) => When::Time {
                    trigger: TimeTrigger::Interval(schedule),
                    words: interval.words(),
                    source: format!("{}@{}", interval.every_hours, interval.anchor),
                },
                Err(why) => When::Unsupported(format!("This interval cannot be scheduled: {why}.")),
            }
        }
        _ => When::Unsupported("More than one of event, cron and interval is set.".into()),
    }
}

pub fn rules(doc: &DocumentMut) -> Vec<Rule> {
    automation::names(doc, "rules")
        .into_iter()
        .map(|id| {
            let get = |key| document::get(doc, &path("rules", &id, key));
            Rule {
                agent: get("agent")
                    .and_then(Item::as_str)
                    .unwrap_or("(no agent)")
                    .to_owned(),
                enabled: get("enabled").and_then(Item::as_bool).unwrap_or(false),
                when: when(doc, &id),
                id,
            }
        })
        .collect()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Slot {
    pub rule: String,
    pub minute: i64,
    /// The clock time in the shown zone, `09:00`.
    pub time: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Entry {
    One(Slot),
    /// A rule with more than `DENSE_AT` slots in the day, as one entry.
    Dense {
        first: Slot,
        last: Slot,
        count: usize,
        /// More slots than `DAY_LIMIT` were left unread.
        more: bool,
    },
}

impl Entry {
    pub fn first(&self) -> &Slot {
        match self {
            Entry::One(slot) | Entry::Dense { first: slot, .. } => slot,
        }
    }

    /// The entry's words: `09:00 triage`, `00:15–23:45 sweep · 96 slots`, or for a rule denser
    /// than `DAY_LIMIT`, `From 00:00 tick · at least 288 slots`.
    pub fn label(&self) -> String {
        let (when, what) = self.lines();
        format!("{when} {what}")
    }

    /// The label as its time and its rule, for a column that stacks them.
    pub fn lines(&self) -> (String, String) {
        match self {
            Entry::One(slot) => (slot.time.clone(), slot.rule.clone()),
            Entry::Dense {
                first,
                more: true,
                count,
                ..
            } => (
                format!("From {}", first.time),
                format!("{} · at least {count} slots", first.rule),
            ),
            Entry::Dense {
                first, last, count, ..
            } => (
                format!("{}–{}", first.time, last.time),
                format!("{} · {count} slots", first.rule),
            ),
        }
    }

    /// The selection this entry makes.
    pub fn pick(&self) -> Pick {
        let first = self.first();
        Pick {
            rule: first.rule.clone(),
            minute: first.minute,
        }
    }

    pub fn id(&self) -> String {
        let slot = self.first();
        format!("slot-{}-{}", slot.rule, slot.minute)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Day {
    pub date: Date,
    /// `Mon 7 Dec`.
    pub title: String,
    pub today: bool,
    /// Upcoming entries in time order; a day before now has none.
    pub entries: Vec<Entry>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Quiet {
    pub rule: String,
    pub words: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Week {
    /// `7 Dec – 13 Dec 2026`.
    pub range: String,
    /// The zone the week is drawn in.
    pub zone: String,
    pub days: Vec<Day>,
    /// Rules with no clock time: event-driven, paused or unschedulable.
    pub quiet: Vec<Quiet>,
}

impl Week {
    pub fn is_empty(&self) -> bool {
        self.days.iter().all(|day| day.entries.is_empty())
    }
}

pub fn zone_name(state: &State, local: &TimeZone) -> String {
    match state.zone {
        Zone::Utc => "UTC".into(),
        Zone::Local => match local.iana_name() {
            Some(name) => format!("Local time ({name})"),
            None => "Local time".into(),
        },
    }
}

fn minute_of(zoned: &Zoned) -> i64 {
    zoned.timestamp().as_second().div_euclid(60)
}

fn at(minute: i64, zone: &TimeZone) -> Option<Zoned> {
    Timestamp::from_second(minute.checked_mul(60)?)
        .ok()
        .map(|time| time.to_zoned(zone.clone()))
}

fn clock(minute: i64, zone: &TimeZone) -> String {
    at(minute, zone).map_or_else(String::new, |time| time.strftime("%H:%M").to_string())
}

/// A slot in full: `Mon 7 Dec 2026, 09:00 CET`.
pub fn when_words(minute: i64, zone: &TimeZone) -> String {
    at(minute, zone).map_or_else(String::new, |time| {
        time.strftime("%a %-d %b %Y, %H:%M %Z").to_string()
    })
}

/// The shown week: its seven days in the chosen zone, each holding the upcoming slots of the
/// saved, enabled time rules that fall on it. The week view and the agenda both draw this.
pub fn week(rules: &[Rule], state: &State, local: &TimeZone, now: u64) -> Week {
    let zone = state.zone(local);
    let now_minute = i64::try_from(now / 60).unwrap_or(i64::MAX);
    let today = at(now_minute, &zone).map_or(Date::constant(2026, 1, 1), |time| time.date());
    let back = i64::from(today.weekday().to_monday_zero_offset());
    let monday = today
        .checked_sub(back.days())
        .and_then(|date| date.checked_add((state.week * 7).days()))
        .unwrap_or(today);
    // One search per rule for the week: a pattern that never matches (`0 9 31 2 *`) costs the
    // scheduler's whole bounded search, which must not run again for every day.
    let bound = |date: Date| {
        date.to_zoned(zone.clone())
            .ok()
            .map(|start| minute_of(&start))
    };
    let start = bound(monday);
    let end = monday.checked_add(7.days()).ok().and_then(bound);
    let due: Vec<&Rule> = match (start, end) {
        (Some(start), Some(end)) => rules
            .iter()
            .filter(|rule| {
                rule.time()
                    .and_then(|trigger| trigger.next_after((start - 1).max(now_minute)))
                    .is_some_and(|first| first < end)
            })
            .collect(),
        _ => Vec::new(),
    };
    let days = (0..7)
        .filter_map(|n| monday.checked_add(n.days()).ok())
        .map(|date| day(&due, date, &zone, today, now_minute))
        .collect::<Vec<_>>();
    let range = match (days.first(), days.last()) {
        (Some(first), Some(last)) => format!(
            "{} – {}",
            first.date.strftime("%-d %b"),
            last.date.strftime("%-d %b %Y")
        ),
        _ => String::new(),
    };
    Week {
        range,
        zone: zone_name(state, local),
        days,
        quiet: quiet(rules, now_minute),
    }
}

fn day(rules: &[&Rule], date: Date, zone: &TimeZone, today: Date, now: i64) -> Day {
    let bound = |date: Date| {
        date.to_zoned(zone.clone())
            .ok()
            .map(|start| minute_of(&start))
    };
    let start = bound(date);
    let end = date.tomorrow().ok().and_then(bound);
    let mut entries = Vec::new();
    if let (Some(start), Some(end)) = (start, end) {
        let after = (start - 1).max(now);
        for rule in rules {
            let Some(trigger) = rule.time() else { continue };
            let (minutes, more) = trigger.slots(after, end, DAY_LIMIT);
            let slot = |minute: i64| Slot {
                rule: rule.id.clone(),
                minute,
                time: clock(minute, zone),
            };
            match minutes.as_slice() {
                [first, .., last] if minutes.len() > DENSE_AT || more => {
                    entries.push(Entry::Dense {
                        first: slot(*first),
                        last: slot(*last),
                        count: minutes.len(),
                        more,
                    })
                }
                _ => entries.extend(minutes.iter().map(|minute| Entry::One(slot(*minute)))),
            }
        }
    }
    entries.sort_by(|a, b| {
        (a.first().minute, &a.first().rule).cmp(&(b.first().minute, &b.first().rule))
    });
    Day {
        title: date.strftime("%a %-d %b").to_string(),
        today: date == today,
        date,
        entries,
    }
}

fn quiet(rules: &[Rule], now: i64) -> Vec<Quiet> {
    rules
        .iter()
        .filter_map(|rule| {
            let words = match (&rule.when, rule.enabled) {
                (When::Time { trigger, .. }, true) if trigger.next_after(now).is_some() => {
                    return None;
                }
                (When::Time { words, .. }, true) => format!("{words} {NEVER}"),
                (When::Blocked, true) => {
                    "When a task becomes blocked: event-driven, no clock time.".into()
                }
                (When::Blocked, false) => {
                    "When a task becomes blocked. Paused: it will not act.".into()
                }
                (When::Time { words, .. }, false) => format!("{words} Paused: not scheduled."),
                (When::Unsupported(why), _) => format!("No slots: {why}"),
            };
            Some(Quiet {
                rule: rule.id.clone(),
                words,
            })
        })
        .collect()
}

/// The next scheduled slots of a time trigger after `now`, in words.
pub fn next(trigger: &TimeTrigger, now: u64, zone: &TimeZone) -> Vec<String> {
    let now = i64::try_from(now / 60).unwrap_or(i64::MAX);
    let (minutes, _) = trigger.slots(now, i64::MAX, NEXT);
    minutes
        .into_iter()
        .map(|minute| when_words(minute, zone))
        .collect()
}

/// A selected slot's details.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Detail {
    pub rule: String,
    pub at: String,
    pub agent: String,
    pub instructions: String,
    pub recurrence: String,
    pub next: Vec<String>,
    /// The last outcome the host observed, in words, or that none was.
    pub observed: Vec<String>,
    pub error: Option<String>,
    pub chat: Option<String>,
}

pub fn detail(
    doc: &DocumentMut,
    rules: &[Rule],
    pick: &Pick,
    zone: &TimeZone,
    now: u64,
    health: Option<&AutomationHealth>,
) -> Option<Detail> {
    let rule = rules.iter().find(|rule| rule.id == pick.rule)?;
    let When::Time { trigger, words, .. } = &rule.when else {
        return None;
    };
    // Only a slot the saved rule still has ahead of now: a pick outlives a save that moved it.
    let ahead = pick.minute > i64::try_from(now / 60).unwrap_or(i64::MAX);
    if !rule.enabled || !ahead || trigger.next_after(pick.minute - 1) != Some(pick.minute) {
        return None;
    }
    let instructions = document::get(doc, &path("agents", &rule.agent, "instructions"))
        .and_then(Item::as_str)
        .map_or_else(
            || "No instructions: this agent is not defined.".into(),
            str::to_owned,
        );
    let observed_at = |text: &str| {
        text.parse::<Timestamp>().map_or_else(
            |_| text.to_owned(),
            |time| when_words(time.as_second().div_euclid(60), zone),
        )
    };
    let observed = match health {
        Some(AutomationHealth {
            outcome: Some(outcome),
            last_at,
            ..
        }) => vec![match last_at {
            Some(last) => format!("Last observed: {outcome} at {}", observed_at(last)),
            // Without a time it is the host's report on the rule now (`blocked`), not a firing.
            None => format!("Host reports: {outcome}. No firing observed."),
        }],
        Some(AutomationHealth {
            last_at: Some(last),
            ..
        }) => {
            vec![format!("Last observed at {}", observed_at(last))]
        }
        _ => vec!["No outcome observed yet.".into()],
    };
    Some(Detail {
        rule: rule.id.clone(),
        at: format!("Scheduled for {}", when_words(pick.minute, zone)),
        agent: rule.agent.clone(),
        instructions,
        recurrence: words.clone(),
        next: next(trigger, now, zone),
        observed,
        error: health.and_then(|health| health.error.clone()),
        chat: health.and_then(|health| health.chat.clone()),
    })
}

/// What a rule's card says about its timing while it is edited.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Preview {
    /// Event-driven: nothing to predict.
    None,
    Dates {
        /// The trigger or Enabled differs from the saved rule.
        draft: bool,
        paused: bool,
        dates: Vec<String>,
    },
    /// Why no dates are predicted.
    Unsupported(String),
}

impl Preview {
    pub fn title(&self) -> &'static str {
        match self {
            Preview::Dates {
                draft: true,
                paused: false,
                ..
            } => "Draft preview, not saved. If saved now, the next 3 slots:",
            Preview::Dates {
                draft: true,
                paused: true,
                ..
            } => "Draft preview, not saved. Paused: no slots. Once enabled and saved, the next 3:",
            Preview::Dates { paused: false, .. } => "Next 3 scheduled slots:",
            Preview::Dates { .. } => "Paused: no upcoming slots. Once enabled, the next 3:",
            Preview::Unsupported(_) => "No preview",
            Preview::None => "",
        }
    }
}

fn key(doc: &DocumentMut, id: &str) -> (Option<String>, bool) {
    let source = match when(doc, id) {
        When::Time { source, .. } => Some(source),
        _ => None,
    };
    let enabled = document::get(doc, &path("rules", id, "enabled")).and_then(Item::as_bool);
    (source, enabled.unwrap_or(false))
}

/// The rule's timing keys alone, as a small document: what its preview reads, so the preview
/// is worked out again only when they change, not on every edit elsewhere.
pub fn rule_source(doc: &DocumentMut, id: &str) -> String {
    let mut only = DocumentMut::new();
    let at = Path::of(&["automation", "rules", id]);
    if let Some(table) = document::table_mut(only.as_table_mut(), &at.0, true) {
        for key in ["event", "cron", "interval", "enabled"] {
            if let Some(item) = document::get(doc, &path("rules", id, key)) {
                table.insert(key, item.clone());
            }
        }
    }
    only.to_string()
}

pub fn preview(
    saved: Option<&DocumentMut>,
    draft: &DocumentMut,
    id: &str,
    zone: &TimeZone,
    now: u64,
) -> Preview {
    match when(draft, id) {
        When::Blocked => Preview::None,
        When::Unsupported(why) => Preview::Unsupported(why),
        When::Time { trigger, .. } => {
            let (_, enabled) = key(draft, id);
            let dates = next(&trigger, now, zone);
            if dates.is_empty() {
                return Preview::Unsupported(NEVER.into());
            }
            Preview::Dates {
                draft: saved.is_none_or(|saved| key(saved, id) != key(draft, id)),
                paused: !enabled,
                dates,
            }
        }
    }
}

#[cfg(test)]
#[path = "schedule_tests.rs"]
mod tests;
