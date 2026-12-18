# Google Forms

Google Forms runs a small script each time someone submits. Nothing is
installed on your computer.

1. In the form, add questions: Full name, Email, Phone, Skills, Years of
   experience, Resume (File upload), and a required checkbox
   "I agree to the privacy notice".
2. Open the form's menu (three dots) > **Script editor**.
3. Paste the script below, then put your server address and intake key at the top.
4. Click **Triggers** (the clock icon) > **Add trigger** > function `onSubmit`,
   event source "From form", event type "On form submit". Save and allow the
   permissions Google asks for (it needs to read the form and the uploaded
   resume in your Drive).
5. Send a test response and check the job in the app.

```javascript
const SERVER = 'https://YOUR-SERVER';
const KEY = 'hrk_PASTE_YOUR_KEY';

function onSubmit(e) {
  const answers = {};
  let resume = null;
  let consent = false;
  e.response.getItemResponses().forEach(function (r) {
    const q = r.getItem().getTitle();
    const a = r.getResponse();
    if (r.getItem().getType() === FormApp.ItemType.FILE_UPLOAD && a && a.length) {
      const file = DriveApp.getFileById(a[0]);
      resume = {
        filename: file.getName(),
        content_base64: Utilities.base64Encode(file.getBlob().getBytes()),
      };
    } else {
      answers[q] = Array.isArray(a) ? a.join(', ') : String(a);
      if (/agree|consent|privacy/i.test(q) && String(a).length) consent = true;
    }
  });
  const body = {
    source: 'google_forms',
    response_id: e.response.getId(),
    answers: answers,
    consent: consent,
  };
  if (resume) body.resume = resume;
  if (e.response.getRespondentEmail()) body.email = e.response.getRespondentEmail();
  const res = UrlFetchApp.fetch(SERVER + '/api/v1/public/intake', {
    method: 'post',
    contentType: 'application/json',
    headers: { 'X-Intake-Key': KEY },
    payload: JSON.stringify(body),
    muteHttpExceptions: true,
  });
  if (res.getResponseCode() >= 300) console.error(res.getContentText());
}
```

Resumes larger than the company's upload limit (20 MB unless changed) are
refused by the server. The script logs any error
under **Executions** in the script editor.
