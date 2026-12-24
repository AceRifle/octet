//! `octet automation …` and `octet inbox`: messages Octet sends by itself
//! on a schedule, and the threads that are waiting to be looked at. The
//! terminal screen uses the same wording.

use std::path::PathBuf;

use anyhow::{anyhow, bail, Result};
use clap::{Args, Subcommand};
use octet_core::model::{Isolation, PermissionMode};
use octet_core::paths::Paths;
use octet_core::proto::{Automation, Schedule, ThreadSnapshot};
use octet_routing::resolve::{resolve_choice, Choice};

use crate::common::{ago, short_id, status_word, until};

/// The sign in front of a thread that has not been looked at yet, wherever
/// threads are listed.
pub const UNREAD: &str = "•";

#[derive(Subcommand)]
pub enum AutomationCommand {
    /// Automations: messages Octet sends by itself on a schedule.
    Automation {
        #[command(subcommand)]
        action: Option<AutomationAction>,
    },
    /// The threads to look at: those that finished while you were away.
    Inbox,
}

#[derive(Subcommand)]
pub enum AutomationAction {
    /// Show your automations and when each runs next.
    List,
    /// Create one, e.g.: octet automation add --name "Morning summary"
    /// --at 09:00 --days mon,tue,wed,thu,fri -- Summarise yesterday's commits
    Add(Box<AddArgs>),
    /// Delete an automation. The threads of its runs stay.
    Remove {
        /// The automation: its id (as `octet automation list` shows it) or its name.
        automation: String,
    },
    /// Switch an automation on.
    Enable {
        /// The automation: its id or its name.
        automation: String,
    },
    /// Switch an automation off. It stays in the list and can still be run by hand.
    Disable {
        /// The automation: its id or its name.
        automation: String,
    },
    /// Run an automation now, whether it is switched on or not.
    Run {
        /// The automation: its id or its name.
        automation: String,
    },
}

#[derive(Args)]
pub struct AddArgs {
    /// What to call it.
    #[arg(long)]
    name: String,
    /// Run again and again, this far apart: 30m, 2h or 1d (at least 5m).
    #[arg(long, conflicts_with = "at", required_unless_present = "at")]
    every: Option<String>,
    /// Run at this time of day, by this computer's clock: 09:00.
    #[arg(long)]
    at: Option<String>,
    /// With --at, only on these days: mon,tue,… (or weekdays, weekends).
    /// Left out: every day.
    #[arg(long, value_delimiter = ',', requires = "at")]
    days: Vec<String>,
    /// The project folder each run works on (default: the current folder).
    #[arg(long)]
    project: Option<PathBuf>,
    /// Model to use, e.g. "sonnet high". Left out: what new threads start on.
    #[arg(short, long, conflicts_with = "profile")]
    model: Option<String>,
    /// Model Profile to follow instead of one model.
    #[arg(long)]
    profile: Option<String>,
    /// How much the AI may do unasked: ask (the default: a run then waits
    /// for your answer), accept_edits, plan, full_auto.
    #[arg(long)]
    permission: Option<String>,
    /// Where each run works: `copy` (its own copy of the project), `folder`
    /// (the project folder itself) or `auto` (a copy when the project is a
    /// git repository; the default).
    #[arg(long)]
    isolation: Option<String>,
    /// The message to send, after `--`. It may start with /name (a skill or
    /// one of your commands).
    #[arg(required = true)]
    prompt: Vec<String>,
}

