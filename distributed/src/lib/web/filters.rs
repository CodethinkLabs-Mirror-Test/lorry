use std::fmt::Display;

use askama::{Error, Result};
use chrono::{DateTime, Duration};

fn get_i64<T: Display>(s: T) -> Result<i64> {
    s.to_string()
        .parse()
        .map_err(|e| Error::Custom(Box::new(e)))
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
    match DateTime::from_timestamp(seconds, 0) {
        Some(timestamp) => Ok(timestamp.format("%d/%m/%Y %H:%M").to_string()),
        None => Ok(String::from("?")),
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
