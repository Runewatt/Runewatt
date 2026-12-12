"""Seed only a disposable loopback Radicale with the documented synthetic test account.

Run using a test venv with requests and Radicale 3.9.0 installed. The server must already
listen on 127.0.0.1:52329 with alice / app-secret. No personal calendar is accessed.
"""
import requests

base = "http://127.0.0.1:52329/alice/work/"
client = requests.Session()
client.trust_env = False
client.auth = ("alice", "app-secret")
body = """<c:mkcalendar xmlns:d="DAV:" xmlns:c="urn:ietf:params:xml:ns:caldav"><d:set><d:prop><d:displayname>Runewatt recurrence test</d:displayname><c:supported-calendar-component-set><c:comp name="VEVENT"/></c:supported-calendar-component-set></d:prop></d:set></c:mkcalendar>"""
response = client.request("MKCALENDAR", base, data=body, headers={"Content-Type": "application/xml"}, timeout=5)
if response.status_code in (405, 409):
    # Repeating the check reuses only this fixed disposable collection.
    assert client.get(base, timeout=5).status_code == 200
else:
    assert response.status_code == 201, response.status_code
ical = """BEGIN:VCALENDAR
VERSION:2.0
PRODID:-//Runewatt protocol check//EN
BEGIN:VTIMEZONE
TZID:America/New_York
BEGIN:DAYLIGHT
DTSTART:20070311T020000
TZOFFSETFROM:-0500
TZOFFSETTO:-0400
RRULE:FREQ=YEARLY;BYMONTH=3;BYDAY=2SU
END:DAYLIGHT
BEGIN:STANDARD
DTSTART:20071104T020000
TZOFFSETFROM:-0400
TZOFFSETTO:-0500
RRULE:FREQ=YEARLY;BYMONTH=11;BYDAY=1SU
END:STANDARD
END:VTIMEZONE
BEGIN:VEVENT
UID:recurrence-test
DTSTAMP:20260101T000000Z
SUMMARY:Daily meeting
DTSTART;TZID=America/New_York:20260306T090000
DTEND;TZID=America/New_York:20260306T100000
RRULE:FREQ=DAILY;COUNT=5
EXDATE;TZID=America/New_York:20260307T090000
END:VEVENT
BEGIN:VEVENT
UID:recurrence-test
DTSTAMP:20260101T000000Z
SUMMARY:Moved meeting
RECURRENCE-ID;TZID=America/New_York:20260308T090000
DTSTART;TZID=America/New_York:20260308T110000
DTEND;TZID=America/New_York:20260308T120000
END:VEVENT
END:VCALENDAR
""".replace("\n", "\r\n")
response = client.put(base + "recurrence.ics", data=ical, headers={"Content-Type": "text/calendar"}, timeout=5)
response.raise_for_status()
print("Seeded the disposable Radicale recurrence fixture.")
