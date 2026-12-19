// An interview's recordings: start or stop recording the call, upload a
// recording, and play one. Playback is adaptive (HLS): the player picks
// 360p, 720p, 1080p or sound only to suit the connection, and switches as
// it changes. Links come from the server, are signed, and last two hours.

import { useEffect, useRef, useState } from 'react';
import type Hls from 'hls.js';
import { api, serverAddress } from '../api';
import { uploadInPieces } from '../bigUpload';
import { useSession } from '../session';
import { ErrorNote, useAction, useLoad } from './ui';
import { fmt } from '../util';

export interface Recording {
  id: string; status: 'recording' | 'waiting' | 'processing' | 'ready' | 'failed';
  source: 'livekit' | 'upload'; duration_s: number | null; error: string | null; created_at: string; qualities: string[];
}
interface PlayLink { url: string; expires_at: string; qualities: string[] }

export const RECORDING_TYPES = '.mp4,.m4a,.mov,.webm,.mkv,.mp3,.wav,.ogg';

export function statusText(r: Recording): string {
  switch (r.status) {
    case 'recording': return 'Recording now';
    case 'waiting': case 'processing': return 'Preparing for playback';
    case 'ready': return r.duration_s ? fmt.duration(r.duration_s) : 'Ready';
    default: return 'Could not be prepared';
  }
}

/** Plays an HLS address: natively where the browser can (Safari, iPhone),
 *  otherwise with hls.js, which is loaded only when needed. */
export function HlsPlayer({ src, audioOnly }: { src: string; audioOnly?: boolean }) {
  const ref = useRef<HTMLVideoElement>(null);
  const [err, setErr] = useState('');
  useEffect(() => {
    const v = ref.current;
    if (!v) return;
    let hls: Hls | null = null;
    let gone = false;
    if (v.canPlayType('application/vnd.apple.mpegurl')) {
      v.src = src;
    } else {
      import('hls.js').then(({ default: H }) => {
        if (gone) return;
        if (!H.isSupported()) { setErr('This browser can\u2019t play recordings.'); return; }
        hls = new H({ maxBufferLength: 30 });
        hls.on(H.Events.ERROR, (_e, d) => { if (d.fatal) setErr('The recording stopped loading. Close it and press Play again.'); });
        hls.loadSource(src);
        hls.attachMedia(v);
      });
    }
    return () => { gone = true; hls?.destroy(); v.removeAttribute('src'); };
  }, [src]);
  return (
    <div className="col gap8">
      <video ref={ref} controls playsInline style={{ width: '100%', maxHeight: audioOnly ? 60 : 420, background: '#000', borderRadius: 8 }} />
      {err && <span className="small" style={{ color: 'var(--red)' }}>{err}</span>}
    </div>
  );
}

export default function Recordings({ interviewId, live, allowed, amIn }: { interviewId: string; live: boolean; allowed: boolean; amIn: boolean }) {
  const { can } = useSession();
  const { run, busy } = useAction();
  const list = useLoad(() => api.get<Recording[]>(`/interviews/${interviewId}/recordings`), [interviewId]);
  const [playing, setPlaying] = useState<{ id: string; url: string; audio: boolean } | null>(null);
  const [progress, setProgress] = useState('');
  const fileRef = useRef<HTMLInputElement>(null);
  const rows = list.data || [];
  const busyRow = rows.some((r) => r.status === 'recording' || r.status === 'waiting' || r.status === 'processing');

  // Refresh while something is being recorded or prepared.
  useEffect(() => {
    if (!busyRow) return;
    const t = setInterval(() => list.reload(), 5000);
    return () => clearInterval(t);
  }, [busyRow]); // eslint-disable-line react-hooks/exhaustive-deps

  const play = (r: Recording, audio = false) => run(async () => {
    const l = await api.get<PlayLink>(`/recordings/${r.id}/play`);
    const url = l.url.startsWith('/') ? `${serverAddress()}${l.url}` : l.url;
    setPlaying({ id: r.id, url, audio });
  });
  const upload = (f: File) => run(async () => {
    setProgress('Starting…');
    try {
      await uploadInPieces({ interview_id: interviewId }, f, { onProgress: (p) => setProgress(p.stage === 'sending' ? `Sending ${Math.round((p.sent / p.total) * 100)}%` : 'Sent. Preparing for playback…') });
    } finally { setProgress(''); list.reload(); }
  }, 'Recording sent. It will be ready to play in a few minutes.');

  const recordingNow = rows.some((r) => r.status === 'recording');
  return (
    <section className="card col gap16" aria-label="Recordings">
      <div className="row wrap">
        <h2 className="h3 grow">Recordings</h2>
        {live && allowed && (amIn || can('recruiter')) && (recordingNow
          ? <button className="btn s sm" disabled={busy} onClick={() => run(async () => { await api.post(`/interviews/${interviewId}/recording/stop`); list.reload(); }, 'Recording stopped. It will be ready to play in a few minutes.')}>Stop recording</button>
          : <button className="btn sm" disabled={busy} onClick={() => run(async () => { await api.post(`/interviews/${interviewId}/recording/start`); list.reload(); }, 'Recording the call')}>Record the call</button>)}
        {allowed && can('recruiter') && <>
          <button className="btn s sm" disabled={busy || !!progress} onClick={() => fileRef.current?.click()}>Upload a recording</button>
          <input ref={fileRef} type="file" hidden accept={RECORDING_TYPES} onChange={(e) => { const f = e.target.files?.[0]; e.target.value = ''; if (f) upload(f); }} />
        </>}
      </div>
      {!allowed && <p className="mu small">Recording is possible only when the interview asks for it and everyone has agreed.</p>}
      {progress && <p className="small" role="status">{progress}</p>}
      {list.error && <ErrorNote error={list.error} retry={list.reload} />}
      {rows.length === 0 && !list.loading && <p className="mu">No recordings yet.</p>}
      {rows.map((r) => (
        <div key={r.id} className="col gap8">
          <div className="row wrap">
            <span className="grow col" style={{ gap: 0 }}>
              <span className="strong small">{r.source === 'livekit' ? 'Call recording' : 'Uploaded recording'} · {fmt.dateTime(r.created_at)}</span>
              <span className="mu small">{statusText(r)}{r.status === 'ready' && r.qualities.length ? ` · ${r.qualities.filter((q) => q !== 'audio').join(', ') || 'sound only'}` : ''}</span>
              {r.status === 'failed' && r.error && <span className="small" style={{ color: 'var(--red)' }}>{r.error}</span>}
            </span>
            {r.status === 'ready' && <>
              <button className="btn sm" disabled={busy} onClick={() => play(r)}>Play</button>
              {r.qualities.includes('audio') && r.qualities.length > 1 && <button className="btn s sm" disabled={busy} onClick={() => play(r, true)}>Sound only</button>}
            </>}
            {can('admin') && r.status !== 'recording' && <button className="btn s sm" disabled={busy} onClick={() => { if (window.confirm('Delete this recording for good?')) run(async () => { await api.del(`/recordings/${r.id}`); if (playing?.id === r.id) setPlaying(null); list.reload(); }, 'Recording deleted'); }}>Delete</button>}
          </div>
          {playing?.id === r.id && <HlsPlayer key={playing.url + playing.audio} src={playing.audio ? playing.url.replace(/master\.m3u8$/, 'audio/index.m3u8') : playing.url} audioOnly={playing.audio} />}
        </div>
      ))}
    </section>
  );
}
