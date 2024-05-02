use std::fmt::Display;

use askama::{Error, Result};
use chrono::{DateTime, Duration, Utc};

// apparently these exist in nightly rust?
const SECOND: i64 = 1;
const MINUTE: i64 = SECOND * 60;
const HOUR: i64 = MINUTE * 60;
const DAY: i64 = HOUR * 24;
const WEEK: i64 = DAY * 7;
const MONTH: i64 = DAY * 30;
const YEAR: i64 = DAY * 356;

fn pluralize(value: i64) -> String {
    match value {
        1 => String::new(),
        _ => String::from("s"),
    }
}

// convert number of a seconds into a friendly string, e.g.
// recently, 1s ago, 1m ago, 1h ago, 1d ago, 1mo ago, 1y ago
fn friendly(seconds: i64) -> String {
    let now = Utc::now();
    let seconds = now.timestamp() - seconds;
    let message: String;
    if seconds == 0 {
        message = "recently".to_string();
    } else if seconds < MINUTE {
        message = format!("{} second{} ago", seconds, pluralize(seconds));
    } else if seconds < HOUR {
        message = format!(
            "{} minute{} ago",
            seconds / MINUTE,
            pluralize(seconds / MINUTE),
        )
    } else if seconds < DAY {
        message = format!("{} hour{} ago", seconds / HOUR, pluralize(seconds / HOUR),)
    } else if seconds < WEEK {
        message = format!("{} day{} ago", seconds / DAY, pluralize(seconds / DAY),)
    } else if seconds < MONTH {
        message = format!("{} week{} ago", seconds / WEEK, pluralize(seconds / WEEK),)
    } else if seconds < YEAR {
        message = format!(
            "{} month{} ago",
            seconds / MONTH,
            pluralize(seconds / MONTH),
        )
    } else {
        message = format!("{} year{} ago", seconds / YEAR, pluralize(seconds / YEAR),)
    }
    message
}

fn get_i64<T: Display>(s: T) -> Result<i64> {
    let seconds: i64 = s
        .to_string()
        .parse()
        .map_err(|e| Error::Custom(Box::new(e)))?;
    Ok(seconds)
}

pub fn timestamp<T: Display>(s: T) -> Result<String> {
    let seconds = get_i64(s)?;
    match DateTime::from_timestamp(seconds, 0) {
        Some(timestamp) => Ok(timestamp.to_rfc3339()),
        None => Ok(String::from("?")),
    }
}

pub fn friendly_time<T: Display>(s: T) -> Result<String> {
    let seconds = get_i64(s)?;
    if seconds > 0 {
        match DateTime::from_timestamp(seconds, 0) {
            Some(timestamp) => Ok(friendly(timestamp.timestamp())),
            None => Ok(String::from("?")),
        }
    } else {
        Ok(String::from("?"))
    }
}

pub fn friendly_duration<T: Display>(s: T) -> Result<String> {
    let seconds = get_i64(s)?;
    match Duration::try_seconds(seconds) {
        Some(duration) => Ok(duration.to_string()),
        None => Ok(String::from("?")),
    }
}

pub fn duration_between<T: Display>(start: T, end: T) -> Result<String> {
    let start_time = DateTime::from_timestamp(get_i64(start)?, 0).unwrap();
    let end_time = DateTime::from_timestamp(get_i64(end)?, 0).unwrap();
    let duration = end_time.signed_duration_since(start_time);
    Ok(format!("{}s", duration.num_seconds()))
}

pub fn pretty_exit_code<T: Display>(code_str: T) -> Result<String> {
    let exit_code = get_i64(code_str)?;
    if exit_code == 0 {
        Ok(String::from(
            r#"<span class="badge" style="background-color: DarkGreen">Success</span>"#,
        ))
    } else {
        Ok(format!(
            r#"<span class="badge" style="background-color: DarkRed">Failure:{}</span>"#,
            exit_code,
        ))
    }
}

pub fn pretty_status<T: Display>(status: T) -> Result<String> {
    match status.to_string().as_str() {
        "Running" => Ok(
            r#"<span class="badge" style="background-color: DarkGreen">Running</span>"#.to_string(),
        ),
        "Ready" => Ok(
            r#"<span class="badge" style="background-color: DarkBlue">Ready</span>"#.to_string(),
        ),
        "Idle" => {
            Ok(r#"<span class="badge" style="background-color: DarkGray">Idle</span>"#.to_string())
        }
        status => Ok(format!(r#"<span class="badge">{}</span>"#, status)),
    }
}

pub fn thread_status<T: Display>(status: T) -> Result<String> {
    match status.to_string().as_str() {
        "Busy" => Ok(
            r#"<span class="badge" style="background-color: DarkBlue">Busy</span>"#.to_string(),
        ),
        "Idle" => Ok(
            r#"<span class="badge" style="background-color: DarkGray">Idle</span>"#.to_string(),
        ),
        status => Ok(format!(r#"<span class="badge">{}</span>"#, status)),
    }
}
