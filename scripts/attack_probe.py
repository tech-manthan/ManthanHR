"""Attack checks against YOUR OWN running ManthanHR server (never someone else's).

    HR_URL=http://127.0.0.1:8080 python3 scripts/attack_probe.py

Needs open sign-up on that server (HR_OPEN_SIGNUP=true), because it makes two
throwaway companies. Each line prints PASS when the attack was blocked.
"""
import json, urllib.request, uuid, time, io
import os
B=os.environ.get("HR_URL","http://127.0.0.1:8080").rstrip("/")+"/api/v1"
def call(m, p, tok=None, body=None, raw=None, headers=None, ctype="application/json"):
    data = raw if raw is not None else (json.dumps(body).encode() if body is not None else None)
    r = urllib.request.Request(B+p, data=data, method=m)
    if data is not None: r.add_header("content-type", ctype)
    if tok: r.add_header("authorization", "Bearer "+tok)
    for k,v in (headers or {}).items(): r.add_header(k,v)
    try:
        with urllib.request.urlopen(r) as resp: st, txt, h = resp.status, resp.read(), resp.headers
    except urllib.error.HTTPError as e: st, txt, h = e.code, e.read(), e.headers
    try: v = json.loads(txt)
    except Exception: v = txt[:200]
    return st, v, h
res=[]
def check(name, ok, detail=""):
    res.append((name, ok)); print(("PASS " if ok else "FAIL ")+name, "" if ok else detail)
def signup(co):
    t=uuid.uuid4().hex
    st,v,_=call("POST","/auth/signup",body={"company":f"{co} {t[:6]}","name":"P","email":f"p-{t}@example.com","password":"correct horse battery"})
    assert st==200,(st,v); return v["token"], v["slug"]
A,aslug=signup("ProbeA"); Bt,bslug=signup("ProbeB")
JD="We are hiring a Backend Engineer. Required: Rust, PostgreSQL, Docker. At least 3 years building APIs and services."
st,job,_=call("POST","/jobs",A,{"title":"Backend","description":JD,"status":"open","on_careers_page":True})
jid=job["id"]
def upload(tok, jid, name, content):
    bnd="----x"+uuid.uuid4().hex
    body=(f"--{bnd}\r\nContent-Disposition: form-data; name=\"files\"; filename=\"{name}\"\r\nContent-Type: text/plain\r\n\r\n").encode()+content+f"\r\n--{bnd}--\r\n".encode()
    return call("POST",f"/jobs/{jid}/upload",tok,raw=body,ctype="multipart/form-data; boundary="+bnd)
xss='<img src=x onerror=alert(1)>'
st,v,_=upload(A,jid,"../../../../etc/passwd.txt",f"{xss}\nxss@example.com\nRust PostgreSQL Docker engineer with 5 years of APIs.".encode())
check("upload with ../ file name is stored safely", st==200, (st,v))
import os
leaked=[p for p in ["/etc/passwd.txt"] if os.path.exists(p)]
check("no file written outside the data folder", not leaked, leaked)
st,apps,_=call("GET",f"/jobs/{jid}/applications",A)
cid=apps[0]["candidate_id"]; aid=apps[0]["application_id"]
st,c,_=call("GET",f"/candidates/{cid}",A)
fid=(c.get("files") or [{}])[0].get("id")
st,_,h=call("GET",f"/candidates/{cid}/files/{fid}",A)
check("resume download is never served as a web page", st==200 and "html" not in (h.get("content-type") or "") and "attachment" in (h.get("content-disposition") or ""), (st,h.get("content-type"),h.get("content-disposition")))
# B uploads into A's job
st,v,_=upload(Bt,jid,"x.txt",b"Eve\neve@example.com\nRust engineer with years of APIs and services work.")
check("other company can't upload into my job", st in (403,404), (st,v))
st,v,_=call("GET",f"/candidates/{cid}/files/{fid}",Bt)
check("other company can't download my resume", st in (403,404), st)
st,v,_=call("GET",f"/jobs/{jid}/export?format=csv",Bt)
check("other company can't export my job", st in (403,404), st)
st,v,_=call("GET","/candidates",Bt)
check("other company's candidate list doesn't show mine", st==200 and all(x.get("id")!=cid for x in (v if isinstance(v,list) else v.get("items",[]))), v)
# SQL injection style inputs
for q in ["' OR 1=1--", "x'; DROP TABLE users;--", "%' UNION SELECT password_hash FROM users--"]:
    st,v,_=call("GET","/candidates?q="+urllib.parse.quote(q),Bt)
    check(f"search input {q[:12]!r} is treated as text", st in (200,400) and "password" not in json.dumps(v), (st,v))
