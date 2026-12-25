//! Launcher timers: parsing `timer 25m tea`, the running set and what is still
//! owed on screen. Pure logic: callers pass the clocks, and one one-shot timer
//! armed for `next_wake` drives everything.
//!
//! A duration runs on the tick count, which keeps counting through sleep and
//! ignores clock changes, so 10 minutes are 10 real minutes. A time of day
//! (`timer 15:30`) follows the system clock instead.

const SECOND: i64 = 1000;
const MINUTE: i64 = 60 * SECOND;
const HOUR: i64 = 60 * MINUTE;
const DAY: i64 = 24 * HOUR;
const MAX_LENGTH: i64 = 7 * DAY;
const MAX_LABEL: usize = 80;
/// SetTimer takes no more than this; a longer wait re-arms on the way.
const MAX_WAIT: i64 = i32::MAX as i64;
/// How long an alert stays on screen.
pub const SHOW_MS: u32 = 8000;
/// Later than this, the alert says when the timer was due.
const LATE: i64 = MINUTE;

/// Both clocks at one moment, in milliseconds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Now {
    pub tick: i64,
    /// Since 1970, UTC.
    pub unix: i64,
}

/// Converts between UTC and local wall time, both in milliseconds since 1970.
#[derive(Clone, Copy)]
pub struct Zone {
    pub to_local: fn(i64) -> i64,
    pub to_unix: fn(i64) -> i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum When {
    In(i64),
    At { hour: u32, minute: u32 },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Spec {
    pub when: When,
    pub label: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Query {
    /// `timer` alone: list what runs.
    List,
    Start(Spec),
    /// `timer` followed by something that is not a time.
    Unclear,
}

/// What Enter does on a timer row of the launcher.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    Start(Spec),
    Cancel(u32),
    /// Shows the syntax; Enter types `timer `.
    Hint,
}

/// Reads a launcher query; `None` when it is not about timers.
pub fn query(text: &str) -> Option<Query> {
    let words: Vec<&str> = text.split_whitespace().collect();
    let (first, args) = words.split_first()?;
    match first.to_ascii_lowercase().as_str() {
        "timer" => {}
        "timers" if args.is_empty() => {}
        _ => return None,
    }
    if args.is_empty() {
        return Some(Query::List);
    }
    Some(parse(args).map_or(Query::Unclear, Query::Start))
}

fn parse(words: &[&str]) -> Option<Spec> {
    let (when, used) = match clock_time(words[0]) {
        Some(at) => (at, 1),
        None => duration(words)?,
    };
    Some(Spec { when, label: words[used..].join(" ").chars().take(MAX_LABEL).collect() })
}

fn clock_time(word: &str) -> Option<When> {
    let (hour, minute) = word.split_once(':')?;
    let digits = |s: &str| s.bytes().all(|b| b.is_ascii_digit());
    if !(1..=2).contains(&hour.len()) || minute.len() != 2 || !digits(hour) || !digits(minute) {
        return None;
    }
    let (hour, minute) = (hour.parse().ok()?, minute.parse().ok()?);
    (hour < 24 && minute < 60).then_some(When::At { hour, minute })
}

fn unit(word: &str) -> Option<i64> {
    match word.to_lowercase().as_str() {
        "h" | "hr" | "hrs" | "hour" | "hours" | "giờ" => Some(HOUR),
        "m" | "min" | "mins" | "minute" | "minutes" | "phút" => Some(MINUTE),
        "s" | "sec" | "secs" | "second" | "seconds" | "giây" => Some(SECOND),
        _ => None,
    }
}

/// `1h30` as numbers with their units; the last may lack one.
fn pieces(mut word: &str) -> Option<Vec<(i64, Option<i64>)>> {
    let mut out = Vec::new();
    while !word.is_empty() {
        let split = |s: &str, digits: bool| s.find(|c: char| c.is_ascii_digit() != digits).unwrap_or(s.len());
        let (number, rest) = word.split_at(split(word, true));
        let (name, rest) = rest.split_at(split(rest, false));
        let size = if name.is_empty() { None } else { Some(unit(name)?) };
        out.push((i64::from(number.parse::<u32>().ok()?), size));
        word = rest;
    }
    Some(out)
}

/// The duration at the start of `words` and how many of them it takes. Units
/// go from large to small; a lone number means minutes, and one after a unit
/// means the next smaller unit (`1h30`).
fn duration(words: &[&str]) -> Option<(When, usize)> {
    let mut total = 0;
    let mut last = None;
    let mut used = 0;
    while used < words.len() {
        let mut taken = 1;
        let Some(mut parts) = pieces(words[used]) else { break };
        // "10 min": the unit is a word of its own.
        if let [(_, size @ None)] = parts.as_mut_slice()
            && let Some(name) = words.get(used + 1).and_then(|w| unit(w)) {
                *size = Some(name);
                taken = 2;
            }
        // After the first word, a number without a unit starts the label.
        if used > 0 && parts.iter().any(|(_, size)| size.is_none()) {
            break;
        }
        let Some((sum, smallest)) = add_up(&parts, last) else {
            if used == 0 {
                return None;
            }
            break;
        };
        total += sum;
        last = Some(smallest);
        used += taken;
    }
    (total > 0 && total <= MAX_LENGTH).then_some((When::In(total), used))
}

/// The sum of `parts` and their smallest unit, if each unit is smaller than
/// the one before (`last` for the first).
fn add_up(parts: &[(i64, Option<i64>)], mut last: Option<i64>) -> Option<(i64, i64)> {
    let mut sum = 0;
    for &(count, size) in parts {
        let size = match (size, last) {
            (Some(size), _) => size,
            (None, None) => MINUTE,
            (None, Some(SECOND)) => return None,
            (None, Some(larger)) => larger / 60,
        };
        if last.is_some_and(|larger| size >= larger || count >= 60) {
            return None;
        }
        sum += count * size;
        last = Some(size);
    }
    last.map(|size| (sum, size))
}

/// `1 h 30 min`, `12 min 5 s`; from an hour up, seconds round up to minutes.
pub fn length(ms: i64) -> String {
    let mut secs = (ms.max(0) + SECOND - 1) / SECOND;
    if secs >= 3600 {
        secs = (secs + 59) / 60 * 60;
    }
    let parts = [(secs / 3600, "h"), (secs / 60 % 60, "min"), (secs % 60, "s")];
    let text: Vec<String> = parts.iter().filter(|(n, _)| *n > 0).map(|(n, unit)| format!("{n} {unit}")).collect();
    if text.is_empty() { "0 s".into() } else { text.join(" ") }
}

fn clock_text(local: i64) -> String {
    let minutes = local.rem_euclid(DAY) / MINUTE;
    format!("{:02}:{:02}", minutes / 60, minutes % 60)
}

/// `15:30`, `15:30 tomorrow` or `15:30 in 3 days`.
fn moment(unix: i64, now: Now, zone: Zone) -> String {
    let local = (zone.to_local)(unix);
    let clock = clock_text(local);
    match local.div_euclid(DAY) - (zone.to_local)(now.unix).div_euclid(DAY) {
        1 => format!("{clock} tomorrow"),
        days if days > 1 => format!("{clock} in {days} days"),
        _ => clock,
    }
}

impl Spec {
    fn title(&self) -> String {
        match self.when {
            When::In(ms) => length(ms),
            When::At { hour, minute } => format!("{hour:02}:{minute:02}"),
        }
    }

    /// The launcher row: `Timer 25 min · tea`.
    pub fn name(&self) -> String {
        row_name(&self.title(), &self.label)
    }

    /// The line under it: how long, and when it rings.
    pub fn detail(&self, now: Now, zone: Zone) -> String {
        let due = self.due(now, zone);
        let rings = moment(due.unix(now), now, zone);
        match self.when {
            When::In(_) => format!("Rings at {rings} \u{b7} Enter to start"),
            When::At { .. } => format!("Rings at {rings}, in {} \u{b7} Enter to start", length(due.left(now))),
        }
    }

    fn due(&self, now: Now, zone: Zone) -> Due {
        match self.when {
            When::In(ms) => Due::Tick(now.tick + ms),
            When::At { hour, minute } => {
                let day = (zone.to_local)(now.unix).div_euclid(DAY);
                let on = |day: i64| (zone.to_unix)(day * DAY + i64::from(hour) * HOUR + i64::from(minute) * MINUTE);
                let today = on(day);
                Due::Unix(if today > now.unix { today } else { on(day + 1) })
            }
        }
    }
}

fn row_name(title: &str, label: &str) -> String {
    if label.is_empty() { format!("Timer {title}") } else { format!("Timer {title} \u{b7} {label}") }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Due {
    Tick(i64),
    Unix(i64),
}

impl Due {
    /// Milliseconds to go; zero or less once it is over.
    fn left(self, now: Now) -> i64 {
        match self {
            Self::Tick(at) => at - now.tick,
            Self::Unix(at) => at - now.unix,
        }
    }

    fn unix(self, now: Now) -> i64 {
        now.unix + self.left(now)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Timer {
    pub id: u32,
    due: Due,
    title: String,
    label: String,
}

impl Timer {
    pub fn name(&self) -> String {
        row_name(&self.title, &self.label)
    }

    pub fn detail(&self, now: Now, zone: Zone) -> String {
        let left = self.due.left(now);
        if left <= 0 {
            return "Ended \u{b7} Enter to dismiss".into();
        }
        format!("{} left \u{b7} rings at {} \u{b7} Enter to cancel", length(left), moment(self.due.unix(now), now, zone))
    }
}

#[derive(Debug, Default)]
pub struct Timers {
    list: Vec<Timer>,
    next_id: u32,
}

impl Timers {
    pub fn add(&mut self, spec: &Spec, now: Now, zone: Zone) {
        self.push(spec.due(now, zone), spec.title(), spec.label.clone());
    }

    fn push(&mut self, due: Due, title: String, label: String) {
        self.next_id += 1;
        self.list.push(Timer { id: self.next_id, due, title, label });
    }

    /// Whether there was such a timer.
    pub fn cancel(&mut self, id: u32) -> bool {
        let before = self.list.len();
        self.list.retain(|t| t.id != id);
        self.list.len() != before
    }

    /// Soonest first.
    pub fn running(&self, now: Now) -> Vec<Timer> {
        let mut list = self.list.clone();
        list.sort_by_key(|t| t.due.left(now));
        list
    }

    /// Milliseconds until the next timer needs a look, `None` with none running.
    pub fn next_wake(&self, now: Now) -> Option<u32> {
        self.list.iter().map(|t| t.due.left(now).clamp(0, MAX_WAIT) as u32).min()
    }

    /// Removes and returns every timer that is over, first due first.
    pub fn take_due(&mut self, now: Now) -> Vec<Timer> {
        let mut due = self.running(now);
        due.retain(|t| t.due.left(now) <= 0);
        self.list.retain(|t| t.due.left(now) > 0);
        due
    }

    /// One line per timer. The tick count restarts with Windows, so every due
    /// time is saved as UTC.
    pub fn save(&self, now: Now) -> String {
        self.list
            .iter()
            .map(|t| {
                let kind = if matches!(t.due, Due::Tick(_)) { "in" } else { "at" };
                format!("{kind}\t{}\t{}\t{}\n", t.due.unix(now), t.title, t.label)
            })
            .collect()
    }

    /// Reads `save`'s output, skipping lines that make no sense.
    pub fn load(text: &str, now: Now) -> Self {
        let mut timers = Self::default();
        for line in text.lines() {
            let fields: Vec<&str> = line.splitn(4, '\t').collect();
            let [kind, unix, title, label] = fields[..] else { continue };
            let Ok(unix) = unix.parse::<i64>() else { continue };
            // Garbage, or a clock that was set far back meanwhile.
            if unix < 0 || unix - now.unix > MAX_LENGTH {
                continue;
            }
            let due = match kind {
                "in" => Due::Tick(now.tick + unix - now.unix),
                "at" => Due::Unix(unix),
                _ => continue,
            };
            timers.push(due, title.to_owned(), label.to_owned());
        }
        timers
    }
}

struct Done {
    name: String,
    due: i64,
}

/// Finished timers until the user could see them. A full-screen app, the lock
/// screen or a rebuild of the bars takes an alert off the screen early; it is
/// then shown again.
#[derive(Default)]
pub struct Alert {
    done: Vec<Done>,
    /// Tick when it leaves the screen; `None` while it still has to be shown.
    until: Option<i64>,
}

impl Alert {
    /// Adds the timers in `done`. `covered`: nothing wdock shows is visible.
    /// `lost`: the windows were just rebuilt. Returns the title and text to
    /// show now, if anything.
    pub fn update(&mut self, done: Vec<Timer>, covered: bool, lost: bool, now: Now, zone: Zone) -> Option<(&'static str, String)> {
        if self.until.is_some_and(|until| until <= now.tick) {
            self.done.clear();
            self.until = None;
        }
        if !done.is_empty() || covered || lost {
            self.until = None;
        }
        self.done.extend(done.into_iter().map(|t| Done {
            due: t.due.unix(now),
            name: if t.label.is_empty() { t.title } else { t.label },
        }));
        if self.done.is_empty() || covered || self.until.is_some() {
            return None;
        }
        self.until = Some(now.tick + i64::from(SHOW_MS));
        let names: Vec<String> = self.done.iter().map(|done| {
            let at = clock_text((zone.to_local)(done.due));
            if now.unix - done.due > LATE && done.name != at { format!("{} ({at})", done.name) } else { done.name.clone() }
        }).collect();
        Some((if names.len() == 1 { "Timer done" } else { "Timers done" }, names.join(", ")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Hanoi: UTC+7, no daylight saving.
    const ZONE: Zone = Zone { to_local: |t| t + 7 * HOUR, to_unix: |t| t - 7 * HOUR };

    /// Local time of day on some day, with an unrelated tick count.
    fn at(hour: i64, minute: i64) -> Now {
        Now { tick: 5_000_000, unix: 20_000 * DAY + hour * HOUR + minute * MINUTE - 7 * HOUR }
    }

    fn later(now: Now, ms: i64) -> Now {
        Now { tick: now.tick + ms, unix: now.unix + ms }
    }

    fn spec(text: &str) -> Spec {
        match query(text) {
            Some(Query::Start(spec)) => spec,
            other => panic!("{text}: {other:?}"),
        }
    }

    fn timers(now: Now, texts: &[&str]) -> Timers {
        let mut timers = Timers::default();
        for text in texts {
            timers.add(&spec(text), now, ZONE);
        }
        timers
    }

    fn names(list: &[Timer]) -> Vec<String> {
        list.iter().map(Timer::name).collect()
    }

    #[test]
    fn durations() {
        for (text, ms, label) in [
            ("timer 10m", 10 * MINUTE, ""),
            ("timer 1h30", 90 * MINUTE, ""),
            ("timer 90s", 90 * SECOND, ""),
            ("timer 25m trà", 25 * MINUTE, "trà"),
            ("  Timer  1H30M  Pizza Oven ", 90 * MINUTE, "Pizza Oven"),
            ("timer 1h 30m 5s x", 90 * MINUTE + 5 * SECOND, "x"),
            ("timer 2m30", 150 * SECOND, ""),
            ("timer 10", 10 * MINUTE, ""),
            ("timer 10 eggs", 10 * MINUTE, "eggs"),
            ("timer 10 min eggs", 10 * MINUTE, "eggs"),
            ("timer 1 giờ 5 phút họp", 65 * MINUTE, "họp"),
            ("timer 1h 30 pushups", HOUR, "30 pushups"),
            ("timer 10m 5m walk", 10 * MINUTE, "5m walk"),
            ("timer 168h", 7 * DAY, ""),
        ] {
            assert_eq!(spec(text), Spec { when: When::In(ms), label: label.into() }, "{text}");
        }
    }

    #[test]
    fn times_of_day() {
        assert_eq!(spec("timer 15:30").when, When::At { hour: 15, minute: 30 });
        assert_eq!(spec("timer 0:05 bed"), Spec { when: When::At { hour: 0, minute: 5 }, label: "bed".into() });
    }

    #[test]
    fn not_a_time() {
        for text in ["timer tea", "timer 0m", "timer 0", "timer 10x", "timer 1h90", "timer 30m1h", "timer 5s5", "timer 24:00", "timer 12:60",
            "timer 12:5", "timer 1:2:3", "timer :30", "timer +1:30", "timer -5m", "timer 1.5h", "timer 169h", "timer 99999999999m", "timer m"] {
            assert_eq!(query(text), Some(Query::Unclear), "{text}");
        }
        for text in ["timer", " TIMER ", "timers"] {
            assert_eq!(query(text), Some(Query::List), "{text}");
        }
        for text in ["", "time", "timer10m", "timers 10m", "my timer 10m"] {
            assert_eq!(query(text), None, "{text}");
        }
    }

    #[test]
    fn long_labels_are_cut_between_characters() {
        assert_eq!(spec(&format!("timer 1m {}", "à".repeat(200))).label.chars().count(), MAX_LABEL);
    }

    #[test]
    fn descriptions() {
        let now = at(14, 0);
        assert_eq!(spec("timer 1h30 trà").name(), "Timer 1 h 30 min \u{b7} trà");
        assert_eq!(spec("timer 90s").name(), "Timer 1 min 30 s");
        assert_eq!(spec("timer 25m").detail(now, ZONE), "Rings at 14:25 \u{b7} Enter to start");
        assert_eq!(spec("timer 12h").detail(now, ZONE), "Rings at 02:00 tomorrow \u{b7} Enter to start");
        assert_eq!(spec("timer 48h").detail(now, ZONE), "Rings at 14:00 in 2 days \u{b7} Enter to start");
        assert_eq!(spec("timer 15:30").detail(now, ZONE), "Rings at 15:30, in 1 h 30 min \u{b7} Enter to start");
        let running = timers(now, &["timer 25m"]).running(later(now, 5 * MINUTE + 1))[0].detail(later(now, 5 * MINUTE + 1), ZONE);
        assert_eq!(running, "20 min left \u{b7} rings at 14:25 \u{b7} Enter to cancel");
        assert_eq!(length(HOUR + 1), "1 h 1 min");
    }

    #[test]
    fn a_time_already_past_means_tomorrow() {
        let left = |now| timers(now, &["timer 15:30"]).next_wake(now).unwrap() as i64;
        assert_eq!(left(at(15, 29)), MINUTE);
        assert_eq!(left(at(15, 30)), DAY);
        assert_eq!(left(at(16, 0)), DAY - 30 * MINUTE);
        assert_eq!(spec("timer 15:30").detail(at(16, 0), ZONE), "Rings at 15:30 tomorrow, in 23 h 30 min \u{b7} Enter to start");
    }

    #[test]
    fn several_timers_wake_for_the_nearest_and_cancel_by_id() {
        let now = at(9, 0);
        let mut timers = timers(now, &["timer 30m c", "timer 5m a", "timer 9:10 b"]);
        assert_eq!(names(&timers.running(now)), ["Timer 5 min \u{b7} a", "Timer 09:10 \u{b7} b", "Timer 30 min \u{b7} c"]);
        assert_eq!(timers.next_wake(now), Some(5 * MINUTE as u32));
        let first = timers.running(now)[0].id;
        assert!(timers.cancel(first));
        assert!(!timers.cancel(first));
        assert_eq!(timers.next_wake(now), Some(10 * MINUTE as u32));
        assert!(timers.take_due(later(now, 10 * MINUTE - 1)).is_empty());
        assert_eq!(names(&timers.take_due(later(now, 10 * MINUTE))), ["Timer 09:10 \u{b7} b"]);
        assert_eq!(timers.take_due(later(now, HOUR)).len(), 1);
        assert_eq!(timers.next_wake(now), None);
    }

    #[test]
    fn overdue_after_sleep_rings_at_once_in_order() {
        let now = at(9, 0);
        let mut timers = timers(now, &["timer 9:30 b", "timer 5m a", "timer 8h later"]);
        let awake = later(now, 3 * HOUR);
        assert_eq!(timers.next_wake(awake), Some(0));
        assert_eq!(names(&timers.take_due(awake)), ["Timer 5 min \u{b7} a", "Timer 09:30 \u{b7} b"]);
        assert_eq!(timers.next_wake(awake), Some(5 * HOUR as u32));
    }

    #[test]
    fn clock_changes_move_times_of_day_but_not_durations() {
        let now = at(9, 0);
        let mut timers = timers(now, &["timer 10m", "timer 9:30 clock"]);
        let forward = Now { tick: now.tick + MINUTE, unix: now.unix + HOUR };
        assert_eq!(names(&timers.take_due(forward)), ["Timer 09:30 \u{b7} clock"]);
        assert_eq!(timers.next_wake(forward), Some(9 * MINUTE as u32));
        let back = Now { tick: now.tick + MINUTE, unix: now.unix - HOUR };
        assert_eq!(timers.next_wake(back), Some(9 * MINUTE as u32));
    }

    #[test]
    fn long_waits_fit_settimer() {
        let now = at(9, 0);
        let mut timers = Timers::default();
        timers.push(Due::Unix(now.unix + 60 * DAY), "x".into(), String::new());
        assert_eq!(timers.next_wake(now), Some(i32::MAX as u32));
    }

    #[test]
    fn saved_timers_survive_a_restart() {
        let now = at(9, 0);
        let saved = timers(now, &["timer 10m trà đá", "timer 15:30"]).save(now);
        // Windows restarted: the tick count starts over.
        let restarted = Now { tick: 1000, unix: now.unix + 4 * MINUTE };
        let mut loaded = Timers::load(&saved, restarted);
        assert_eq!(names(&loaded.running(restarted)), ["Timer 10 min \u{b7} trà đá", "Timer 15:30"]);
        assert_eq!(loaded.next_wake(restarted), Some(6 * MINUTE as u32));
        // Over while wdock was not running, even before this boot.
        let late = Now { tick: 1000, unix: now.unix + HOUR };
        assert_eq!(Timers::load(&saved, late).take_due(late).len(), 1);
        assert_eq!(loaded.take_due(later(restarted, 6 * MINUTE)).len(), 1);
    }

    #[test]
    fn broken_lines_are_skipped() {
        let now = at(9, 0);
        let text = format!("junk\nin\tx\tt\tl\nup\t{0}\tt\tl\nin\t{1}\tt\tl\nat\t{2}\tt\tl\nin\t{0}\t1 min\t\n", now.unix, i64::MIN, i64::MAX);
        assert_eq!(names(&Timers::load(&text, now).running(now)), ["Timer 1 min"]);
        assert!(Timers::load("", now).running(now).is_empty());
    }

    #[test]
    fn alert_names_late_timers_with_their_time() {
        let now = at(9, 0);
        let mut set = timers(now, &["timer 5m trà", "timer 9:30"]);
        let on_time = later(now, 5 * MINUTE);
        let mut alert = Alert::default();
        assert_eq!(alert.update(set.take_due(on_time), false, false, on_time, ZONE), Some(("Timer done", "trà".into())));
        let mut set = timers(now, &["timer 5m trà", "timer 9:30"]);
        let awake = later(now, HOUR);
        assert_eq!(Alert::default().update(set.take_due(awake), false, false, awake, ZONE), Some(("Timers done", "trà (09:05), 09:30".into())));
    }

    #[test]
    fn alert_waits_while_covered_and_returns_after_a_rebuild() {
        let now = at(9, 0);
        let done = |label: &str| timers(later(now, -MINUTE), &[&format!("timer 1m {label}")]).take_due(now);
        let mut alert = Alert::default();
        assert_eq!(alert.update(Vec::new(), false, true, now, ZONE), None, "nothing to show");
        assert_eq!(alert.update(done("a"), true, false, now, ZONE), None, "covered");
        assert_eq!(alert.update(done("b"), true, false, now, ZONE), None);
        assert_eq!(alert.update(Vec::new(), false, false, now, ZONE), Some(("Timers done", "a, b".into())));
        assert_eq!(alert.update(Vec::new(), false, false, now, ZONE), None, "already on screen");
        let soon = later(now, 1000);
        assert!(alert.update(Vec::new(), false, true, soon, ZONE).is_some(), "rebuilt bars show it again");
        // Covered before its time was up: owed again.
        assert_eq!(alert.update(Vec::new(), true, false, later(soon, 1000), ZONE), None);
        let back = later(now, HOUR);
        assert!(alert.update(Vec::new(), false, false, back, ZONE).is_some());
        // Seen long enough: gone for good.
        let after = later(back, i64::from(SHOW_MS));
        assert_eq!(alert.update(Vec::new(), true, false, after, ZONE), None);
        assert_eq!(alert.update(Vec::new(), false, true, later(after, 1), ZONE), None);
    }
}
