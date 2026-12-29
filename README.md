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

## What's built (finishing phases 1 and 2)

- **Gmail and Outlook by sign-in.** An admin presses Connect Gmail or Connect
  Outlook, signs in with Google or Microsoft, and confirms the mailbox. The
  app asks only to read mail (`gmail.readonly`, `Mail.Read`), keeps its own
  list of messages already read, and never sends, labels or deletes
  anything. A label (Gmail) or folder (Outlook) can be picked. See
  [Mail sign-in](#mail-sign-in) for the one-time setup on the server.
- **Row-level security.** Postgres itself keeps companies apart. The server
  works as a limited database role, and each signed-in request tells the
  database its company, so a query that forgot its company filter still
  sees only that company's rows. Turn it off only if your database can't
  have the role: `HR_DB_ROW_SECURITY=false`.
- **Smarter matching.**
  - Close skills earn half credit: MySQL for a PostgreSQL job, AWS for GCP,
    Vue for React, and about 60 more pairs.
  - A meaning match from an embeddings model, when a company turns on
    `matching.embeddings` and adds a model under AI agents (free local
    Ollama such as `nomic-embed-text`, OpenAI-format services or Gemini). It
    counts for 30% of the score by default (`matching.semantic_weight`).
    Resumes are blind-redacted before they go to the model, embeddings are
    kept and reused, and `ai.local_models_only` keeps resume text on your
    own servers.
  - Talent search: ask in plain words ("backend people in Pune with Kafka,
    3+ years") and everyone who ever applied is ranked with the reasons.

## What's built (phase 3)

Each part is behind its own feature flag, so a company turns on only what
it uses.

- **Job boards** (`jobs.feeds` on by default, `jobs.multiposting` off).
  - Every company's open careers-page jobs are published as an XML feed
    (`/api/v1/public/careers/<company>/feed.xml`, the layout most boards and
    aggregators read) and a JSON feed. Each job's link carries
    `?source=<board>`, so an application is marked with the board it came
    from.
  - Careers job pages carry schema.org `JobPosting` data, which is how jobs
    appear in Google's job search.
  - Posting through a board: an admin adds the board's posting address and
    key (from the board's own partner or employer API, or an n8n or Zapier
    webhook that posts for you). Recruiters press Post on a job; the server
    sends it, shows the board's link, and takes the posting down by itself
    when the job closes. Naukri, Indeed, LinkedIn and foundit each need a
    partner agreement with that board, so ManthanHR speaks one simple JSON
    format and a small adapter (an n8n workflow is enough) turns it into a
    board's own API. Nothing is scraped and nothing posts without a press.
- **WhatsApp** (`outreach.whatsapp`, off by default), through Meta's
  official WhatsApp Business Cloud API and the company's own number.
  - HR sends each message by pressing Send on a candidate; the app never
    sends on its own.
  - Approved templates go only to people who agreed to WhatsApp messages:
    the optional tick box on the careers form, HR recording how the person
    agreed, or the person sending START. STOP turns messages off. Free-text
    replies are allowed only within 24 hours of the person's last message,
    as WhatsApp requires.
  - People can send their resume to the company's number. The webhook's
    signature is checked with the app secret, and the file goes into the
    pool (or a chosen job) like any other resume.
  - Meta may charge the company for template messages on its own Meta
    account. ManthanHR charges nothing for this.
- **Agency portal** (`agency.portal`, off by default).
  - An admin adds an agency, shares chosen jobs with it and makes invite
    links for its recruiters (the link works once, for 7 days; the admin
    sends it on).
  - Agencies sign in at `/agency/login` with their own accounts, separate
    from company users. They see only the jobs shared with them, put
    candidates forward with a resume and a tick that the candidate agreed,
    and follow each submission's progress in plain words (Received, Being
    reviewed, Interviewing, Offer, Hired, Not going ahead). They never see
    scores, notes or anyone else's candidates.
  - The first agency to put a new person forward owns them for the
    agency's ownership period (90 days by default). Someone already in the
    company's system doesn't count as the agency's.

## What's built (the rest of the roadmap)

- **Reports** (`analytics.reports`, on). For any period and job: the
  funnel (how many reached each stage), time to hire (median and average
  days), where people come from (applicants, moved forward, interviewed,
  hired and average score per source, including each job board, agencies
  and referrals), cost per hire from the hiring costs you enter, where
  people are turned down, offer acceptance and each interviewer's load
  (interviews, scorecards handed in and missing).
- **Approvals.** A recruiter picks one to five people who approve in turn.
  Nobody approves their own request, and viewers can't approve. With
  `approvals.jobs` on, new jobs start as drafts and open only once
  approved. `approvals.offers` (on) does the same for offer letters.
  What waits on you shows on the dashboard and the Approvals page.
- **Offer letters** (`offers.letters`, off). Templates with blanks such as
  `{{ctc}}` and `{{joining_date}}` (the candidate's name, job title,
  company, location and date fill themselves). An offer can't go out with
  a blank left or before its approvals. When HR presses Send:
  - with an e-signature service connected (Leegality, DocuSign or any
    adapter), the letter goes there and the service asks the candidate to
    sign; its callback, signed with a secret shown once, records signed or
    declined;
  - otherwise the app makes a private link (30 days) for HR to send on,
    where the candidate reads the letter and accepts by typing their full
    name, or declines.
- **Referrals** (`referrals.program`, off). Every team member gets a
  personal careers link; a new person who applies through it, or whose
  resume they upload with the person's agreement, is their referral.
  Someone already in the system doesn't count. On a hire, the bonus set
  in `referrals.bonus_amount` becomes due after
  `referrals.bonus_after_days`; an admin marks it paid. ManthanHR records
  bonuses and pays nothing itself.
- **The candidate's own page** (`candidates.self_service`, off). After
  applying on the careers page, a person gets a private link (also made by
  HR from the candidate's page) where they see each application's status
  in plain words, upcoming interviews, tests and booking links waiting for
  them, can send a newer resume (their profile and scores update), and
  can ask the company to delete, export or correct their data, or to move
  an interview. Requests land on the Candidate requests page; the answer
  shows on the person's page, and an admin can download everything kept
  about them as JSON.
- **Picking an interview time** (`interviews.self_booking`, off). A
  recruiter offers up to 20 times; times when anyone taking part already
  has an interview are left out. The candidate picks one from a private
  link, and the interview is made with its usual consent steps. Only the
  first pick counts. Syncing with Google or Outlook calendars is not built
  (see below).
- **Tests** (`assessments.tests`, off). Questions of one choice, several
  choices, a written answer, or a link to work done elsewhere (such as a
  HackerRank or GitHub link). The right answers never reach the person;
  choices are marked by the server, and interviewers give points for the
  rest. A time limit starts when the person presses Start; late answers
  are kept and marked late.
- **References** (`checks.references`, off). Once the candidate has named a
  referee and agreed, HR makes a private link for the referee, who agrees
  to share their answers before answering the company's questions
  (`checks.reference_questions`), or declines.
- **Background checks** (`checks.background`, off). An admin connects the
  company's verification partner (AuthBridge, SpringVerify, IDfy or an
  adapter), records how the candidate gave written consent, and picks the
  checks. The partner's signed callback sets the result; ManthanHR keeps
  only its status, summary and report link.
- **Subscription billing** for the hosted service, through Razorpay
  (India) and Stripe (elsewhere). The owner picks a plan on the Plan page
  and pays on Razorpay's or Stripe's own page; ManthanHR never sees card
  details. The providers' signed webhooks (`/api/v1/public/billing/razorpay`
  and `/api/v1/public/billing/stripe`) move the company onto the plan, and
  back to the lapsed plan (`HR_LAPSED_PLAN`, default trial) when it ends;
  each event counts once. Set prices and the providers' plan ids under
  `[billing]` in `config/defaults.toml` and the keys in
  `HR_RAZORPAY_KEY_ID`, `HR_RAZORPAY_KEY_SECRET`,
  `HR_RAZORPAY_WEBHOOK_SECRET`, `HR_STRIPE_SECRET_KEY` and
  `HR_STRIPE_WEBHOOK_SECRET`. With no keys, billing is off. The example
  prices are placeholders to change.