for sort in ["name;DROP TABLE x","score desc, (select 1)"]:
    st,v,_=call("GET",f"/jobs/{jid}/applications?sort="+urllib.parse.quote(sort),A)
    check(f"sort input {sort[:10]!r} is safe", st in (200,400), (st,v))
st,v,_=call("GET","/health")
check("server still healthy after injection tries", st==200)
# mass assignment
st,v,_=call("PATCH","/org",A,{"name":"ProbeA renamed","plan":"enterprise"})
st2,b,_=call("GET","/bootstrap",A)
check("company admin can't give itself a bigger plan", (b.get("org") or {}).get("plan")!="enterprise", b.get("org"))
st,v,_=call("POST","/auth/signup",body={"company":"Z "+uuid.uuid4().hex[:5],"name":"Z","email":f"z-{uuid.uuid4().hex}@example.com","password":"correct horse battery","role":"owner","plan":"enterprise","org_id":b["org"]["id"]})
check("sign-up can't join an existing company", st!=200 or v.get("slug")!=aslug, v)
# tokens
st,v,_=call("POST","/auth/logout",Bt)
st,v,_=call("GET","/bootstrap",Bt)
check("token stops working after sign-out", st==401, st)
st,v,_=call("GET","/bootstrap",None,headers={"authorization":"Bearer "+A+"x"})
check("altered token refused", st==401, st)
# CORS
st,v,h=call("GET","/health",headers={"origin":"https://evil.example"})
check("another website can't read answers (CORS)", h.get("access-control-allow-origin") in (None,""), h.get("access-control-allow-origin"))
# public endpoints with junk
for p in ["/public/interviews/notatoken","/public/interviews/"+"a"*500,"/public/careers/../../etc/passwd","/public/careers/"+bslug+"/jobs/"+jid]:
    st,v,_=call("GET",p)
    check(f"public page {p[:40]} gives nothing away", st in (400,404) , (st,v))
# careers apply: honeypot and limit
def apply(extra):
    bnd="----x"+uuid.uuid4().hex
    parts=""
    for k,val in {"name":"Applicant","email":f"a-{uuid.uuid4().hex}@example.com","consent":"true",**extra}.items():
        parts+=f"--{bnd}\r\nContent-Disposition: form-data; name=\"{k}\"\r\n\r\n{val}\r\n"
    body=parts.encode()+f"--{bnd}\r\nContent-Disposition: form-data; name=\"resume\"; filename=\"r.txt\"\r\nContent-Type: text/plain\r\n\r\nApplicant\nRust PostgreSQL Docker engineer with 5 years of building APIs.\r\n--{bnd}--\r\n".encode()
    return call("POST",f"/public/careers/{aslug}/jobs/{jid}/apply",raw=body,ctype="multipart/form-data; boundary="+bnd)
