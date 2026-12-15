//! The time limits of the `script` tool (docs/next/script-workspaces.md section 8): the per-call
//! `timeout_ms`, its caps, and a background job's `max_seconds`. Pure parsing and numbers; the runs
//! themselves are in script.rs (the budget) and script_ts.rs (the worker's silence watchdog).

use super::script::MAX_TIMEOUT_MS;
use serde_json::Value;

/// The most an interactive headless call may run, in milliseconds (`timeout_ms`).
pub const INTERACTIVE_MAX_MS: u64 = 120_000;

/// The most an editor or live (window) run may run, in milliseconds. Such a run holds its window's
/// turn and its drawing: the live socket waits 120 s (live.rs `CALL_TIMEOUT`) and the pen gate 25 s
/// (control.rs `CALL_WAIT`). A longer run would be discarded whenever the pen is used meanwhile, and
/// would tie the window up for minutes. So those runs keep the default and may only shorten it.
pub const SCOPED_MAX_MS: u64 = MAX_TIMEOUT_MS;

/// A background job's run time when `max_seconds` is not given, in seconds.
pub const BACKGROUND_DEFAULT_SECONDS: u64 = 120;

/// The longest a background job may run, in seconds (`max_seconds`).
pub const BACKGROUND_MAX_SECONDS: u64 = 300;

/// The run time limit an interactive headless call asks for, in milliseconds: the default when
/// `value` is absent or null, otherwise a whole number from 1 to `INTERACTIVE_MAX_MS`.
pub fn timeout_ms(value: Option<&Value>) -> Result<u64, String> {
    limited(value, MAX_TIMEOUT_MS, 1, INTERACTIVE_MAX_MS).map_err(|()| {
        format!(
            "timeout_ms must be a whole number of milliseconds from 1 to {INTERACTIVE_MAX_MS}; the default is {MAX_TIMEOUT_MS}. A longer run is a background job: background: true, with max_seconds up to {BACKGROUND_MAX_SECONDS}"
        )
    })
}

/// The run time limit an editor or live run asks for: as `timeout_ms`, but at most `SCOPED_MAX_MS`.
pub fn scoped_timeout_ms(value: Option<&Value>) -> Result<u64, String> {
    limited(value, MAX_TIMEOUT_MS, 1, SCOPED_MAX_MS).map_err(|()| {
        format!(
            "timeout_ms must be a whole number of milliseconds from 1 to {SCOPED_MAX_MS} in an editor or live run, which holds its window's turn; the default is {MAX_TIMEOUT_MS}"
        )
    })
}

/// A background job's `max_seconds`: the default when absent, otherwise a whole number from 1 to 300.
pub fn max_seconds(value: Option<&Value>) -> Result<u64, String> {
    limited(
        value,
        BACKGROUND_DEFAULT_SECONDS,
        1,
        BACKGROUND_MAX_SECONDS,
    )
    .map_err(|()| {
        format!(
            "max_seconds must be a whole number of seconds from 1 to {BACKGROUND_MAX_SECONDS}; the default is {BACKGROUND_DEFAULT_SECONDS}"
        )
    })
}

/// `default` when `value` is absent or null; otherwise a JSON integer within `min..=max`, or `Err`.
fn limited(value: Option<&Value>, default: u64, min: u64, max: u64) -> Result<u64, ()> {
    match value {
        None | Some(Value::Null) => Ok(default),
        Some(v) => match v.as_u64() {
            Some(n) if (min..=max).contains(&n) => Ok(n),
            _ => Err(()),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn an_absent_timeout_is_the_default_and_the_cap_is_inclusive() {
        assert_eq!(timeout_ms(None), Ok(MAX_TIMEOUT_MS));
        assert_eq!(timeout_ms(Some(&Value::Null)), Ok(MAX_TIMEOUT_MS));
        assert_eq!(timeout_ms(Some(&json!(1))), Ok(1));
        assert_eq!(timeout_ms(Some(&json!(120_000))), Ok(120_000));
    }

    #[test]
    fn an_out_of_range_or_odd_timeout_is_refused_not_clamped() {
        for bad in [
            json!(0),
            json!(120_001),
            json!(-5),
            json!(1.5),
            json!("20000"),
            json!(true),
        ] {
            let refused = timeout_ms(Some(&bad)).unwrap_err();
            assert!(refused.contains("from 1 to 120000"), "{bad}: {refused}");
            assert!(refused.contains("max_seconds"), "{bad}: {refused}");
        }
    }

    #[test]
    fn editor_and_live_runs_may_only_shorten_the_default() {
        assert_eq!(scoped_timeout_ms(None), Ok(MAX_TIMEOUT_MS));
        assert_eq!(scoped_timeout_ms(Some(&json!(5_000))), Ok(5_000));
        let refused = scoped_timeout_ms(Some(&json!(30_000))).unwrap_err();
        assert!(refused.contains("from 1 to 20000"), "{refused}");
        assert!(refused.contains("holds its window's turn"), "{refused}");
    }

    #[test]
    fn background_seconds_default_to_two_minutes_and_cap_at_five() {
        assert_eq!(max_seconds(None), Ok(120));
        assert_eq!(max_seconds(Some(&json!(300))), Ok(300));
        assert_eq!(max_seconds(Some(&json!(1))), Ok(1));
        for bad in [json!(0), json!(301), json!(2.5)] {
            let refused = max_seconds(Some(&bad)).unwrap_err();
            assert!(refused.contains("from 1 to 300"), "{refused}");
        }
    }
}
