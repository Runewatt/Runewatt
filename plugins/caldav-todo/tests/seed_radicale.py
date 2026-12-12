"""Create only a synthetic VTODO collection on the disposable loopback test server."""
import requests

client = requests.Session()
client.trust_env = False
client.auth = ("alice", "app-secret")
base = "http://127.0.0.1:52329/alice/tasks/"
body = '''<c:mkcalendar xmlns:d="DAV:" xmlns:c="urn:ietf:params:xml:ns:caldav"><d:set><d:prop><d:displayname>Runewatt task test</d:displayname><c:supported-calendar-component-set><c:comp name="VTODO"/></c:supported-calendar-component-set></d:prop></d:set></c:mkcalendar>'''
response = client.request("MKCALENDAR", base, data=body, headers={"Content-Type": "application/xml"}, timeout=5)
if response.status_code in (405, 409):
    assert client.get(base, timeout=5).status_code == 200
else:
    assert response.status_code == 201, response.status_code
print("Disposable task collection ready.")
