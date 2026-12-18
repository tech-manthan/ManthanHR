import { useCallback, useEffect, useRef, useState } from 'react';
import { Link, useNavigate, useParams } from 'react-router-dom';
import { Participant, Room as LkRoom, RoomEvent, Track, type RemoteTrack } from 'livekit-client';
import { api, ApiError } from '../api';
import { ErrorNote, Icon, Loading } from '../components/ui';
import { initials } from '../util';

interface JoinInfo { room: string; token: string; url: string }

/** The video call. Staff come in from the app, candidates from their private link. */
export default function Room({ guest }: { guest?: boolean }) {
  const { id, token } = useParams();
  const nav = useNavigate();
  const [title, setTitle] = useState('Interview');
  const [needConsent, setNeedConsent] = useState<string | null>(null);
  const [err, setErr] = useState<string | null>(null);
  const [join, setJoin] = useState<JoinInfo | null>(null);
  const back = guest ? `/interview/${token}` : `/interviews/${id}`;

  const getJoin = useCallback(async () => {
    setErr(null);
    try {
      if (guest) {
        const info = await api.publicGet<any>(`/public/interviews/${token}`);
        setTitle(info.title);
        setJoin(await api.publicPost<JoinInfo>(`/public/interviews/${token}/join`));
      } else {
        const d = await api.get<any>(`/interviews/${id}`);
        setTitle(d.interview.title);
        setJoin(await api.post<JoinInfo>(`/interviews/${id}/join`));
      }
    } catch (e) {
      if (e instanceof ApiError && e.code === 'consent_needed') {
        if (guest) { nav(back, { replace: true }); return; }
        try { const d = await api.get<any>(`/interviews/${id}`); setNeedConsent(d.interview.record && d.interview.transcribe ? 'recorded and transcribed' : d.interview.record ? 'recorded' : 'transcribed'); }
        catch { setNeedConsent('recorded or transcribed'); }
      } else setErr((e as Error).message);
    }
  }, [guest, token, id, nav, back]);

  useEffect(() => { getJoin(); }, [getJoin]);

  if (needConsent && !join) {
    return (
      <div className="room"><div className="room-body" style={{ alignItems: 'center', justifyContent: 'center' }}>
        <div className="card col gap16" style={{ maxWidth: 480, color: 'var(--text)' }}>
          <h1 className="h2">Before you join</h1>
          <p>This interview may be {needConsent}, and an AI note-taker may join. Do you agree? You can say no and still join. If anyone says no, nothing is kept.</p>
          <div className="row wrap">
            <button className="btn" onClick={async () => { await api.post(`/interviews/${id}/consent`, { agree: true }); setNeedConsent(null); getJoin(); }}>I agree</button>
            <button className="btn s" onClick={async () => { await api.post(`/interviews/${id}/consent`, { agree: false }); setNeedConsent(null); getJoin(); }}>No, join without it</button>
          </div>
        </div>
      </div></div>
    );
  }
  if (err) return <div className="room"><div className="room-body col" style={{ maxWidth: 560, margin: '40px auto' }}><ErrorNote error={err} retry={getJoin} /><Link to={back} style={{ color: '#A5B4FC' }}>← Back</Link></div></div>;
  if (!join) return <div className="room"><Loading label="Connecting to the call" /></div>;
  return <Call info={join} title={title} onLeave={() => nav(back)} />;
}

