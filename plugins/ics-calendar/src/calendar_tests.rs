use super::*;

const DST: &str = include_str!("../tests/fixtures/dst.ics");
const ALL_DAY: &str = include_str!("../tests/fixtures/all-day.ics");
const OVERRIDES: &str = include_str!("../tests/fixtures/overrides.ics");

fn at(s: &str) -> DateTime<Utc> {
    DateTime::parse_from_rfc3339(s).unwrap().with_timezone(&Utc)
}

fn read(feed: &Feed, zone: Tz, start: &str, end: &str) -> Result<Vec<Event>, String> {
    let mut budget = READ_BUDGET;
    feed.events(zone, at(start), at(end), &mut budget)
}

/// (summary, start, end) of each event.
fn spans(events: &[Event]) -> Vec<(String, String, String)> {
    events.iter().map(|e| (e.summary.clone(), e.start.clone(), e.end.clone())).collect()
}

fn s(summary: &str, start: &str, end: &str) -> (String, String, String) {
    (summary.into(), start.into(), end.into())
}

fn ical(events: &str) -> String {
    format!("BEGIN:VCALENDAR\r\nVERSION:2.0\r\n{events}END:VCALENDAR\r\n")
}

#[test]
fn recurring_times_follow_daylight_saving_and_zone_definitions() {
    let feed = Feed::parse(DST).unwrap();
    assert_eq!(feed.stats, Stats { events: 6, ..Default::default() });
    let chicago = chrono_tz::America::Chicago;
    let march = read(&feed, chicago, "2026-03-01T00:00:00Z", "2026-03-31T00:00:00Z").unwrap();
    assert_eq!(
        spans(&march),
        [
            s("Standup", "2026-03-02T14:00:00+00:00", "2026-03-02T14:15:00+00:00"),
            s("Night job", "2026-03-07T07:30:00+00:00", "2026-03-07T08:00:00+00:00"),
            // 02:30 doesn't exist on March 8; it's read with the offset before the gap.
            s("Night job", "2026-03-08T07:30:00+00:00", "2026-03-08T08:00:00+00:00"),
            s("Night job", "2026-03-09T06:30:00+00:00", "2026-03-09T07:00:00+00:00"),
            s("Standup", "2026-03-09T13:00:00+00:00", "2026-03-09T13:15:00+00:00"),
            s("Standup", "2026-03-16T13:00:00+00:00", "2026-03-16T13:15:00+00:00"),
        ]
    );
    assert_eq!(march[4].recurrence_id, "2026-03-09T13:00:00+00:00");
    assert_eq!(march[4].uid, "standup@example.com");
    assert_eq!(march[4].time_zone, "America/Chicago");
    let july = read(&feed, chicago, "2026-07-01T00:00:00Z", "2026-07-02T00:00:00Z").unwrap();
    assert_eq!(
        spans(&july),
        [
            s("UTC call", "2026-07-01T12:00:00+00:00", "2026-07-01T12:30:00+00:00"),
            // Floating times are the calendar's wall time.
            s("Floating breakfast", "2026-07-01T13:00:00+00:00", "2026-07-01T14:00:00+00:00"),
            // A Windows zone name.
            s("Windows zone", "2026-07-01T17:00:00+00:00", "2026-07-01T18:00:00+00:00"),
        ]
    );
    // A feed-defined zone: 01:30 happens twice on November 1, the first is meant.
    let november = read(&feed, chicago, "2026-11-01T00:00:00Z", "2026-11-02T00:00:00Z").unwrap();
    assert_eq!(
        spans(&november),
        [s("Overnight in the office zone", "2026-11-01T06:30:00+00:00", "2026-11-01T08:30:00+00:00")]
    );
    // The same feed read for a home in another zone moves only floating times.
    let paris = read(&feed, chrono_tz::Europe::Paris, "2026-07-01T00:00:00Z", "2026-07-02T00:00:00Z").unwrap();
    assert_eq!(paris[0].start, "2026-07-01T06:00:00+00:00");
    assert_eq!(paris[0].summary, "Floating breakfast");
}