- **Licences for self-hosted servers.** `hr-server licence keygen` makes a
  key pair; keep the private key yourself and give servers the public key
  (`HR_LICENCE_PUBLIC_KEY`). `hr-server licence sign <private-key>
  <customer> <plan> <expires>` makes a licence for a customer
  (`HR_LICENCE_KEY`). A valid licence puts every company on that server
  on its plan; with `HR_LICENCE_REQUIRED=true`, a missing or expired one
  puts them on the lapsed plan. The Plan page shows when it ends. Like any
  software a customer runs itself, someone who edits the code can remove
  the check; it keeps honest customers on the plan they paid for.
- **White-label** (`branding.white_label`, on the Enterprise plan): the
  company's own logo (PNG, JPEG or WebP, checked by its bytes; SVG isn't
  taken), its own careers address such as careers.acme.com, and no
  "Hiring with ManthanHR" on its careers pages. For a careers address, the
  company adds a CNAME to the server, and the web front gets a certificate
  on demand after asking `/api/v1/public/domain-check?domain=...`, which
  says yes only for addresses a company has set (Caddy's `on_demand_tls`
  `ask` works with it).
- **HR systems** (`integrations.hris`, off). Connect Keka, Zoho People,
  Darwinbox or a webhook. A move to Hired sends the person, the job's
  department and hiring manager, and the accepted offer's joining date and
  pay; Bring in departments fills the job form's pick lists. Each system
  needs the company's own API access, and a small adapter (an n8n workflow
  is enough) turns ManthanHR's one JSON format into that system's API.

