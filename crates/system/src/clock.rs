//! The time of day in the time zone of the host.

use std::time::SystemTime;

use zino_core::format::unix;

/// A moment as the clock of the host shows it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Local {
    pub year: i32,
    /// From 1.
    pub month: u8,
    pub day: u8,
    pub hour: u8,
    pub minute: u8,
}

/// `None` for a time that the C library cannot represent.
pub fn local(time: SystemTime) -> Option<Local> {
    let seconds = libc::time_t::try_from(unix(time)).ok()?;
    // SAFETY: all fields of `tm` are integers or a pointer, for which zeros are valid.
    let mut found: libc::tm = unsafe { std::mem::zeroed() };
    // SAFETY: both pointers are valid during the call.
    if unsafe { libc::localtime_r(&raw const seconds, &raw mut found) }.is_null() {
        return None;
    }
    let small = |n: libc::c_int| u8::try_from(n).ok();
    Some(Local {
        year: found.tm_year + 1900,
        month: small(found.tm_mon + 1)?,
        day: small(found.tm_mday)?,
        hour: small(found.tm_hour)?,
        minute: small(found.tm_min)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn a_time_is_within_a_day_of_utc() {
        // Noon in London, so every time zone shows the day before, the same or the next one.
        let noon = SystemTime::UNIX_EPOCH + Duration::from_secs((12 + 24 * 20_804) * 3600);
        let found = local(noon).unwrap();
        assert_eq!((found.year, found.month), (2026, 12));
        assert!((17..=19).contains(&found.day), "{found:?}");
        assert!(found.hour < 24 && found.minute < 60);
    }
}