#[test]
fn all_day_events_span_whole_days() {
    let feed = Feed::parse(ALL_DAY).unwrap();
    let chicago = chrono_tz::America::Chicago;
    let july = read(&feed, chicago, "2026-07-01T05:00:00Z", "2026-08-01T05:00:00Z").unwrap();
    assert_eq!(
        spans(&july),
        [
            s("Bins", "2026-07-01", "2026-07-02"),
            s("Holiday", "2026-07-04", "2026-07-05"),
            s("Beach trip", "2026-07-10", "2026-07-13"),
            s("Bins", "2026-07-15", "2026-07-16"),
            s("Conference", "2026-07-20", "2026-07-23"),
            s("Bins", "2026-07-29", "2026-07-30"),
        ]
    );
    assert_eq!(july[0].transparency.as_deref(), Some("transparent"));
    assert_eq!(july[1].transparency, None);
    assert_eq!(july[3].recurrence_id, "2026-07-15");
    // Midway through a multi-day event, it's still current.
    let midway = read(&feed, chicago, "2026-07-11T17:00:00Z", "2026-07-11T17:00:01Z").unwrap();
    assert_eq!(spans(&midway), [s("Beach trip", "2026-07-10", "2026-07-13")]);
    // Its last day ends at midnight in the calendar's zone, not UTC.
    assert!(read(&feed, chicago, "2026-07-13T05:00:00Z", "2026-07-13T06:00:00Z").unwrap().is_empty());
    assert_eq!(read(&feed, chicago, "2026-07-13T04:00:00Z", "2026-07-13T06:00:00Z").unwrap().len(), 1);
    let leap = read(&feed, chicago, "2027-01-01T00:00:00Z", "2028-12-31T00:00:00Z").unwrap();
    let birthdays: Vec<_> = leap.iter().filter(|e| e.uid == "birthday").map(|e| e.start.as_str()).collect();
    assert_eq!(birthdays, ["2028-02-29"]);
}

#[test]
fn exdates_rdates_overrides_and_cancellations() {
    let feed = Feed::parse(OVERRIDES).unwrap();
    let events = read(&feed, chrono_tz::UTC, "2026-01-01T00:00:00Z", "2026-03-01T00:00:00Z").unwrap();
    assert_eq!(
        spans(&events),
        [
            s("Yoga, beginners", "2026-01-05T17:00:00+00:00", "2026-01-05T18:00:00+00:00"),
            s("Yoga, beginners", "2026-01-07T17:00:00+00:00", "2026-01-07T18:00:00+00:00"),
            s("No identity", "2026-01-15T12:00:00+00:00", "2026-01-15T13:00:00+00:00"),
            s("Yoga (moved)", "2026-01-20T18:00:00+00:00", "2026-01-20T19:00:00+00:00"),
            s("Yoga, beginners", "2026-02-02T17:00:00+00:00", "2026-02-02T18:00:00+00:00"),
        ]
    );
    let first = &events[0];
    assert_eq!(first.description, "Bring a mat\nand water; towels too");
    assert_eq!(first.location, "Studio");
    assert_eq!(events[3].uid, "yoga");
    assert_eq!(events[3].recurrence_id, "2026-01-19T17:00:00+00:00");
    assert!(events[2].uid.starts_with("generated-"));
    // Identities stay the same across reads.
    let again = read(&feed, chrono_tz::UTC, "2026-01-15T00:00:00Z", "2026-01-16T00:00:00Z").unwrap();
    assert_eq!(again[0].uid, events[2].uid);
    // A moved occurrence appears where it moved to, even when its original slot is outside the range.
    let moved = read(&feed, chrono_tz::UTC, "2026-01-20T00:00:00Z", "2026-01-21T00:00:00Z").unwrap();
    assert_eq!(spans(&moved), [s("Yoga (moved)", "2026-01-20T18:00:00+00:00", "2026-01-20T19:00:00+00:00")]);
    assert!(read(&feed, chrono_tz::UTC, "2026-01-19T00:00:00Z", "2026-01-20T00:00:00Z").unwrap().is_empty());
}

#[test]
fn all_day_series_accept_overrides_written_as_dates_or_times() {
    let feed = Feed::parse(&ical(
        "BEGIN:VEVENT\r\nUID:a\r\nDTSTART;VALUE=DATE:20260101\r\nRRULE:FREQ=DAILY;COUNT=4\r\nEXDATE:20260102T000000\r\nSUMMARY:Day\r\nEND:VEVENT\r\nBEGIN:VEVENT\r\nUID:a\r\nRECURRENCE-ID;VALUE=DATE:20260103\r\nDTSTART;VALUE=DATE:20260110\r\nSUMMARY:Moved day\r\nEND:VEVENT\r\n",
    ))
    .unwrap();
    let events = read(&feed, chrono_tz::UTC, "2026-01-01T00:00:00Z", "2026-02-01T00:00:00Z").unwrap();
    assert_eq!(
        spans(&events),
        [
            s("Day", "2026-01-01", "2026-01-02"),
            s("Day", "2026-01-04", "2026-01-05"),
            s("Moved day", "2026-01-10", "2026-01-11")
        ]
    );
}