- **Scanned resumes.** Photos of a resume (PNG, JPEG, WebP, TIFF) and PDFs
  that are only pictures of pages are read with Tesseract text recognition
  (and Poppler's `pdftoppm` for PDFs), in English and Hindi. Turn it on
  with `HR_OCR=true`; the Docker image has both programs and turns it on.
  They run like ffmpeg does: no environment, a memory and time limit, the
  first five pages only, and a folder of their own that is removed after.
  A picture's type is checked by its bytes. Mail intake and ZIPs still
  take only documents, since pictures there are mostly logos, signatures
  and headshots.
- **Hindi for candidates.** The careers page, the candidate's own page,
  picking a time, tests, the reference form and the offer letter page can
  be read in English or Hindi; people pick it at the top, and a phone set
  to Hindi starts in Hindi. `careers.languages` sets which are offered.
  The team's own screens are in English. The words a company writes
  itself (job descriptions, the privacy notice, offer letters) stay as
  written.
- **Two-step sign-in** (`security.two_step`, on). Anyone can turn on a
  code from an authenticator app (Google Authenticator, Microsoft
  Authenticator, 1Password) in Settings and gets ten one-time recovery
  codes. Each code works once; five wrong tries end the attempt, and other
  devices are signed out when it's turned on. With
  `security.two_step_required`, everyone in the company has to set it up
  before using the app. An admin can reset it for someone who lost their
  phone, from Team; the change history records it. The phone app takes the
  code when signing in, and sends people to the web or desktop app to set
  it up.

- **Interviewers' calendars** (`interviews.calendar_sync`, on). Each person
  can connect their own Google Calendar or Outlook in Settings. ManthanHR
  asks only for free and busy times (`calendar.freebusy` from Google,
  `Calendars.ReadBasic` from Microsoft) and never sees meeting names or
  guests. Times offered to a candidate skip anyone's busy times, and the
  pick is checked again when the candidate chooses. It uses the same
  Google and Microsoft app as mail sign-in; add
  `<public_url>/api/v1/public/calendar-signin/callback` as a second
  redirect address, and for Google turn on the Calendar API.
- **Careers page builder** (`careers.builder`, on). Under Careers page, a
  company builds its jobs page from blocks (heading, text, list, numbers,
  quote, a YouTube or Vimeo link, and where the open jobs go) and adds up
  to ten questions to the apply form (short or long answer, yes or no, or
  pick one), for every job or for one job. Answers show on the candidate's
  page. Everything is shown as plain text, so nothing typed can run as code.
- **Talent pool emails** (`talent.campaigns`, on). On a job's Talent pool
  tab, HR sees past applicants who fit it and agreed to be kept on file,
  picks some, and gets one drafted email each with a link to the job. HR
  sends each from their own email and marks it sent; ManthanHR never
  sends them. People who said on their own page not to hear about other
  jobs, people already hired, and people emailed in the last 30 days
  (`talent.campaign_gap_days`) are left out.
- **Approvals on the phone.** The phone app has an Approvals tab, so hiring
  managers can approve or turn down jobs and offers on the go.

### Not built yet

- Putting interviews on interviewers' calendars (calendar sync reads busy
  times only), and automatic reminders to candidates, since ManthanHR
  doesn't message candidates by itself.
