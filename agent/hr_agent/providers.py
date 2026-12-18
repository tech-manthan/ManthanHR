"""Turns the company's chosen providers into LiveKit plugin objects.

Every chat model is reached through its OpenAI-format endpoint, so one plugin
covers OpenAI, OpenRouter, Groq, vLLM, Anthropic, Gemini and Ollama."""

from __future__ import annotations

from typing import Any


def openai_base(p: dict[str, Any]) -> str:
    kind, base = p["kind"], (p.get("base_url") or "").rstrip("/")
    if kind == "anthropic":
        return (base or "https://api.anthropic.com") + "/v1"
    if kind == "gemini":
        return (base or "https://generativelanguage.googleapis.com") + "/v1beta/openai"
    if kind == "ollama":
        return (base or "http://localhost:11434") + "/v1"
    if kind == "openai_compatible":
        return base
    raise ValueError(f"{kind} isn't a chat model provider")


def make_llm(p: dict[str, Any] | None, model: str):
    if not p:
        return None
    from livekit.plugins import openai

    return openai.LLM(model=model, base_url=openai_base(p), api_key=p.get("api_key") or "none")


def make_stt(p: dict[str, Any] | None, model: str, vad=None):
    if not p:
        return None
    from livekit.agents import stt as lk_stt

    kind = p["kind"]
    if kind == "deepgram":
        from livekit.plugins import deepgram

        base = (p.get("base_url") or "https://api.deepgram.com").rstrip("/") + "/v1/listen"
        model = model or "nova-3"
        # nova-3 "multi" follows speakers who switch between Hindi and English.
        lang = "multi" if model.startswith("nova-3") else "en-IN"
        s = deepgram.STT(model=model, language=lang, api_key=p.get("api_key"), base_url=base)
    elif kind in ("openai_compatible", "ollama"):
        from livekit.plugins import openai

        s = openai.STT(model=model or "whisper-1", base_url=openai_base(p), api_key=p.get("api_key") or "none")
    else:
        raise ValueError(f"{kind} can't be used for speech to text here")
    if not s.capabilities.streaming:
        if vad is None:
            from livekit.plugins import silero

            vad = silero.VAD.load()
        s = lk_stt.StreamAdapter(stt=s, vad=vad)
    return s


def make_tts(p: dict[str, Any] | None, voice: str):
    if not p:
        return None
    kind = p["kind"]
    if kind == "elevenlabs":
        from livekit.plugins import elevenlabs

        base = (p.get("base_url") or "https://api.elevenlabs.io").rstrip("/") + "/v1"
        kw = {"voice_id": voice} if voice else {}
        return elevenlabs.TTS(api_key=p.get("api_key"), base_url=base, **kw)
    if kind == "openai_compatible":
        from livekit.plugins import openai

        return openai.TTS(voice=voice or "alloy", base_url=openai_base(p), api_key=p.get("api_key") or "none")
    raise ValueError(f"{kind} can't be used for text to speech here")