#[test]
fn unreadable_events_are_counted_not_fatal() {
    let feed = Feed::parse(&ical(concat!(
        "BEGIN:VEVENT\r\nUID:zone\r\nDTSTART;TZID=Mars/Olympus_Mons:20260101T090000\r\nSUMMARY:Unknown zone\r\nEND:VEVENT\r\n",
        "BEGIN:VEVENT\r\nUID:hourly\r\nDTSTART:20260101T090000Z\r\nRRULE:FREQ=HOURLY\r\nSUMMARY:Hourly\r\nEND:VEVENT\r\n",
        "BEGIN:VEVENT\r\nUID:bad\r\nDTSTART:yesterday\r\nSUMMARY:Bad start\r\nEND:VEVENT\r\n",
        "BEGIN:VEVENT\r\nUID:nostart\r\nSUMMARY:No start\r\nEND:VEVENT\r\n",
        "BEGIN:VEVENT\r\nUID:dup\r\nDTSTART:20260101T100000Z\r\nSUMMARY:First\r\nEND:VEVENT\r\n",
        "BEGIN:VEVENT\r\nUID:dup\r\nDTSTART:20260101T110000Z\r\nSUMMARY:Second\r\nEND:VEVENT\r\n",
        "BEGIN:VEVENT\r\nUID:lenient\r\nDTSTART:20260101T120000Z\r\nDTEND:20260101T110000Z\r\nSUMMARY:Ends before it starts \\: odd\\\r\nEND:VEVENT\r\n",
    )))
    .unwrap();
    assert_eq!(feed.stats, Stats { events: 3, unreadable: 2, unknown_zones: 1, unsupported_rules: 1, duplicates: 1 });
    let events = read(&feed, chrono_tz::UTC, "2026-01-01T00:00:00Z", "2026-01-02T00:00:00Z").unwrap();
    assert_eq!(
        spans(&events),
        [
            s("Hourly", "2026-01-01T09:00:00+00:00", "2026-01-01T09:00:00+00:00"),
            s("First", "2026-01-01T10:00:00+00:00", "2026-01-01T10:00:00+00:00"),
            s("Ends before it starts : odd", "2026-01-01T12:00:00+00:00", "2026-01-01T12:00:00+00:00"),
        ]
    );
}