- Hindi for the team's own screens and emails, other Indian languages, and
  the AI interviewer speaking Hindi.

- A test of call recording with a real LiveKit Egress recorder. The code
  for it is built and tested against LiveKit's documented API with stand-ins;
  uploaded recordings are tested end to end.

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

To keep files in S3-style storage on the same machine instead of the
server's disk, set `HR_STORAGE=s3`, `HR_S3_ACCESS_KEY` and `HR_S3_SECRET_KEY`
in `.env` (make both up, for example with `openssl rand -hex 16` and
`openssl rand -hex 32`), then:

```
docker compose --profile s3 up -d
```

That adds SeaweedFS, a free, open-source S3-compatible store. The server
makes the bucket on its first start. MinIO works the same way; its images are
no longer published on Docker Hub, so the compose file uses SeaweedFS, but if
you already run MinIO, point `HR_S3_ENDPOINT` at it and leave the profile off.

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
- big uploads in pieces: resuming, wrong-size pieces, other companies, and a
  file reader that runs out of memory without taking the server down
  (`tests/uploads.rs`)
- recordings: encoding into streams, signed playback links, crafted video
  files, withdrawn consent and LiveKit's webhook (`tests/recordings.rs`,
  needs ffmpeg)
- job board feeds and posting, WhatsApp sending and Meta's webhook, and the
  agency portal, against stand-ins for a job board and Meta
  (`tests/phase3.rs`)
- reports, approvals, offer letters with a stand-in e-signature service,
  and referrals (`tests/hiring.rs`)
- the candidate's own page, data requests, picking a time, tests,
  references and background checks (`tests/candidate_side.rs`)
- billing against stand-ins for Razorpay and Stripe, licences,
  white-label and the HR system hand-over (`tests/business.rs`)
- scanned resumes read by text recognition (`tests/scans.rs`, needs
  tesseract and pdftoppm) and two-step sign-in (`tests/two_step.rs`)
- calendars against stand-ins for Google and Microsoft
  (`tests/calendars.rs`), the careers page builder
  (`tests/careers_builder.rs`) and talent pool emails (`tests/campaigns.rs`)
- row-level security (`tests/row_security.rs`), Gmail and Outlook sign-in
  against stand-ins for Google and Microsoft (`tests/mail_signin.rs`), and
  the meaning match and talent search (`tests/matching.rs`)

Set `TEST_DATABASE_URL` to use another database. To run the upload and
recording tests against S3-style storage too, set `HR_TEST_S3_ENDPOINT`,
`HR_TEST_S3_BUCKET`, `HR_TEST_S3_ACCESS_KEY` and `HR_TEST_S3_SECRET_KEY`.

## API

Everything is under `/api/v1`. Send the login token as
`Authorization: Bearer <token>`. The main groups are `auth`, `bootstrap`,
`org`, `users`, `flags`, `jobs`, `applications`, `candidates`, `intake`,
`audit`, `templates`, `interviews`, `recordings`, `media`, `uploads`, `scorecard-templates`, `ai`, `agent`,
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

