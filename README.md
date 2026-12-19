# ManthanHR

A hiring platform for HR teams: collect applicants from many places, score
them against the job description on your own server (no paid AI tokens
needed), move them through a pipeline, and export the list to Excel or CSV.
It is built to be sold to many companies (one hosted server) or installed
by a single company on its own machine.

The full design is in the architecture doc. This README covers what is
built and how to run it.

## What's built (phase 1 server)

- **Companies, users and roles.** Sign up a company; add users as owner,
  admin, recruiter, interviewer or viewer. Every query is limited to the
  signed-in user's company.
- **Feature flags.** Defaults live in `config/defaults.toml`. They can be
  changed per platform, per plan, per company or per user in the database,
  with no new release of the screens. The screens read the final values from
  `GET /api/v1/bootstrap`.
- **Jobs.** Paste a job description and the server picks out the required
  and nice-to-have skills, years of experience and location. You can adjust
  them.
- **Applicant intake.** Every source goes through the same steps: read the
  resume, find duplicates by email or phone, merge them, record consent and
  score against the job.
  - Careers page: a public job list and apply form per company, with a
    consent checkbox and a spam trap.
  - Manual upload: PDF, Word, text, or a ZIP of many resumes.
  - CSV or Excel import, which recognises the column names in Naukri and
    LinkedIn exports.
  - Email inbox (IMAP): checked on a schedule. Resumes attached to the mail
    are imported.
- **Ranking.** Applicants are sorted by match score, with the reasons.
  Blind screening, when turned on, hides names and contact details until
  someone moves the applicant past "New".
- **Pipeline.** The stages are New, Shortlisted, Contacted, Interview, Offer,
  Hired and Rejected. A company can set its own stages. Every move is
  recorded with who made it and when.
- **Export.** CSV or Excel, filtered by stage or score. Cells that could run
  as spreadsheet formulas are made safe.
