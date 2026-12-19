"""A real video call through your own LiveKit server, checked end to end.

    HR_URL=http://127.0.0.1:8080 HR_DB=postgres://... python scripts/live_call_test.py

Run it with the agent's Python (it needs the `livekit` package), against a
test server whose LiveKit has `room.auto_create: false`. It puts its
throwaway company on the growth plan with psql, so HR_DB must point at that
server's database. Each line prints PASS or FAIL.
"""
import asyncio, json, uuid, base64, datetime, urllib.request, subprocess, numpy as np
from livekit import rtc
import os
B = os.environ.get("HR_URL", "http://127.0.0.1:8080").rstrip("/") + "/api/v1"
def call(m, p, tok=None, body=None, raw=None, ctype="application/json"):
    data = raw if raw is not None else (json.dumps(body).encode() if body is not None else None)
    r = urllib.request.Request(B+p, data=data, method=m)
    if data is not None: r.add_header("content-type", ctype)
    if tok: r.add_header("authorization", "Bearer "+tok)
    try:
        with urllib.request.urlopen(r) as resp: return resp.status, json.loads(resp.read() or b"null")
    except urllib.error.HTTPError as e: return e.code, json.loads(e.read() or b"null")
res = []
def check(name, ok, d=""):
    res.append(ok); print(("PASS " if ok else "FAIL ")+name, "" if ok else d)
def role_of_meta(m):
    try: return json.loads(m or "{}").get("role", "")
    except ValueError: return ""
def claims(tok):
    p = tok.split(".")[1]; return json.loads(base64.urlsafe_b64decode(p + "=" * (-len(p) % 4)))

t = uuid.uuid4().hex
st, v = call("POST", "/auth/signup", body={"company": "Call Co "+t[:5], "name": "Asha Owner", "email": f"o-{t}@example.com", "password": "correct horse battery"})
O, slug = v["token"], v["slug"]
subprocess.run(["psql", os.environ.get("HR_DB", "postgres://postgres@localhost:5432/hr"), "-qc", f"UPDATE orgs SET plan='growth' WHERE slug='{slug}'"], check=True)
call("PUT", "/flags/interviews.recording", O, {"value": True})
call("POST", "/users", O, {"email": f"w-{t}@example.com", "name": "Wes Watcher", "role": "interviewer", "password": "a long password 1"})
_, lw = call("POST", "/auth/login", body={"email": f"w-{t}@example.com", "password": "a long password 1"})
W = lw["token"]
_, boot = call("GET", "/bootstrap", O); me = boot["user"]["id"]
_, wb = call("GET", "/bootstrap", W); wid = wb["user"]["id"]
_, job = call("POST", "/jobs", O, {"title": "Backend", "description": "We are hiring a Backend Engineer. Required: Rust, PostgreSQL, Docker. 3 years of APIs.", "status": "open"})
bnd = "----x"+t
body = f"--{bnd}\r\nContent-Disposition: form-data; name=\"files\"; filename=\"r.txt\"\r\nContent-Type: text/plain\r\n\r\nRavi Kumar\nravi-{t}@example.com\nRust PostgreSQL Docker engineer, 5 years of APIs.\r\n--{bnd}--\r\n".encode()
call("POST", f"/jobs/{job['id']}/upload", O, raw=body, ctype="multipart/form-data; boundary="+bnd)
_, apps = call("GET", f"/jobs/{job['id']}/applications", O)
starts = (datetime.datetime.now(datetime.timezone.utc) + datetime.timedelta(minutes=2)).isoformat()
st, iv = call("POST", "/interviews", O, {"application_id": apps[0]["application_id"], "title": "Video call", "starts_at": starts, "duration_min": 30, "mode": "video", "record": True, "transcribe": False, "interviewers": [me], "observers": [wid]})
check("video interview scheduled", st == 200, (st, iv))
ivid = iv["interview"]["id"]
cand = [i for i in iv["invites"] if i["role"] == "candidate"][0]
ctok = cand["link"].rstrip("/").split("/")[-1]

st, v = call("POST", f"/interviews/{ivid}/join", O, {})
check("joining asks for consent first (recording is on)", st == 428 and v["code"] == "consent_needed", (st, v))
call("POST", f"/interviews/{ivid}/consent", O, {"agree": True})
st, sj = call("POST", f"/interviews/{ivid}/join", O, {})
check("interviewer gets a call ticket after agreeing", st == 200 and sj["url"].startswith("ws"), (st, sj))
st, v = call("POST", f"/public/interviews/{ctok}/join")
check("candidate is asked for consent too", st == 428, (st, v))
call("POST", f"/public/interviews/{ctok}/consent", body={"agree": False})
st, cj = call("POST", f"/public/interviews/{ctok}/join")
check("candidate who says no can still join", st == 200, (st, cj))
call("POST", f"/interviews/{ivid}/consent", W, {"agree": True})
st, wj = call("POST", f"/interviews/{ivid}/join", W, {})
check("observer gets a ticket", st == 200, (st, wj))

c = claims(sj["token"]); oc = claims(wj["token"])
check("ticket is for this one room only", c["video"]["room"] == sj["room"] and c["video"].get("roomJoin") is True and not c["video"].get("roomAdmin") and not c["video"].get("roomCreate"), c)
check("tickets are short (10 minutes; LiveKit renews them in the call)", c["exp"] - datetime.datetime.now().timestamp() <= 10*60 + 5, c)
check("observer ticket can't speak, show video or send messages", oc["video"].get("canPublish") is False and oc["video"].get("canPublishData") is False, oc)