#[test]
fn hostile_rules_fail_clearly_instead_of_truncating() {
    // Never matches and must count from year 1. One such rule is slow but bounded; a few
    // of them use up the read's budget, shared across every event.
    let never = |n: usize| {
        (0..n)
            .map(|i| format!("BEGIN:VEVENT\r\nUID:{i}\r\nDTSTART:00010101T000000Z\r\nRRULE:FREQ=DAILY;COUNT=999999;BYMONTH=2;BYMONTHDAY=30\r\nSUMMARY:Never\r\nEND:VEVENT\r\n"))
            .collect::<String>()
    };
    let feed = Feed::parse(&ical(&never(1))).unwrap();
    assert!(read(&feed, chrono_tz::UTC, "2026-01-01T00:00:00Z", "2026-02-01T00:00:00Z").unwrap().is_empty());
    let feed = Feed::parse(&ical(&never(5))).unwrap();
    assert!(
        read(&feed, chrono_tz::UTC, "2026-01-01T00:00:00Z", "2026-02-01T00:00:00Z")
            .unwrap_err()
            .contains("too complex")
    );
    // Every 15 minutes for a month is more than one read returns.
    let feed = Feed::parse(&ical(
        "BEGIN:VEVENT\r\nUID:b\r\nDTSTART:20260101T000000Z\r\nRRULE:FREQ=DAILY;BYHOUR=0,1,2,3,4,5,6,7,8,9,10,11,12,13,14,15,16,17,18,19,20,21,22,23;BYMINUTE=0,15,30,45\r\nSUMMARY:Often\r\nEND:VEVENT\r\n",
    ))
    .unwrap();
    assert!(
        read(&feed, chrono_tz::UTC, "2026-01-01T00:00:00Z", "2026-02-01T00:00:00Z")
            .unwrap_err()
            .contains("More than 2000")
    );
    assert_eq!(read(&feed, chrono_tz::UTC, "2026-01-01T00:00:00Z", "2026-01-02T00:00:00Z").unwrap().len(), 96);
    // Many plain events in range are refused the same way.
    let many: String = (0..2001)
        .map(|i| {
            format!("BEGIN:VEVENT\r\nUID:{i}\r\nDTSTART:20260101T{:02}{:02}00Z\r\nEND:VEVENT\r\n", i / 60 % 24, i % 60)
        })
        .collect();
    let feed = Feed::parse(&ical(&many)).unwrap();
    assert!(
        read(&feed, chrono_tz::UTC, "2026-01-01T00:00:00Z", "2026-01-02T00:00:00Z")
            .unwrap_err()
            .contains("More than 2000")
    );
    // A long-running daily series read years later skips ahead instead of walking every day.
    let feed = Feed::parse(&ical(
        "BEGIN:VEVENT\r\nUID:c\r\nDTSTART:19000101T080000Z\r\nRRULE:FREQ=DAILY\r\nSUMMARY:Daily\r\nEND:VEVENT\r\n",
    ))
    .unwrap();
    let mut budget = 1000;
    let events =
        feed.events(chrono_tz::UTC, at("2026-01-01T00:00:00Z"), at("2026-01-08T00:00:00Z"), &mut budget).unwrap();
    assert_eq!(events.len(), 7);
}

/// The feed the plugin harness test serves, checked here where it runs natively.
#[test]
fn harness_feed_expands_as_the_integration_test_expects() {
    let feed = Feed::parse(&ical(
        "BEGIN:VEVENT\r\nUID:standup\r\nSUMMARY:Standup\r\n\
DTSTART;TZID=America/New_York:20251229T090000\r\nDTEND;TZID=America/New_York:20251229T091500\r\n\
RRULE:FREQ=WEEKLY;BYDAY=MO,WE,FR\r\nEXDATE;TZID=America/New_York:20260107T090000\r\nEND:VEVENT\r\n\
BEGIN:VEVENT\r\nUID:standup\r\nRECURRENCE-ID;TZID=America/New_York:20260105T090000\r\n\
SUMMARY:Standup (moved)\r\nDTSTART;TZID=America/New_York:20260105T110000\r\nDURATION:PT15M\r\nEND:VEVENT\r\n\
BEGIN:VEVENT\r\nUID:holiday\r\nSUMMARY:Holiday\\, family\r\n\
DTSTART;VALUE=DATE:20260101\r\nDTEND;VALUE=DATE:20260102\r\nTRANSP:TRANSPARENT\r\nEND:VEVENT\r\n\
BEGIN:VEVENT\r\nUID:gone\r\nSUMMARY:Cancelled\r\nSTATUS:CANCELLED\r\n\
DTSTART:20260103T120000Z\r\nDURATION:PT1H\r\nEND:VEVENT\r\n",
    ))
    .unwrap();
    assert_eq!(feed.stats, Stats { events: 3, ..Default::default() });
    let ny = chrono_tz::America::New_York;
    let events = read(&feed, ny, "2026-01-01T00:00:00Z", "2026-01-10T00:00:00Z").unwrap();
    assert_eq!(
        spans(&events),
        [
            s("Holiday, family", "2026-01-01", "2026-01-02"),
            s("Standup", "2026-01-02T14:00:00+00:00", "2026-01-02T14:15:00+00:00"),
            s("Standup (moved)", "2026-01-05T16:00:00+00:00", "2026-01-05T16:15:00+00:00"),
            s("Standup", "2026-01-09T14:00:00+00:00", "2026-01-09T14:15:00+00:00"),
        ]
    );
    assert_eq!(events[0].transparency.as_deref(), Some("transparent"));
    assert_eq!(events[2].recurrence_id, "2026-01-05T14:00:00+00:00");
    // The preview window starting at the harness clock shows the holiday first.
    let preview = read(&feed, ny, "2025-12-31T23:59:59Z", "2026-01-08T00:00:00Z").unwrap();
    assert_eq!(preview[0].summary, "Holiday, family");
}
