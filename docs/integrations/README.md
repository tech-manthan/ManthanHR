# Getting applicants in from forms and other tools

Every outside form sends applicants to one address on your server:

    POST https://YOUR-SERVER/api/v1/public/intake
    Header: X-Intake-Key: hrk_...

## 1. Make an intake key

An admin makes one key per form (Settings > Intake keys in the app, or the API):

    POST /api/v1/intake/keys
    { "name": "Backend job form", "job_id": "<job id>", "source": "google_forms" }

The answer shows the key once. Copy it into the form's script or flow. If it
leaks, revoke it (DELETE /api/v1/intake/keys/<id>) and make a new one.

## 2. What to send

    {
      "job_id": "<optional, the key's job is used otherwise>",
      "response_id": "<the form's own response id, so a resend is skipped>",
      "name": "Asha Rao", "email": "asha@example.com", "phone": "9876543210",
      "location": "Pune", "skills": "Rust, SQL", "experience": "5",
      "profile_url": "https://...",
      "resume": { "filename": "asha.pdf", "content_base64": "..." },
      "answers": { "Any question": "Any answer" },
      "consent": true
    }

- Only `consent` and one of email or phone are required. Unknown questions go
  in `answers`; the server maps common ones (name, email, phone, skills,
  experience, location) by their wording.
- Add a required yes/no question such as "I agree to the privacy notice". The
  server refuses an applicant without consent, as India's DPDP Act expects.
- The same person applying twice (same email or phone) is merged, not duplicated.

## Guides

- [Google Forms](google-forms.md)
- [Microsoft Forms](microsoft-forms.md)
- [Typeform, Jotform, Tally and n8n](other-tools.md)