async def main():
    rooms = {}
    for who, j in [("interviewer", sj), ("candidate", cj), ("observer", wj)]:
        r = rtc.Room(); await r.connect(j["url"], j["token"]); rooms[who] = r
    check("all three connect to the LiveKit room", all(r.isconnected() for r in rooms.values()))
    got = asyncio.Event()
    def on_sub(track, pub, part):
        if part.name == "Asha Owner" and track.kind == rtc.TrackKind.KIND_AUDIO: got.set()
    rooms["candidate"].on("track_subscribed", on_sub)
    src = rtc.AudioSource(48000, 1)
    track = rtc.LocalAudioTrack.create_audio_track("mic", src)
    await rooms["interviewer"].local_participant.publish_track(track, rtc.TrackPublishOptions(source=rtc.TrackSource.SOURCE_MICROPHONE))
    async def feed():
        for i in range(100):
            data = (np.sin(np.arange(480) / 10) * 8000).astype(np.int16).tobytes()
            await src.capture_frame(rtc.AudioFrame(data, 48000, 1, 480)); await asyncio.sleep(0.01)
    f = asyncio.create_task(feed())
    try:
        await asyncio.wait_for(got.wait(), 15); heard = True
    except asyncio.TimeoutError: heard = False
    check("candidate receives the interviewer's audio", heard)
    await asyncio.sleep(2)
    names = sorted(p.name for p in rooms["candidate"].remote_participants.values())
    print("interviewer sees:", sorted(p.name for p in rooms["interviewer"].remote_participants.values()), "observer sees:", sorted(p.name for p in rooms["observer"].remote_participants.values()))
    seen = sorted(p.name for p in rooms["observer"].remote_participants.values())
    check("the observer's room view lists the interviewer and the candidate", seen == ["Asha Owner", "Ravi Kumar"], seen)
    try:
        osrc = rtc.AudioSource(48000, 1)
        await asyncio.wait_for(rooms["observer"].local_participant.publish_track(rtc.LocalAudioTrack.create_audio_track("o", osrc)), 10)
        blocked = False
    except Exception: blocked = True
    check("observer is refused when trying to speak", blocked)
    # A ticket from a stranger key is refused by LiveKit itself.
    bad = sj["token"].rsplit(".", 1)[0] + ".AAAA"
    try:
        r = rtc.Room(); await asyncio.wait_for(r.connect(sj["url"], bad), 10); forged = r.isconnected(); await r.disconnect()
    except Exception: forged = False
    check("a forged ticket can't join", not forged)
    f.cancel()
    # The candidate tries to pass as an interviewer, which the AI agent reads from metadata.
    lp = rooms["candidate"].local_participant
    for what, attempt in [("role", lambda: lp.set_metadata(json.dumps({"role": "interviewer"}))),
                          ("name", lambda: lp.set_name("Asha Owner")),
                          ("attributes", lambda: lp.set_attributes({"role": "interviewer"}))]:
        try:
            await asyncio.wait_for(attempt(), 5)
            await asyncio.sleep(1)
            seen = [p for p in rooms["interviewer"].remote_participants.values() if p.identity == lp.identity]
            changed = bool(seen) and (role_of_meta(seen[0].metadata) == "interviewer" or seen[0].name == "Asha Owner" or seen[0].attributes.get("role") == "interviewer")
        except Exception:
            changed = False
        check(f"candidate can't change their own {what} to look like an interviewer", not changed)
    # Replacing the candidate's link takes them out of the call.
    gone = asyncio.Event(); rooms["candidate"].on("disconnected", lambda *a: gone.set())
    pid = cand["participant_id"]
    st, nl = await asyncio.to_thread(call, "POST", f"/interviews/{ivid}/participants/{pid}/link", O, {})
    try: await asyncio.wait_for(gone.wait(), 10); out = True
    except asyncio.TimeoutError: out = False
    check("replacing a link takes that person out of the call", st == 200 and out, (st, out))
    # Ending the interview ends the call for everyone.
    ended = asyncio.Event(); rooms["interviewer"].on("disconnected", lambda *a: ended.set())
    st, v = await asyncio.to_thread(call, "PATCH", f"/interviews/{ivid}", O, {"status": "done"})
    try: await asyncio.wait_for(ended.wait(), 10); closed = True
    except asyncio.TimeoutError: closed = False
    check("marking the interview done ends the call for everyone", st == 200 and closed, (st, closed))
    # An old ticket can't reopen the ended call.
    try:
        r = rtc.Room(); await asyncio.wait_for(r.connect(sj["url"], sj["token"]), 10); back = r.isconnected(); await r.disconnect()
    except Exception: back = False
    check("an old ticket can't reopen an ended call", not back)
    for r in rooms.values():
        try: await r.disconnect()
        except Exception: pass
asyncio.run(main())
st, v = call("POST", f"/public/interviews/{ctok}/join")
check("old candidate link stops working", st in (400, 404), (st, v))
later = (datetime.datetime.now(datetime.timezone.utc) + datetime.timedelta(days=2)).isoformat()
st, iv2 = call("POST", "/interviews", O, {"application_id": apps[0]["application_id"], "title": "Later", "starts_at": later, "duration_min": 30, "mode": "video", "interviewers": [me], "observers": []})
st, v = call("POST", f"/interviews/{iv2['interview']['id']}/join", O, {})
check("a call can't be joined days before it starts", st == 400, (st, v))
print(f"\n{sum(res)}/{len(res)} passed")
