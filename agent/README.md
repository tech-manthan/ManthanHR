# AI interview agent

A small program that joins video interviews as an AI note-taker, screener or
coach. It runs next to your LiveKit server, not inside the desktop app.

## What it does in a call

1. It joins only interviews that have an AI agent picked. The HR server adds
   the agent to the call's join link; other calls never see it.
2. It says in the chat, and out loud if it can speak, the opening line the
   company wrote. That line must say it is an AI.
3. It asks the HR server whether every participant agreed. If anyone said no,
   it says so and leaves without listening.
4. It turns speech into text in memory. It keeps no audio.
5. Screener and coach agents that are set to speak talk with the candidate
   using the company's chosen chat, speech-to-text and voice models.
6. Every 20 seconds it checks consent again. If anyone changes their answer,
   it deletes its notes and leaves.
7. At the end it sends a summary (if a chat model is set) and the transcript
   (only if the interview asked for one). The server checks consent again
   before keeping either.

It never decides on hiring, and its instructions tell it not to ask about
age, family, religion, caste, health or disability.

## Models it can use

- Chat: any OpenAI-format service, Anthropic, Google Gemini, or a free local
  model through Ollama.
- Speech to text: Deepgram (nova-3 follows Hindi and English together), or
  any OpenAI-format Whisper service, including a local one.
- Voice: ElevenLabs or any OpenAI-format voice service.

Companies pick these in the app (Settings > AI models and AI agents). Keys
stay encrypted on the HR server and are sent to this program only for the
call.

## Run it

```
cp .env.example .env        # fill in LiveKit and the HR server's agent secret
docker build -t hr-agent .
docker run --env-file .env hr-agent
```

Without Docker (Python 3.10 or newer):

```
python -m venv .venv && . .venv/bin/activate
pip install -r requirements.txt
python -m hr_agent.main download-files
python -m hr_agent.main start
```

## Tests

```
pip install pytest
pytest
```

The tests use stand-ins for the HR server and the model provider. They cover
leaving when someone said no, deleting notes when someone changes their
answer, and saving a transcript only when the interview asked for one.

## Not done yet

- Recording audio or video to a file (LiveKit Egress). The consent rules for
  it are in place on the server.
- Testing in a real LiveKit call. This needs a LiveKit server, which wasn't
  available while this was built.