function Call({ info, title, onLeave }: { info: JoinInfo; title: string; onLeave: () => void }) {
  const roomRef = useRef<LkRoom | null>(null);
  const audioBox = useRef<HTMLDivElement>(null);
  const [people, setPeople] = useState<Participant[]>([]);
  const [speaking, setSpeaking] = useState<Set<string>>(new Set());
  const [mic, setMic] = useState(true);
  const [cam, setCam] = useState(true);
  const [share, setShare] = useState(false);
  const [err, setErr] = useState<string | null>(null);
  const [state, setState] = useState('Connecting');
  const [, force] = useState(0);
  const started = useRef(Date.now());
  const [elapsed, setElapsed] = useState('0:00');

  useEffect(() => {
    const t = window.setInterval(() => {
      const s = Math.floor((Date.now() - started.current) / 1000);
      setElapsed(`${Math.floor(s / 60)}:${String(s % 60).padStart(2, '0')}`);
    }, 1000);
    return () => window.clearInterval(t);
  }, []);

  useEffect(() => {
    const room = new LkRoom({ adaptiveStream: true, dynacast: true });
    roomRef.current = room;
    const sync = () => { setPeople([room.localParticipant, ...Array.from(room.remoteParticipants.values())]); force((n) => n + 1); };
    room
      .on(RoomEvent.ParticipantConnected, sync)
      .on(RoomEvent.ParticipantDisconnected, sync)
      .on(RoomEvent.TrackSubscribed, (track: RemoteTrack) => {
        if (track.kind === Track.Kind.Audio && audioBox.current) audioBox.current.appendChild(track.attach());
        sync();
      })
      .on(RoomEvent.TrackUnsubscribed, (track: RemoteTrack) => { track.detach().forEach((el) => el.remove()); sync(); })
      .on(RoomEvent.LocalTrackPublished, sync)
      .on(RoomEvent.LocalTrackUnpublished, sync)
      .on(RoomEvent.TrackMuted, sync)
      .on(RoomEvent.TrackUnmuted, sync)
      .on(RoomEvent.ActiveSpeakersChanged, (s: Participant[]) => setSpeaking(new Set(s.map((p) => p.identity))))
      .on(RoomEvent.Reconnecting, () => setState('Reconnecting'))
      .on(RoomEvent.Reconnected, () => setState('Live'))
      .on(RoomEvent.Disconnected, () => setState('Left'));
    (async () => {
      try {
        await room.connect(info.url, info.token);
        setState('Live');
        sync();
        try { await room.localParticipant.enableCameraAndMicrophone(); }
        catch { setErr("Couldn't open your camera or microphone. Check that the browser may use them."); setCam(false); setMic(false); }
        sync();
      } catch (e) {
        setErr(`Couldn't connect to the call: ${(e as Error).message}`);
      }
    })();
    return () => { room.disconnect(); };
  }, [info.url, info.token]);

  const toggle = async (kind: 'mic' | 'cam' | 'share') => {
    const lp = roomRef.current?.localParticipant;
    if (!lp) return;
    try {
      if (kind === 'mic') { await lp.setMicrophoneEnabled(!mic); setMic(!mic); }
      if (kind === 'cam') { await lp.setCameraEnabled(!cam); setCam(!cam); }
      if (kind === 'share') { await lp.setScreenShareEnabled(!share); setShare(!share); }
    } catch (e) { setErr((e as Error).message); }
  };

  const agentHere = people.some((p) => isAgent(p));

  return (
    <div className="room">
      <header className="room-top">
        <button className="btn s sm" onClick={() => { roomRef.current?.disconnect(); onLeave(); }}>← Leave</button>
        <span className="strong grow">{title}</span>
        <span className="bd" style={{ background: state === 'Live' ? '#123524' : '#3A2A10', color: state === 'Live' ? '#6CE9A6' : '#FEC84B' }}>{state} · {elapsed}</span>
      </header>
      <div className="room-body">
        <div className="tiles">
          {people.map((p) => <Tile key={p.identity} p={p} speaking={speaking.has(p.identity)} local={p === roomRef.current?.localParticipant} />)}
        </div>
        <aside className="room-side">
          <h2 className="h3" style={{ color: '#fff' }}>In this call</h2>
          {people.map((p) => <span key={p.identity} className="row gap8"><span className="av sm">{isAgent(p) ? 'AI' : initials(p.name || p.identity)}</span>{p.name || p.identity}{isAgent(p) ? ' (AI agent)' : ''}</span>)}
          {agentHere && <div className="note" style={{ background: '#1E2A4A', color: '#C7D2FE' }}>An AI agent is in this call. It said who it is when it joined. It keeps notes only if everyone agreed, and the notes appear on the interview page after the call.</div>}
          <ErrorNote error={err} />
        </aside>
      </div>
      <div ref={audioBox} hidden />
      <footer className="room-bar">
        <button className={`btn s${mic ? '' : ' off'}`} onClick={() => toggle('mic')}><Icon name="mic" />{mic ? 'Mute' : 'Unmute'}</button>
        <button className={`btn s${cam ? '' : ' off'}`} onClick={() => toggle('cam')}><Icon name="cam" />{cam ? 'Camera off' : 'Camera on'}</button>
        <button className="btn s hide-mobile" onClick={() => toggle('share')}><Icon name="screen" />{share ? 'Stop sharing' : 'Share screen'}</button>
        <button className="btn d" onClick={() => { roomRef.current?.disconnect(); onLeave(); }}><Icon name="leave" />Leave call</button>
      </footer>
    </div>
  );
}

function isAgent(p: Participant): boolean {
  return !!(p as any).isAgent || p.identity.startsWith('agent');
}

function Tile({ p, speaking, local }: { p: Participant; speaking: boolean; local: boolean }) {
  const video = useRef<HTMLVideoElement>(null);
  const pub = p.getTrackPublication(Track.Source.ScreenShare) || p.getTrackPublication(Track.Source.Camera);
  const track = pub && !pub.isMuted ? pub.track : undefined;
  useEffect(() => {
    const el = video.current;
    if (track && el) { track.attach(el); return () => { track.detach(el); }; }
  }, [track]);
  return (
    <div className={`tile${speaking ? ' speaking' : ''}`}>
      {track ? <video ref={video} autoPlay playsInline muted={local} /> : <span className="av lg">{isAgent(p) ? 'AI' : initials(p.name || p.identity)}</span>}
      <span className="label">{p.name || p.identity}{local ? ' (you)' : ''}{isAgent(p) ? ' · AI agent' : ''}</span>
    </div>
  );
}
