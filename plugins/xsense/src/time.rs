//! UTC date formats the X-Sense cloud and AWS want, from Unix milliseconds.

const DAYS: [&str; 7] = ["Thu", "Fri", "Sat", "Sun", "Mon", "Tue", "Wed"];
const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];

pub struct Utc {
    pub year: i64,
    pub month: u32,
    pub day: u32,
    pub hour: u32,
    pub minute: u32,
    pub second: u32,
    days: i64,
}

/// Days since 1970-01-01 for a proleptic Gregorian date.
pub fn days_from_civil(year: i64, month: u32, day: u32) -> i64 {
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let m = month as i64;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + day as i64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

pub fn utc(ms: u64) -> Utc {
    let secs = (ms / 1000) as i64;
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let month = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let year = yoe + era * 400 + i64::from(month <= 2);
    Utc { year, month, day, hour: (rem / 3600) as u32, minute: (rem / 60 % 60) as u32, second: (rem % 60) as u32, days }
}

impl Utc {
    /// `20261214T093005Z`, the SigV4 request time.
    pub fn amz(&self) -> String {
        format!("{}T{:02}{:02}{:02}Z", self.date(), self.hour, self.minute, self.second)
    }
    /// `20261214`, the SigV4 credential scope date.
    pub fn date(&self) -> String {
        format!("{:04}{:02}{:02}", self.year, self.month, self.day)
    }
    /// `20261214093005`, the time X-Sense commands carry.
    pub fn compact(&self) -> String {
        format!("{}{:02}{:02}{:02}", self.date(), self.hour, self.minute, self.second)
    }
    /// `Mon Dec 14 09:30:05 UTC 2026` (day of month not zero-padded), the SRP claim time.
    pub fn cognito(&self) -> String {
        format!(
            "{} {} {} {:02}:{:02}:{:02} UTC {}",
            DAYS[self.days.rem_euclid(7) as usize],
            MONTHS[self.month as usize - 1],
            self.day,
            self.hour,
            self.minute,
            self.second,
            self.year
        )
    }
}

/// `2026-12-14 10:30:05+0000` (or `Z`, `+00:00`, a `T` separator) to Unix milliseconds.
pub fn parse_expiration(s: &str) -> Option<u64> {
    let s = s.trim();
    let num = |a: usize, b: usize| s.get(a..b).and_then(|v| v.parse::<i64>().ok());
    let (year, month, day) = (num(0, 4)?, num(5, 7)?, num(8, 10)?);
    let (hour, minute, second) = (num(11, 13)?, num(14, 16)?, num(17, 19)?);
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) || hour > 23 || minute > 59 || second > 60 {
        return None;
    }
    let mut rest = s.get(19..)?;
    if let Some(r) = rest.strip_prefix('.') {
        rest = r.trim_start_matches(|c: char| c.is_ascii_digit());
    }
    let offset = match rest {
        "" | "Z" | "z" => 0,
        _ => {
            let sign = match rest.as_bytes()[0] {
                b'+' => 1,
                b'-' => -1,
                _ => return None,
            };
            let digits: String = rest[1..].chars().filter(|c| *c != ':').collect();
            if digits.len() != 4 {
                return None;
            }
            let h: i64 = digits[..2].parse().ok()?;
            let m: i64 = digits[2..].parse().ok()?;
            sign * (h * 3600 + m * 60)
        }
    };
    let secs = days_from_civil(year, month as u32, day as u32) * 86_400 + hour * 3600 + minute * 60 + second - offset;
    u64::try_from(secs).ok().map(|s| s * 1000)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats() {
        // 2026-11-29 17:05:09 UTC was a Sunday.
        let ms = (days_from_civil(2026, 11, 29) * 86_400 + 17 * 3600 + 5 * 60 + 9) as u64 * 1000;
        let t = utc(ms);
        assert_eq!(t.cognito(), "Sun Nov 29 17:05:09 UTC 2026");
        assert_eq!(t.amz(), "20261129T170509Z");
        assert_eq!(t.compact(), "20261129170509");
        assert_eq!(utc(0).cognito(), "Thu Jan 1 00:00:00 UTC 1970");
        assert_eq!(parse_expiration("2026-11-29 18:05:09+0100"), Some(ms));
        assert_eq!(parse_expiration("2026-11-29T17:05:09Z"), Some(ms));
        assert_eq!(parse_expiration("yesterday"), None);
    }
}