/// `cwd`: the folder given with `--cwd`, when one was; asked for only
/// where an automation is made without `--project`.
pub async fn run(paths: &Paths, cwd: Option<PathBuf>, command: AutomationCommand) -> Result<()> {
    let (client, _) = crate::reach::connect(paths).await?;
    let action = match command {
        AutomationCommand::Inbox => {
            let threads = client.threads(false).await?;
            let waiting = inbox(&threads);
            if waiting.is_empty() {
                println!("Nothing to look at. Threads that finish while you are away are listed here.");
            }
            for thread in waiting {
                println!("{}", inbox_line(thread));
            }
            return Ok(());
        }
        AutomationCommand::Automation { action } => action.unwrap_or(AutomationAction::List),
    };
    match action {
        AutomationAction::List => {
            let automations = client.automations().await?;
            if automations.is_empty() {
                println!("No automations yet. Create one with:");
                println!("  octet automation add --name \"Morning summary\" --at 09:00 -- Summarise yesterday's commits");
            }
            for automation in &automations {
                println!("{}", automation_line(automation));
            }
        }
        AutomationAction::Add(args) => {
            let args = *args;
            let schedule = match (&args.every, &args.at) {
                (Some(every), _) => Schedule::Every { minutes: parse_every(every)? },
                (None, Some(at)) => {
                    let (hour, minute) = parse_at(at)?;
                    Schedule::Daily { hour, minute, days: parse_days(&args.days)? }
                }
                (None, None) => bail!("Say when it runs: --every 30m, or --at 09:00"),
            };
            let permission = match &args.permission {
                Some(text) => Some(PermissionMode::parse(text).ok_or_else(|| {
                    anyhow!("Unknown permission `{text}`. Use ask, accept_edits, plan or full_auto.")
                })?),
                None => None,
            };
            let isolation = match &args.isolation {
                Some(text) => Isolation::parse(text)
                    .ok_or_else(|| anyhow!("Unknown isolation `{text}`. Use auto, folder or copy."))?,
                None => Isolation::Auto,
            };
            // Loose model text may also name a profile (`profile/coder`).
            let (target, profile) = match (&args.model, args.profile) {
                (_, Some(profile)) => (None, Some(profile)),
                (Some(text), None) => {
                    match resolve_choice(&client.catalog(false).await?, &client.profiles().await?, text)? {
                        Choice::Target(target) => (Some(target), None),
                        Choice::Profile(alias) => (None, Some(alias)),
                    }
                }
                (None, None) => (None, None),
            };
            let project_dir = match args.project {
                Some(dir) => dir,
                None => crate::reach::folder(cwd)?,
            };
            let name = args.name.trim().to_string();
            let wanted = Automation {
                id: String::new(),
                name: name.clone(),
                prompt: args.prompt.join(" "),
                project_dir,
                target,
                profile,
                permission,
                isolation,
                schedule,
                enabled: true,
                last_run: None,
                last_thread: None,
                next_run: None,
                reuse_thread: false,
                thread_id: None,
                effort: None,
                last_error: None,
                gate_command: None,
                quiet_if_unchanged: false,
                single_pin: false,
                follow_model: false,
                last_gate_skipped_at: None,
            };
            let before: Vec<String> = client.automations().await?.into_iter().map(|a| a.id).collect();
            let automations = client.put_automation(wanted).await?;
            if let Some(made) = automations.iter().find(|automation| !before.contains(&automation.id)) {
                println!("{}", automation_line(made));
                if made.permission.unwrap_or_default() == PermissionMode::Ask {
                    println!(
                        "It asks before it changes files or runs commands, and waits for your answer. \
                         To let it work unasked: --permission accept_edits (or full_auto)."
                    );
                }
            }
        }
        AutomationAction::Remove { automation } => {
            let found = find_automation(&client.automations().await?, &automation)?.clone();
            client.remove_automation(&found.id).await?;
            println!("Removed the automation “{}”. The threads of its runs stay.", found.name);
        }
        AutomationAction::Enable { automation } => {
            let saved = switch(&client, &automation, true).await?;
            println!("“{}” is switched on: {}.", saved.name, next_words(&saved));
        }
        AutomationAction::Disable { automation } => {
            let saved = switch(&client, &automation, false).await?;
            println!(
                "“{}” is switched off. Run it by hand with: octet automation run {}",
                saved.name,
                short_id(&saved.id)
            );
        }
        AutomationAction::Run { automation } => {
            let found = find_automation(&client.automations().await?, &automation)?.clone();
            let thread = client.run_automation(&found.id).await?;
            println!("{}  {}", short_id(&thread.meta.id), thread.meta.title);
            println!("It is working. When it is done it is listed by: octet inbox");
        }
    }
    Ok(())
}

async fn switch(client: &octet_engine::Client, wanted: &str, on: bool) -> Result<Automation> {
    let mut found = find_automation(&client.automations().await?, wanted)?.clone();
    found.enabled = on;
    let id = found.id.clone();
    let automations = client.put_automation(found).await?;
    automations
        .into_iter()
        .find(|automation| automation.id == id)
        .ok_or_else(|| anyhow!("The automation is gone."))
}

