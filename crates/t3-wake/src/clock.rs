use std::time::{SystemTime, UNIX_EPOCH};

pub fn now_ms() -> i64 {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX));
    #[cfg(test)]
    let now = now + SKIPPED_MS.get();
    now
}

#[cfg(test)]
thread_local! {
    static SKIPPED_MS: std::cell::Cell<i64> = const { std::cell::Cell::new(0) };
}

/// Moves this test's clock forward without waiting.
#[cfg(test)]
pub fn skip_ms(ms: i64) {
    SKIPPED_MS.set(SKIPPED_MS.get() + ms);
}

fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

fn civil_from_days(z: i64) -> (i64, i64, i64) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (yoe + era * 400 + i64::from(m <= 2), m, d)
}

/// Only the `Z` form T3 emits is accepted.
pub fn parse_iso_ms(text: &str) -> Option<i64> {
    let text = text.strip_suffix('Z')?;
    let (date, time) = text.split_once('T')?;
    let mut d = date.split('-');
    let (y, m, day) = (
        d.next()?.parse().ok()?,
        d.next()?.parse().ok()?,
        d.next()?.parse().ok()?,
    );
    let (hms, frac) = time.split_once('.').unwrap_or((time, "0"));
    let mut t = hms.split(':');
    let (h, mi, s): (i64, i64, i64) = (
        t.next()?.parse().ok()?,
        t.next()?.parse().ok()?,
        t.next()?.parse().ok()?,
    );
    let millis: i64 = format!("{frac:0<3}").get(..3)?.parse().ok()?;
    Some(((days_from_civil(y, m, day) * 24 + h) * 60 + mi) * 60_000 + s * 1_000 + millis)
}

pub fn format_iso(ms: i64) -> String {
    let (days, rem) = (ms.div_euclid(86_400_000), ms.rem_euclid(86_400_000));
    let (y, m, d) = civil_from_days(days);
    let (h, mi, s) = (rem / 3_600_000, rem / 60_000 % 60, rem / 1_000 % 60);
    format!("{y:04}-{m:02}-{d:02}T{h:02}:{mi:02}:{s:02}Z")
}

pub fn day_of(ms: i64) -> String {
    format_iso(ms)[..10].to_owned()
}

pub fn day_end_ms(day: &str) -> Option<i64> {
    Some(parse_iso_ms(&format!("{day}T00:00:00Z"))? + 86_400_000)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_and_formats_round_trip() {
        let ms = parse_iso_ms("2026-12-07T17:22:20.606Z").unwrap();
        assert_eq!(ms, 1_796_664_140_606);
        assert_eq!(format_iso(ms), "2026-12-07T17:22:20Z");
        assert_eq!(day_of(ms), "2026-12-07");
    }

    #[test]
    fn handles_leap_day_and_epoch() {
        assert_eq!(parse_iso_ms("1970-01-01T00:00:00Z"), Some(0));
        let leap = parse_iso_ms("2028-02-29T23:59:59.999Z").unwrap();
        assert_eq!(format_iso(leap), "2028-02-29T23:59:59Z");
        assert_eq!(
            day_end_ms("2028-02-29"),
            parse_iso_ms("2028-03-01T00:00:00Z")
        );
    }

    #[test]
    fn rejects_other_shapes() {
        assert_eq!(parse_iso_ms("2026-12-07 17:22:20"), None);
        assert_eq!(parse_iso_ms("nonsense"), None);
        assert_eq!(parse_iso_ms("2026-12-07T17:22:20.ab€Z"), None);
    }
}