## Mail sign-in

Connecting Gmail or Outlook by sign-in needs an OAuth app, made once by
whoever runs the server:

- **Google:** in Google Cloud console, make an OAuth client of type "Web
  application", turn on the Gmail API, add the scope `gmail.readonly`, and
  add the redirect address
  `https://<your server>/api/v1/public/mail-signin/callback`. Then set
  `HR_GOOGLE_CLIENT_ID` and `HR_GOOGLE_CLIENT_SECRET`.
- **Microsoft:** in Microsoft Entra ID, register an app with the same
  redirect address (type Web), add the delegated permissions `Mail.Read`,
  `User.Read` and `offline_access`, make a client secret, and set
  `HR_MICROSOFT_CLIENT_ID`, `HR_MICROSOFT_CLIENT_SECRET` and, for one
  organisation only, `HR_MICROSOFT_TENANT`.

Google asks apps that read Gmail to go through its verification before
other people's accounts can connect; until then only test users you list in
the console can. The connect buttons appear only when these are set.

## Big files

Big files never pass whole through the app server. This follows how large
sites handle uploads:

1. The app asks the server to start an upload (`POST /api/v1/uploads`). The
   server checks the size, the file type and the company's limits, and makes
   the storage key itself, under the company's own folder.
2. The file goes up in 8 MB pieces, three at a time. With S3-style storage
   each piece goes straight to the bucket with a link that lasts 15 minutes
   and takes exactly that piece's size. With local storage the pieces go to
   the server, which writes them to disk as they arrive.
3. A dropped connection only resends the pieces that didn't arrive. Closing
   the app and adding the same file again carries on where it stopped.
4. When every piece is there, the server joins them and a background job
   reads the file. Every resume is read in its own process with a memory and
   time limit (`HR_PARSE_MEMORY_MB`, default 1024, and `HR_PARSE_SECONDS`,
   default 45), so a file built to use all the memory only ends that process.
   A ZIP is read one resume at a time, with the round 2 limits on entries and
   unpacked size.

The web app, the desktop app and the phone app all send big files and ZIPs
this way. Small resumes still go up in one request. Unfinished uploads are
cleared after 24 hours. The largest ZIP is set by the
`limits.max_bulk_upload_mb` flag (2048 MB by default).

### Where files are kept