- **Webhooks.** These send new applicants and stage changes to n8n or any
  other tool. Failed sends are retried. Each call is signed so the
  receiver can tell it really came from your server (see
  [Checking a webhook](#checking-a-webhook)).
- **Privacy (India's DPDP Act).** Each company has a privacy contact,
  consent text and a retention period. An admin can erase a person, which
  removes their files and data. An audit log keeps a record of important
  actions.
- **Safety.**
  - Passwords are hashed with Argon2.
  - Inbox passwords are encrypted.
  - Login, signup and apply are rate limited.
  - On the hosted server, webhooks and inboxes can't point at private
    network addresses, even through a DNS name that changes after it is checked.
  - Every page carries browser protections (no framing, a strict content
    policy, no sniffing).
  - The security review, its fixes and what is left are in
    [docs/security/report.md](docs/security/report.md).

## What's built (phase 2 server)

- **Forms and other tools.** An admin makes an intake key for each form.
  Google Forms, Microsoft Forms, Typeform, Jotform, Tally and n8n post
  applicants to `/api/v1/public/intake`. A resent response is skipped, and an
  applicant without consent is refused. Setup guides are in
  `docs/integrations/`.
- **Outreach templates.** Templates with placeholders such as `{{first_name}}`
  and `{{job_title}}`. The app fills one in for a candidate and gives back
  the text plus a mail and WhatsApp link. It never sends anything itself.
- **Interviews.** Schedule video, phone or in-person interviews, invite
  interviewers and the candidate by private link, and download a calendar
  file. Scorecards have weighted criteria, and an interviewer sees other
  scorecards only after handing in their own.
- **Consent before recording.** If an interview records, transcribes or has
  an AI agent, each person answers a consent question before joining.
  Recording and notes are allowed only when everyone said yes. A new
  interview time asks everyone again.
- **Choice of AI models.** Each company adds its own providers: any
  OpenAI-format service (OpenAI, OpenRouter, Groq, Together, vLLM, LM Studio),
  Anthropic, Google Gemini or a free local model through Ollama, plus
  Deepgram and ElevenLabs for speech. Keys are stored encrypted, are never
  shown again, and a Test button checks the address, key and model.
- **AI agent profiles.** A recruiter sets up agents (note-taker, screener or
  coach) with their own instructions and models. Every agent's opening line
  must say it is an AI, or it can't be saved.
- **Agent worker API.** A separate agent process next to LiveKit fetches its
  setup with `GET /api/v1/agent/sessions/{room}` and saves notes with
  `POST /api/v1/agent/sessions/{room}/notes`, using the `X-Agent-Secret`
  header. The server refuses notes unless everyone agreed, and refuses a
  transcript unless the interview asked for one.
- **The AI agent program** (`agent/`, Python, LiveKit Agents 1.9). It joins
  only calls that have an agent, says it is an AI, leaves if anyone said no,
  keeps no audio, deletes its notes if anyone changes their answer, and sends
  a summary and transcript at the end. See `agent/README.md`.

### Not built yet

- Gmail and Outlook through their own sign-in. IMAP works today, including
  Gmail and Outlook with an app password.
- Database row-level security. Company separation is enforced in the
  application code and covered by tests.
- File storage on S3. Files are on the server's disk for now.
- Smarter matching with embeddings. Scoring is by skills, experience and
  keywords for now.
- Recording calls to a file (LiveKit Egress), and a test in a real LiveKit
  call, which needs a LiveKit server.
- Phase 3 work: job boards, WhatsApp sending through the Business API and
  the agency portal.

The app never sends email or messages to candidates by itself, and it does
not scrape LinkedIn or any other site. HR contacts people by hand.

## The web app

`web/` is the React app (TypeScript, Vite) built from the clickable
prototype in `design/`. It has every screen: sign in and sign up, the setup
wizard, dashboard, jobs, candidates, the candidate page, pipeline board,
interviews and scorecards, the video call, intake sources, AI agents, feature
flags, team and audit log, plan and usage, settings, the public careers page
and the candidate's join page. Each screen reads the company's feature flags
from the server, so turning a flag off hides that part without a new build.

```
cd web
npm install            # run this in a folder that allows symlinks
npm run dev            # http://localhost:5173, talks to the server on :8080
npm run build          # makes web/dist
npm test               # small unit tests
E2E_URL=http://127.0.0.1:8080 npm run test:e2e   # renders every screen against a running server
```

Set `HR_WEB_DIR=web/dist` (or `web_dir` in `server.toml`) and the server
serves the app itself. The Docker image does this for you.

## Checking a webhook

Every webhook call carries two headers:

- `X-HR-Timestamp`: the time it was sent, in seconds.
- `X-HR-Signature`: `sha256=` followed by an HMAC-SHA256 of
  `timestamp + "." + body`, made with your company's webhook secret.

An admin can see the secret with `GET /api/v1/org/webhook-secret`. To check a
call, compute the same HMAC over the raw body and compare. Refuse calls
whose timestamp is more than five minutes old. In n8n, a Code node can do it:

```js
const crypto = require('crypto');
const ts = $json.headers['x-hr-timestamp'];
const want = 'sha256=' + crypto.createHmac('sha256', 'YOUR_SECRET')
  .update(ts + '.' + JSON.stringify($json.body)).digest('hex');
if (want !== $json.headers['x-hr-signature']) throw new Error('Not from ManthanHR');
if (Math.abs(Date.now() / 1000 - Number(ts)) > 300) throw new Error('Too old');
return $input.all();
```

(Use the raw body if your tool gives it. Re-encoding JSON can change spacing.)

## The desktop app

`desktop/` wraps the same web app in a native window with Tauri 2, for
Windows, macOS and Linux. It asks for your server address on first start.
See `desktop/README.md` to build installers with `cargo tauri build`.

## The mobile app

`mobile/` is the Flutter app for Android and iPhone: home, candidates,
pipeline, schedule and joining a video interview, with a consent question
before any recorded call. See `mobile/README.md` for the one-time
`flutter create .` step and the camera and microphone permissions.

## Run it with Docker

```
cp .env.example .env            # then set POSTGRES_PASSWORD and HR_SECRET_KEY
docker compose up -d
curl http://localhost:8080/api/v1/health
```

Then open http://localhost:8080 and sign up your company. With
`HR_OPEN_SIGNUP=first` (the default in `.env.example`) only that first
company can sign up; you add your team from Settings. Set it to `true` only
for a hosted service where anyone may create a company.

This was checked with Docker 29 on Linux: the database and server start, the
web app loads, the server runs as a non-root user and the database isn't
reachable from outside.

## Run it for development

You need Rust and Postgres 16.

```
createdb hr
cp server.toml.example server.toml   # set database_url and secret_key
cargo run -p hr_server -- serve
```

Other commands:

```
hr-server migrate                      # update the database and exit
hr-server worker                       # run only the background jobs
hr-server gen-key                      # make a new secret key
hr-server flag plan growth interviews.live true      # turn a feature on for a plan
hr-server flag platform '' intake.imap false         # turn one off for everyone
```

## Tests

```
createdb hr_test
cargo test --workspace
```

The tests run the real server against the `hr_test` database. They cover:

- careers applications, uploads, ZIPs and CSV imports
- duplicate merging, ranking, stage moves and exports
- erasing a person
- one company being unable to see another's data
- roles, flags, blind mode and plan limits
- webhook delivery
- form intake with a key, and large resumes sent as base64
- templates that draft but never send
- interview consent, joining and scorecards
- AI providers (with a stand-in model server), agent profiles, and the agent
  worker being refused notes until everyone agrees
- security: browser protections, oversized requests, sign-in leaks,
  password guessing, model keys sent to a new address, other companies and
  lower roles being refused, signed webhooks, and first-company-only signup
  (`tests/security.rs`), plus requests sent at the same moment against
  plan limits and the owner rule, PDF and Excel bombs, and hostile form answers
- 20,000 mangled PDF, Word and RTF files (`crates/hr_core/tests/fuzz_files.rs`)

Set `TEST_DATABASE_URL` to use another database.

## API

Everything is under `/api/v1`. Send the login token as
`Authorization: Bearer <token>`. The main groups are `auth`, `bootstrap`,
`org`, `users`, `flags`, `jobs`, `applications`, `candidates`, `intake`,
`audit`, `templates`, `interviews`, `scorecard-templates`, `ai`, `agent`,
`public/careers`, `public/intake` and `public/interviews`. See `crates/hr_server/src/routes/mod.rs` for the full list.

## Video interviews (phase 2)

Live interviews use LiveKit. **A LiveKit server has to run on a machine or
VPS (or LiveKit Cloud). It can't run inside the desktop app alone.**

Set these in `server.toml` or as environment variables:

```
livekit_url        = "wss://your-livekit-server"    # LIVEKIT_URL
livekit_api_key    = "..."                          # LIVEKIT_API_KEY
livekit_api_secret = "..."                          # LIVEKIT_API_SECRET
agent_secret       = "a long random string"         # HR_AGENT_SECRET, for the agent worker
```

Video needs the `interviews.live` flag (on for the growth and enterprise
plans), recording needs a company to turn on `interviews.recording`, and AI
agents need `ai.agents`. Without the LiveKit settings, joining a video call
answers that video isn't set up.

In your LiveKit server's config, turn off automatic rooms so only ManthanHR
can open a call, and an old ticket can't reopen a call that was ended:

```yaml
room:
  auto_create: false
```

What ManthanHR does with LiveKit:

- It opens the room when the first person joins, and ends it for everyone
  when the interview is marked done or cancelled.
- Each ticket is for one person in one room and lasts 10 minutes; LiveKit
  renews it for people already in the call.
- Observers can watch and listen but can't speak, show video or send
  messages.
- Making a new link for someone takes the holder of the old link out of the
  call.

This was checked with a real LiveKit server (1.14) and three people in a
call: `scripts/live_call_test.py`.

## Layout

```
crates/hr_core     resume reading, JD parsing, scoring, duplicates (no database)
crates/hr_server   the API server and background worker
  migrations/      database tables
  tests/           end-to-end tests
config/            feature flag and plan defaults
agent/             the AI interview agent (Python)
web/               the web app (React), also used inside the desktop app
desktop/           the desktop app (Tauri 2)
mobile/            the phone app (Flutter)
design/            the clickable prototype, FigCraft file and logos
scripts/           attack checks and a real-call check to run against your own server
docs/security/     the security review and what it fixed
docs/integrations/ how to connect Google Forms, Microsoft Forms and others
docs/prototype/    the earlier single-user version, kept for reference
```