/// The threads to look at: top-level ones that have not been looked at,
/// the newest first.
pub fn inbox(threads: &[ThreadSnapshot]) -> Vec<&ThreadSnapshot> {
    let mut waiting: Vec<&ThreadSnapshot> =
        threads.iter().filter(|thread| thread.meta.unread && thread.meta.parent.is_none()).collect();
    waiting.sort_by_key(|thread| std::cmp::Reverse(thread.meta.updated_at));
    waiting
}

/// `id  status  title · project · when`.
fn inbox_line(thread: &ThreadSnapshot) -> String {
    let meta = &thread.meta;
    let folder = crate::common::project_word(meta);
    format!(
        "{}  {:<10} {} · {} · {}",
        short_id(&meta.id),
        status_word(meta.status),
        meta.title,
        folder,
        ago(meta.updated_at)
    )
}

/// Find an automation by its id, the short form of it, or its name.
pub fn find_automation<'a>(automations: &'a [Automation], wanted: &str) -> Result<&'a Automation> {
    let wanted = wanted.trim();
    let matches: Vec<&Automation> = automations
        .iter()
        .filter(|automation| {
            automation.id == wanted
                || (wanted.len() >= 4 && automation.id.ends_with(wanted))
                || automation.name.eq_ignore_ascii_case(wanted)
        })
        .collect();
    match matches.as_slice() {
        [one] => Ok(one),
        [] => bail!("No automation matches `{wanted}`. See them with: octet automation list"),
        _ => bail!("More than one automation matches `{wanted}`. Use the id from: octet automation list"),
    }
}

/// `30m`, `2h`, `1d` (or a bare number of minutes) → minutes.
pub fn parse_every(text: &str) -> Result<u32> {
    let text = text.trim().to_ascii_lowercase();
    let digits = text.trim_end_matches(|c: char| c.is_ascii_alphabetic());
    let per = match &text[digits.len()..] {
        "" | "m" | "min" | "mins" | "minute" | "minutes" => 1,
        "h" | "hr" | "hour" | "hours" => 60,
        "d" | "day" | "days" => 24 * 60,
        _ => bail!("`{text}` is not a length of time. Use for example 30m, 2h or 1d."),
    };
    let minutes = digits
        .parse::<u32>()
        .ok()
        .and_then(|count| count.checked_mul(per))
        .ok_or_else(|| anyhow!("`{text}` is not a length of time. Use for example 30m, 2h or 1d."))?;
    if minutes < 5 {
        bail!("An automation can run every 5 minutes at the most.");
    }
    Ok(minutes)
}

/// `09:00` (or `9:00`, or `9`) → hour and minute.
pub fn parse_at(text: &str) -> Result<(u8, u8)> {
    let text = text.trim();
    let (hour, minute) = text.split_once([':', '.']).unwrap_or((text, "0"));
    let number = |part: &str, below: u8| {
        let plain = !part.is_empty() && part.len() <= 2 && part.chars().all(|c| c.is_ascii_digit());
        part.parse::<u8>().ok().filter(|value| plain && *value < below)
    };
    match (number(hour, 24), number(minute, 60)) {
        (Some(hour), Some(minute)) => Ok((hour, minute)),
        _ => bail!("`{text}` is not a time of day. Use the 24-hour clock, for example 09:00 or 17:30."),
    }
}

const DAYS: [&str; 7] = ["monday", "tuesday", "wednesday", "thursday", "friday", "saturday", "sunday"];

/// `mon`, `tuesday`, `3`, `weekdays`, `weekends` → 1 (Monday) … 7 (Sunday),
/// in order, each once. Nothing means every day.
pub fn parse_days(words: &[String]) -> Result<Vec<u8>> {
    let mut days = Vec::new();
    for word in words.iter().flat_map(|word| word.split([',', ' '])) {
        let word = word.trim().to_ascii_lowercase();
        match word.as_str() {
            "" | "daily" | "everyday" | "all" => {}
            "weekdays" | "weekday" => days.extend(1..=5),
            "weekends" | "weekend" => days.extend(6..=7),
            word => {
                let by_number = word.parse::<u8>().ok().filter(|day| (1..=7).contains(day));
                let by_name = (word.len() >= 3)
                    .then(|| DAYS.iter().position(|day| day.starts_with(word)).map(|index| index as u8 + 1))
                    .flatten();
                match by_number.or(by_name) {
                    Some(day) => days.push(day),
                    None => {
                        bail!("`{word}` is not a day of the week. Use mon, tue, wed, thu, fri, sat, sun.")
                    }
                }
            }
        }
    }
    days.sort_unstable();
    days.dedup();
    Ok(days)
}

