# Microsoft Forms (Teams forms)

Microsoft Forms has no script editor, so Power Automate does the sending.
Forms with a file upload question save files to the form owner's OneDrive or
SharePoint.

1. Go to make.powerautomate.com > **Create** > **Automated cloud flow**.
2. Trigger: **When a new response is submitted** (Microsoft Forms). Pick the form.
3. Add **Get response details** (Microsoft Forms) with the same form and the
   Response Id from the trigger.
4. If the form has a resume upload question:
   - Add **Parse JSON** on the upload question's answer (it is a list of files).
     Use this schema: `{"type":"array","items":{"type":"object","properties":{"name":{"type":"string"},"id":{"type":"string"}}}}`
   - Add **Get file content** (OneDrive for Business) with the file id from the
     first item.
5. Add **HTTP** (Premium connector) or, without Premium, **Send an HTTP request**
   from a custom connector your IT team allows:
   - Method POST, URI `https://YOUR-SERVER/api/v1/public/intake`
   - Headers: `X-Intake-Key: hrk_...` and `Content-Type: application/json`
   - Body (fill in from the dynamic content picker):

```json
{
  "source": "microsoft_forms",
  "response_id": "@{triggerOutputs()?['body/resourceData/responseId']}",
  "name": "<Full name answer>",
  "email": "<Email answer>",
  "phone": "<Phone answer>",
  "skills": "<Skills answer>",
  "experience": "<Years answer>",
  "consent": true,
  "resume": {
    "filename": "<file name from Parse JSON>",
    "content_base64": "@{body('Get_file_content')?['$content']}"
  }
}
```

Only set `"consent": true` when the form has a required "I agree to the
privacy notice" question, since the form can't be sent without it. Leave out
`resume` if the form has no upload question.

The HTTP action needs a Power Automate Premium licence. If your company doesn't
have one, an n8n workflow can do the same job (see other-tools.md).