| Setting | Environment | Default | Meaning |
|---|---|---|---|
| `storage` | `HR_STORAGE` | `local` | `local` (the server's disk) or `s3` |
| `s3_endpoint` | `HR_S3_ENDPOINT` | | the address the server uses |
| `s3_public_endpoint` | `HR_S3_PUBLIC_ENDPOINT` | same | the address browsers and phones use, if different |
| `s3_region` | `HR_S3_REGION` | `us-east-1` | |
| `s3_bucket` | `HR_S3_BUCKET` | | |
| `s3_access_key`, `s3_secret_key` | `HR_S3_ACCESS_KEY`, `HR_S3_SECRET_KEY` | | |
| `s3_path_style` | `HR_S3_PATH_STYLE` | `true` | bucket in the path; use `false` for Amazon S3 |

Examples:

- **Amazon S3:** endpoint `https://s3.ap-south-1.amazonaws.com`, region
  `ap-south-1`, path style `false`.
- **Cloudflare R2:** endpoint `https://<account id>.r2.cloudflarestorage.com`,
  region `auto`.
- **Google Cloud Storage:** endpoint `https://storage.googleapis.com`, region
  `auto`, with an HMAC key made under Cloud Storage → Settings →
  Interoperability.
- **MinIO or SeaweedFS:** endpoint `http://minio:9000` (or the compose
  service), public endpoint the address people reach it at.

Browsers send pieces and fetch recording pieces straight from the bucket, so
the bucket needs a CORS rule for your app's address, for example:

```json
[{ "AllowedOrigins": ["https://hire.example.com", "tauri://localhost", "https://tauri.localhost"],
   "AllowedMethods": ["PUT", "GET"], "AllowedHeaders": ["*"], "MaxAgeSeconds": 3600 }]
```

Uploads straight to the bucket were tested against SeaweedFS (with the
server's own test suite and the compose file above). They weren't tested
against Amazon S3, R2, Google Cloud Storage or MinIO themselves; the signing
was checked against Amazon's published examples.

## Interview recordings

A recording is only taken when the interview was booked with recording on
and **every participant has agreed**. If someone withdraws, a recording in
progress stops. There are two ways in:

- **Record the call** from the interview page. The server asks LiveKit Egress
  to record the room to one MP4 file. Egress is a separate LiveKit service
  that runs next to your LiveKit server (see LiveKit's Egress docs). With S3
  storage, Egress uploads straight to your bucket. With local storage, give
  Egress a folder that is the same disk as the server's `data/files` folder
  (a shared volume) and set `HR_LIVEKIT_EGRESS_DIR` to that folder's path
  inside the Egress container.
- **Upload a recording** (MP4, MOV, WebM, MKV, M4A, MP3, WAV or Ogg, up to
  the `limits.max_recording_mb` flag, 4096 MB by default), sent in pieces
  like any big file.

To hear when a recording ends, add ManthanHR to LiveKit's webhook settings.
Without it the server checks with LiveKit every minute instead.

```yaml
webhook:
  api_key: <your LIVEKIT_API_KEY>
  urls:
    - https://hire.example.com/api/v1/public/livekit/webhook
```

Then the background worker turns the recording into adaptive streams (HLS),
the way video sites do: it cuts the file into one-minute pieces and encodes
every piece into every quality at once, one ffmpeg run each. Qualities are
360p, 720p and 1080p (never larger than the original) plus sound only. A
75-second 720p test recording takes about 7 seconds on 4 CPU cores. The
server needs `ffmpeg` installed (the Docker image has it).

| Setting | Environment | Default | Meaning |
|---|---|---|---|
| `transcode_memory_mb` | `HR_TRANSCODE_MEMORY_MB` | 2048 | memory for each ffmpeg run |
| `transcode_seconds` | `HR_TRANSCODE_SECONDS` | 600 | time for each ffmpeg run (one minute of one quality) |
| `transcode_parallel` | `HR_TRANSCODE_PARALLEL` | 0 | ffmpeg runs at once; 0 means one per CPU |
| `max_recording_minutes` | `HR_MAX_RECORDING_MINUTES` | 240 | longest recording |
| `ffmpeg`, `ffprobe` | `HR_FFMPEG`, `HR_FFPROBE` | from PATH | |

ffmpeg may only open ordinary video and audio files from local disk, with a
short list of common codecs. A file built to make it read other files, such
as a playlist or a concat list renamed to `.mp4`, is refused before anything
is decoded.

### Playback

Press Play on the interview page (web and desktop) or under Recordings on
the phone. The player switches quality as the connection changes. Safari and
iPhones play the streams natively, other browsers use hls.js, and Android
uses ExoPlayer.

A playback link is made by the server for one recording of one company and
lasts two hours. It is signed with the server's secret key, so it can't be
changed to another recording or company, or made to last longer. Only people
who may see the interview get a link: recruiters and admins of that company,
and team members who were in the call. Each link handed out is written to
the audit log. With S3 storage, the pieces are fetched straight from the
bucket with ten-minute links.

### Using a CDN

There's no CDN by default, and none is needed for a self-hosted install. The
streams are ready for one when you want it: put a CDN (for example
Cloudflare or CloudFront) in front of the server's `/api/v1/media/` path and
set `HR_MEDIA_BASE_URL` to the CDN's address. Pieces are sent with a cache
time that ends when the link does, and every address carries its own link,
so the CDN can cache pieces for a link's two hours and no longer. Don't let
the CDN cache anything else under `/api/v1`. With S3 storage the pieces come
from the bucket, so most storage services' own CDN option (R2's, or
CloudFront in front of S3) is the simpler choice.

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