/// When an automation runs, in words: `every 30 minutes`, `at 09:00 on Mon, Tue`.
pub fn schedule_words(schedule: &Schedule) -> String {
    match schedule {
        Schedule::Every { minutes } => {
            let (count, unit) = match *minutes {
                minutes if minutes % (24 * 60) == 0 => (minutes / (24 * 60), "day"),
                minutes if minutes % 60 == 0 => (minutes / 60, "hour"),
                minutes => (minutes, "minute"),
            };
            match count {
                1 => format!("every {unit}"),
                count => format!("every {count} {unit}s"),
            }
        }
        Schedule::Daily { hour, minute, days } => {
            let on = match days.as_slice() {
                [] | [1, 2, 3, 4, 5, 6, 7] => "every day".to_string(),
                [1, 2, 3, 4, 5] => "on weekdays".to_string(),
                [6, 7] => "at weekends".to_string(),
                days => {
                    let names: Vec<String> = days
                        .iter()
                        .filter_map(|day| DAYS.get(usize::from(*day).wrapping_sub(1)))
                        .map(|day| format!("{}{}", day[..1].to_ascii_uppercase(), &day[1..3]))
                        .collect();
                    format!("on {}", names.join(", "))
                }
            };
            format!("at {hour:02}:{minute:02} {on}")
        }
        Schedule::Once { at } => {
            let local = at.with_timezone(&chrono::Local);
            format!("once on {}", local.format("%-d %b %H:%M"))
        }
    }
}

/// `next run in 2h 5m`, or that it is switched off.
pub fn next_words(automation: &Automation) -> String {
    match automation.next_run.filter(|_| automation.enabled) {
        Some(next) => match until(next).as_str() {
            "now" => "runs any moment now".to_string(),
            when => format!("next run {when}"),
        },
        None => "switched off".to_string(),
    }
}

/// When it last ran, in words; nothing when it never did.
pub fn last_words(automation: &Automation) -> Option<String> {
    automation.last_run.map(|last| format!("last run {}", ago(last)))
}

/// `id  on   name · schedule · next run … · last run …`. The id comes
/// first, so that it can be handed to other commands.
pub fn automation_line(automation: &Automation) -> String {
    let mut line = format!(
        "{}  {:<4} {} · {} · {}",
        short_id(&automation.id),
        if automation.enabled { "on" } else { "off" },
        automation.name,
        schedule_words(&automation.schedule),
        next_words(automation),
    );
    if let Some(last) = last_words(automation) {
        line.push_str(&format!(" · {last}"));
    }
    line
}

#[cfg(test)]
mod tests {
    use chrono::Utc;

    use super::*;

    fn automation(id: &str, name: &str) -> Automation {
        Automation {
            id: id.into(),
            name: name.into(),
            prompt: "Tidy up".into(),
            project_dir: "/work/app".into(),
            target: None,
            profile: None,
            permission: None,
            isolation: Isolation::Auto,
            schedule: Schedule::Every { minutes: 30 },
            enabled: true,
            last_run: None,
            last_thread: None,
            next_run: None,
            reuse_thread: false,
            thread_id: None,
            effort: None,
            last_error: None,
            gate_command: None,
            quiet_if_unchanged: false,
            single_pin: false,
            follow_model: false,
            last_gate_skipped_at: None,
        }
    }

    #[test]
    fn a_length_of_time_is_read_as_minutes() {
        assert_eq!(parse_every("30m").unwrap(), 30);
        assert_eq!(parse_every(" 2H ").unwrap(), 120);
        assert_eq!(parse_every("1d").unwrap(), 1440);
        assert_eq!(parse_every("45").unwrap(), 45);
        assert_eq!(parse_every("5minutes").unwrap(), 5);
        assert!(parse_every("4m").unwrap_err().to_string().contains("every 5 minutes"));
        for odd in ["", "m", "soon", "1w", "-5m", "1.5h", "99999999999h"] {
            assert!(parse_every(odd).unwrap_err().to_string().contains("not a length of time"), "{odd}");
        }
    }