st,v,_=apply({"website":"http://spam.example"})
st2,apps2,_=call("GET",f"/jobs/{jid}/applications",A)
check("bot filling the hidden field is not added", len(apps2)==len(apps), (st,v,len(apps2)))
first=apply({}); codes=[first[0]]+[apply({})[0] for _ in range(24)]; print("first apply:",first[0],first[1])
check("careers form is rate-limited", 429 in codes, codes)
# interviewer reach
t=uuid.uuid4().hex
call("POST","/users",A,{"email":f"iv-{t}@example.com","name":"Ivy","role":"interviewer","password":"a long password 1"})
_,lv,_=call("POST","/auth/login",body={"email":f"iv-{t}@example.com","password":"a long password 1"})
I=lv["token"]
st,iv,_=call("POST","/interviews",A,{"application_id":aid,"title":"Call","starts_at":"2030-01-01T10:00:00Z","duration_min":30,"mode":"phone","location":"","record":False,"transcribe":False,"interviewers":[],"observers":[]})
ivid=iv["interview"]["id"]
st,v,_=call("POST",f"/interviews/{ivid}/join",I,{})
check("interviewer can't join a call they're not on", st in (403,404), (st,v))
st,v,_=call("PUT",f"/interviews/{ivid}/scorecard",I,{"ratings":{},"recommendation":"yes","notes":"x"})
check("interviewer can't score a call they're not on", st in (400,403,404,422), (st,v))
st,v,_=call("PUT",f"/applications/{aid}/stage",I,{"stage":"Hired"})
check("interviewer can't move candidates", st==403, (st,v))
st,v,_=call("PATCH",f"/candidates/{cid}",I,{"notes":"x"})
check("interviewer can't edit candidates", st==403, (st,v))
# recordings and playback links
import base64
C,_=signup("ProbeC")
st,v,_=call("GET","/media/not-a-real-link/master.m3u8")
check("made-up playback link refused", st==403, st)
st,v,_=call("GET","/media/"+"A"*75+"/master.m3u8")
check("playback link of the right length but unsigned refused", st==403, st)
st,v,_=call("GET","/media/"+"A"*400+"/720p/index.m3u8")
check("very long playback link refused", st==403, st)
st,v,_=call("GET",f"/recordings/{uuid.uuid4()}/play",C)
check("playing an unknown recording finds nothing", st in (403,404), st)
st,v,_=call("GET",f"/interviews/{ivid}/recordings",C)
check("another company can't list this interview's recordings", st in (403,404), st)
st,v,_=call("POST","/uploads",C,{"interview_id":ivid,"filename":"call.mp4","size":1000})
check("another company can't upload a recording here", st in (403,404), (st,v))
st,v,_=call("POST","/uploads",A,{"interview_id":ivid,"filename":"call.mp4","size":1000})
check("no recording upload for an interview that didn't ask to record", st in (400,403,409), (st,v))
st,v,_=call("POST","/public/livekit/webhook",raw=b'{"event":"egress_ended","egressInfo":{"egressId":"EG_x","status":"EGRESS_COMPLETE"}}',ctype="application/webhook+json")
check("LiveKit webhook without a signature refused", st==401, st)
fake=base64.urlsafe_b64encode(b'{"alg":"none"}').rstrip(b"=").decode()+"."+base64.urlsafe_b64encode(b'{"iss":"devkey"}').rstrip(b"=").decode()+"."
st,v,_=call("POST","/public/livekit/webhook",raw=b'{"event":"egress_ended"}',ctype="application/webhook+json",headers={"authorization":fake})
check("LiveKit webhook with an unsigned token refused", st==401, st)
st,v,_=call("POST",f"/interviews/{ivid}/recording/start",I)
check("interviewer can't record a call they're not on", st in (403,404), (st,v))
# agent endpoints
st,v,_=call("GET","/agent/sessions/whatever",headers={"x-agent-secret":"x"*30})
check("agent API refuses a wrong secret", st==401, st)
# login brute force lock
codes=[call("POST","/auth/login",body={"email":"nobody-"+t+"@example.com","password":"wrong wrong wrong"})[0] for _ in range(12)]
check("login guesses are limited", 429 in codes, codes)
# oversized JSON
st,v,_=call("POST","/jobs",A,raw=b'{"title":"'+b"x"*(2*1024*1024)+b'"}')
check("2 MB request refused", st==413, st)

# ---- Round 4: the parts built after round 3 ----
C,cslug=signup("ProbeC")   # a fresh second company (B's session may have ended above)
def flag(tok, key, val=True):
    return call("PUT", f"/flags/{key}", tok, {"value": val})[0]
for k in ["candidates.self_service", "agency.portal", "outreach.whatsapp", "integrations.hris", "interviews.self_booking"]:
    flag(A, k)
# private links with made-up tokens
for path, body in [("/public/me", {"token": "hrc_" + "x"*43}), ("/public/offer", {"token": "hro_" + "x"*43}),
                   ("/public/book", {"token": "hrb_" + "x"*43}), ("/public/test", {"token": "hrt_" + "x"*43}),
                   ("/public/reference", {"token": "hrr_" + "x"*43}), ("/public/me", {"token": A})]:
    st,v,_=call("POST",path,body=body)
    check(f"{path} refuses a made-up or wrong-kind token", st in (400,401,404), (st,v))
# staff and agency tokens don't cross over
st,v,_=call("GET","/agency/me",A)
check("a staff token can't open the agency portal", st in (401,403), st)
st,v,_=call("POST","/agency/login",body={"company":aslug,"email":"nobody@agency.example","password":"wrong wrong wrong"})
check("agency sign-in with a wrong password refused", st in (401,429), st)
# two-step sign-in
st,v,_=call("POST","/auth/two-step/verify",body={"challenge":"hr2_"+"x"*43,"code":"123456"})
check("two-step check refuses a made-up challenge", st==401, st)
st,v,_=call("GET","/users",A)
# signed webhooks without signatures
for path, hdr in [("/public/billing/razorpay", {"x-razorpay-signature":"00"}), ("/public/billing/stripe", {"stripe-signature":"t=1,v1=00"}),
                  ("/public/esign/callback", {"x-signature":"sha256=00"}),
                  ("/public/checks/callback", {"x-signature":"sha256=00"})]:
    st,v,_=call("POST",path,raw=b'{"event":"subscription.activated","payload":{}}',headers=hdr)
    check(f"{path} refuses an unsigned or wrongly signed call", st in (400,401,403,404,503), (st,v))
