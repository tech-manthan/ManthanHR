# Typeform, Jotform, Tally and n8n

These tools send a webhook on each response. Their raw webhook body doesn't
match the intake format, and they can't add the X-Intake-Key header in every
plan, so put a small n8n workflow in between. n8n is free to self-host.

## n8n workflow

1. **Webhook** node (POST). Copy its URL into the form tool's webhook settings.
2. **Code** node that turns the form tool's body into the intake format:

```javascript
// Typeform: answers are in body.form_response.answers
const r = $json.body.form_response || {};
const answers = {};
for (const a of r.answers || []) {
  const q = (r.definition.fields.find(f => f.id === a.field.id) || {}).title || a.field.id;
  answers[q] = a.text ?? a.email ?? a.phone_number ?? a.number ?? (a.boolean ? 'yes' : a.boolean === false ? 'no' : '') ?? a.file_url ?? '';
}
return [{ json: {
  source: 'typeform',
  response_id: r.token,
  answers,
  consent: Object.entries(answers).some(([q, a]) => /agree|consent|privacy/i.test(q) && a === 'yes'),
}}];
```

   For Jotform and Tally, the same idea: copy each question and answer into
   `answers` and pass the response id.
3. If a resume file URL comes in, add an **HTTP Request** node that downloads it
   (response format: File), then a **Code** node that sets
   `resume = { filename, content_base64: (await this.helpers.getBinaryDataBuffer(0, 'data')).toString('base64') }`.
4. **HTTP Request** node: POST to `https://YOUR-SERVER/api/v1/public/intake`,
   header `X-Intake-Key: hrk_...`, JSON body `{{$json}}`.

## Getting events out of the app

The app can also send each new applicant to n8n (Settings > Integrations >
webhook URL). The payload holds the job, the person's details, skills, score
and profile link, with an `X-HR-Event` header naming the event. Keep the
n8n webhook URL private, since anyone who has it can post to it.