    #[test]
    fn a_time_of_day_is_read_on_the_24_hour_clock() {
        assert_eq!(parse_at("09:00").unwrap(), (9, 0));
        assert_eq!(parse_at("9:05").unwrap(), (9, 5));
        assert_eq!(parse_at(" 23:59 ").unwrap(), (23, 59));
        assert_eq!(parse_at("0:00").unwrap(), (0, 0));
        assert_eq!(parse_at("17").unwrap(), (17, 0));
        assert_eq!(parse_at("17.30").unwrap(), (17, 30));
        for odd in ["", "24:00", "9:60", "9am", "nine", "09:0:0", "+9:00", "9:", ":30", "009:00"] {
            assert!(parse_at(odd).unwrap_err().to_string().contains("not a time of day"), "{odd}");
        }
    }

    #[test]
    fn days_of_the_week_are_read_by_name_or_number() {
        let days = |text: &str| {
            let words: Vec<String> = text.split(',').map(str::to_string).collect();
            parse_days(&words)
        };
        assert_eq!(days("mon,tue").unwrap(), [1, 2]);
        assert_eq!(days("Sunday,MON,wednes").unwrap(), [1, 3, 7]);
        assert_eq!(days("fri,5,fri").unwrap(), [5], "each day once");
        assert_eq!(days("weekdays").unwrap(), [1, 2, 3, 4, 5]);
        assert_eq!(days("weekends,mon").unwrap(), [1, 6, 7]);
        assert_eq!(days("7,1").unwrap(), [1, 7]);
        assert!(parse_days(&[]).unwrap().is_empty(), "nothing means every day");
        assert!(days("daily").unwrap().is_empty());
        for odd in ["funday", "0", "8", "t", "su"] {
            assert!(days(odd).unwrap_err().to_string().contains("not a day of the week"), "{odd}");
        }
    }

    #[test]
    fn a_schedule_is_said_in_words() {
        let every = |minutes| schedule_words(&Schedule::Every { minutes });
        assert_eq!(every(30), "every 30 minutes");
        assert_eq!(every(60), "every hour");
        assert_eq!(every(120), "every 2 hours");
        assert_eq!(every(90), "every 90 minutes");
        assert_eq!(every(1440), "every day");
        assert_eq!(every(2880), "every 2 days");
        let daily = |hour, minute, days: &[u8]| {
            schedule_words(&Schedule::Daily { hour, minute, days: days.to_vec() })
        };
        assert_eq!(daily(9, 0, &[]), "at 09:00 every day");
        assert_eq!(daily(17, 5, &[1, 2, 3, 4, 5]), "at 17:05 on weekdays");
        assert_eq!(daily(8, 30, &[6, 7]), "at 08:30 at weekends");
        assert_eq!(daily(8, 30, &[1, 3, 7]), "at 08:30 on Mon, Wed, Sun");
    }

    #[test]
    fn an_automation_is_found_by_id_or_name_and_listed_on_one_line() {
        let mut second = automation("0199aaaa-bbbb-2222", "Tidy");
        second.enabled = false;
        second.last_run = Some(Utc::now());
        let mut first = automation("0199aaaa-bbbb-1111", "Morning summary");
        first.next_run = Some(Utc::now() + chrono::Duration::minutes(125));
        let all = [first, second];
        assert_eq!(find_automation(&all, "morning SUMMARY").unwrap().id, all[0].id);
        assert_eq!(find_automation(&all, "2222").unwrap().name, "Tidy");
        assert_eq!(find_automation(&all, &all[0].id).unwrap().name, "Morning summary");
        assert!(find_automation(&all, "bbbb").unwrap_err().to_string().contains("No automation"));
        assert!(find_automation(&all, "nothing").is_err());
        let twice = [all[1].clone(), all[1].clone()];
        assert!(find_automation(&twice, "tidy").unwrap_err().to_string().contains("More than one"));

        let line = automation_line(&all[0]);
        assert!(
            line.starts_with("bbb-1111  on   Morning summary · every 30 minutes · next run in 2h "),
            "{line}"
        );
        assert_eq!(
            automation_line(&all[1]),
            "bbb-2222  off  Tidy · every 30 minutes · switched off · last run just now"
        );
    }
}