st,v,_=call("POST","/public/whatsapp/webhook",raw=b'{"entry":[{"changes":[{"value":{"metadata":{"phone_number_id":"1"},"messages":[{"from":"919999999999","text":{"body":"hi"}}]}}]}]}')
check("WhatsApp webhook with no signature refused", st==401, (st,v))
# careers page builder
st,v,_=call("PUT","/careers-page",A,{"blocks":[{"type":"video","url":"javascript:alert(1)"}],"questions":[]})
check("careers page refuses a javascript: video link", st==400, (st,v))
st,v,_=call("PUT","/careers-page",A,{"blocks":[{"type":"video","url":"https://www.youtube.com.evil.example/x"}],"questions":[]})
check("careers page refuses a look-alike video site", st==400, (st,v))
st,v,_=call("PUT",f"/jobs/{jid}/questions",C,{"questions":[]})
check("other company can't change my job's questions", st in (403,404), st)
bnd="----x"+uuid.uuid4().hex
many="".join(f"--{bnd}\r\nContent-Disposition: form-data; name=\"f{i}\"\r\n\r\nx\r\n" for i in range(80))
st,v,_=call("POST",f"/public/careers/{aslug}/jobs/{jid}/apply",raw=(many+f"--{bnd}--\r\n").encode(),ctype="multipart/form-data; boundary="+bnd)
check("apply form with 80 made-up fields refused", st in (400,429), (st,v))
# talent pool emails
st,v,_=call("GET",f"/jobs/{jid}/talent-pool",C)
check("other company can't see my talent pool", st in (403,404), st)
st,v,_=call("POST",f"/jobs/{jid}/campaigns",C,{"candidate_ids":[cid],"subject":"x","body":"y"})
check("other company can't draft emails to my candidates", st in (403,404), st)
# calendars
st,me_b,_=call("GET","/users",C)
st,v,_=call("POST","/calendar/busy",A,{"user_ids":[u["id"] for u in me_b],"from":"2030-01-01T00:00:00Z","to":"2030-01-02T00:00:00Z"})
check("busy times of another company's people aren't shown", st==200 and v.get("people")==[], (st,v))
class _NoRedirect(urllib.request.HTTPRedirectHandler):
    def redirect_request(self, *a, **k): return None
try:
    r=urllib.request.build_opener(_NoRedirect).open(B+"/public/calendar-signin/callback?state=made-up&code=x"); st, loc = r.status, r.headers.get("location","")
except urllib.error.HTTPError as e: st, loc = e.code, e.headers.get("location","")
check("calendar sign-in with a made-up state goes nowhere", st in (302,303) and "calendar_error=expired" in loc, (st,loc))
# white-label and HR systems
st,v,_=call("GET","/public/domain-check?domain=random-"+uuid.uuid4().hex[:8]+".example")
check("certificates aren't offered for unknown addresses", st!=200, st)
st,v,_=call("PUT","/hris",A,{"provider":"webhook","endpoint":"http://127.0.0.1:5432/","api_key":"k"})
check("HR system link can't point into the server's own network", st==400, (st,v))
st,v,_=call("PUT","/hris",A,{"provider":"webhook","endpoint":"https://169.254.169.254/latest/meta-data/","api_key":"k"})
check("HR system link can't reach the cloud metadata address", st==400, (st,v))
for name, data in [("logo.svg", b'<svg xmlns="http://www.w3.org/2000/svg" onload="alert(1)"/>'), ("logo.png", b"<html><script>alert(1)</script></html>")]:
    bnd="----x"+uuid.uuid4().hex
    body=(f"--{bnd}\r\nContent-Disposition: form-data; name=\"logo\"; filename=\"{name}\"\r\nContent-Type: image/png\r\n\r\n").encode()+data+f"\r\n--{bnd}--\r\n".encode()
    st,v,_=call("POST","/branding/logo",A,raw=body,ctype="multipart/form-data; boundary="+bnd)
    check(f"logo upload refuses {name} that isn't a real picture", st in (400,403), (st,v))
# scanned resumes: a renamed file isn't sent to the picture reader
bnd="----x"+uuid.uuid4().hex
body=("".join(f"--{bnd}\r\nContent-Disposition: form-data; name=\"{k}\"\r\n\r\n{v}\r\n" for k,v in [("name","Scan Test"),("email","scan-"+uuid.uuid4().hex[:6]+"@example.com"),("consent","true")])
      +f"--{bnd}\r\nContent-Disposition: form-data; name=\"resume\"; filename=\"photo.png\"\r\nContent-Type: image/png\r\n\r\n").encode()+b"%PDF-1.4 not a picture"+f"\r\n--{bnd}--\r\n".encode()
st,v,_=call("POST",f"/public/careers/{aslug}/jobs/{jid}/apply",raw=body,ctype="multipart/form-data; boundary="+bnd)
check("a PDF renamed to .png isn't read as a picture", st in (400,429), (st,v))

print("\n%d/%d passed"%(sum(o for _,o in res),len(res)))
