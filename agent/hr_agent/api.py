"""Talks to the HR server's agent endpoints."""

from __future__ import annotations

import os
from dataclasses import dataclass, field
from typing import Any

import httpx


@dataclass
class Session:
    interview_id: str
    title: str
    status: str
    agent: dict[str, Any]
    providers: dict[str, dict[str, Any]] = field(default_factory=dict)
    may_record: bool = False
    may_transcribe: bool = False

    @property
    def everyone_agreed(self) -> bool:
        # The server sets may_* only when every participant said yes.
        return self.may_record or self.may_transcribe

    @classmethod
    def from_json(cls, d: dict[str, Any]) -> "Session":
        return cls(
            interview_id=str(d["interview_id"]),
            title=d.get("title", ""),
            status=d.get("status", ""),
            agent=d["agent"],
            providers=d.get("providers") or {},
            may_record=bool(d.get("may_record")),
            may_transcribe=bool(d.get("may_transcribe")),
        )


class NotesRefused(Exception):
    """The server would not keep the notes, for example because someone said no."""


class ServerApi:
    def __init__(self, base_url: str, secret: str, client: httpx.AsyncClient | None = None):
        if len(secret) < 24:
            raise ValueError("HR_AGENT_SECRET must be at least 24 characters and match the server's agent_secret")
        self.base = base_url.rstrip("/") + "/api/v1"
        self.headers = {"x-agent-secret": secret}
        self.client = client or httpx.AsyncClient(timeout=20)

    @classmethod
    def from_env(cls) -> "ServerApi":
        return cls(os.environ["HR_SERVER_URL"], os.environ["HR_AGENT_SECRET"])

    async def session(self, room: str) -> Session | None:
        r = await self.client.get(f"{self.base}/agent/sessions/{room}", headers=self.headers)
        if r.status_code == 404:
            return None
        r.raise_for_status()
        return Session.from_json(r.json())

    async def save_note(self, room: str, kind: str, body: str) -> None:
        r = await self.client.post(f"{self.base}/agent/sessions/{room}/notes", headers=self.headers, json={"kind": kind, "body": body})
        if r.status_code == 403:
            raise NotesRefused(r.json().get("error", "refused"))
        r.raise_for_status()
