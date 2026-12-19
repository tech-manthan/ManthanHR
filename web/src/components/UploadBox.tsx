import { useRef, useState } from 'react';
import { api } from '../api';
import { uploadInPieces, needsPieces } from '../bigUpload';
import { ErrorNote, Icon } from './ui';

interface Report { added: number; merged: number; skipped: number; failed: number; items: { item: string; outcome: string; message: string }[] }

/** Drop resumes (PDF, Word, text or ZIP), or a CSV or Excel sheet of candidates, for one job. */
export default function UploadBox({ jobId, onDone }: { jobId: string; onDone?: () => void }) {
  const input = useRef<HTMLInputElement>(null);
  const [over, setOver] = useState(false);
  const [busy, setBusy] = useState('');
  const [report, setReport] = useState<Report | null>(null);
  const [err, setErr] = useState<string | null>(null);

  const send = async (files: File[]) => {
    if (!files.length) return;
    setErr(null); setReport(null);
    const sheets = files.filter((f) => /\.(csv|xlsx|xls)$/i.test(f.name));
    const big = files.filter((f) => !sheets.includes(f) && needsPieces(f));
    const resumes = files.filter((f) => !sheets.includes(f) && !big.includes(f));
    const total: Report = { added: 0, merged: 0, skipped: 0, failed: 0, items: [] };
    try {
      // Send resumes in small batches (at most 20 files or 40 MB) so a big folder doesn't time out.
      const batches: File[][] = [];
      for (const f of resumes) {
        const last = batches[batches.length - 1];
        if (last && last.length < 20 && last.reduce((n, x) => n + x.size, 0) + f.size <= 40 * 1024 * 1024) last.push(f);
        else batches.push([f]);
      }
      let done = 0;
      for (const batch of batches) {
        done += batch.length;
        setBusy(`Reading ${done} of ${resumes.length}…`);
        const fd = new FormData();
        batch.forEach((f) => fd.append('files', f, f.name));
        const r = await api.post<Report>(`/jobs/${jobId}/upload`, fd);
        total.added += r.added; total.merged += r.merged; total.skipped += r.skipped; total.failed += r.failed; total.items.push(...r.items);
      }
      // ZIPs and big files go up in pieces and are read in the background.
      for (const f of big) {
        const s = await uploadInPieces(jobId, f, {
          onProgress: (p) => setBusy(p.stage === 'sending'
            ? `Sending ${f.name}: ${Math.floor((p.sent / p.total) * 100)}%`
            : `Reading ${f.name}…`),
        });
        const r = s.report || {};
        total.added += r.added || 0; total.merged += r.merged || 0; total.skipped += r.skipped || 0; total.failed += r.failed || 0;
        if (Array.isArray(r.items)) total.items.push(...r.items);
      }
      for (const s of sheets) {
        setBusy(`Importing ${s.name}…`);
        const fd = new FormData();
        fd.append('file', s, s.name);
        const r = (await api.post<any>(`/jobs/${jobId}/import`, fd)).report || {};
        total.added += r.added || 0; total.merged += r.merged || 0; total.skipped += r.skipped || 0; total.failed += r.failed || 0;
        if (Array.isArray(r.items)) total.items.push(...r.items);
      }
      setReport(total);
      onDone?.();
    } catch (e) {
      setErr((e as Error).message);
      if (total.items.length) setReport(total);
    } finally {
      setBusy('');
    }
  };

  return (
    <div className="col">
      <div
        className={`drop${over ? ' on' : ''}`}
        role="button" tabIndex={0}
        onClick={() => input.current?.click()}
        onKeyDown={(e) => (e.key === 'Enter' || e.key === ' ') && input.current?.click()}
        onDragOver={(e) => { e.preventDefault(); setOver(true); }}
        onDragLeave={() => setOver(false)}
        onDrop={(e) => { e.preventDefault(); setOver(false); send(Array.from(e.dataTransfer.files)); }}
      >
        <Icon name="upload" size={24} />
        <p className="strong" style={{ marginTop: 8 }}>{busy || 'Drop PDF, Word or ZIP files here, or click to pick them'}</p>
        <p className="mu small">or a CSV or Excel sheet of candidates with a header row.</p>
        <input ref={input} type="file" multiple hidden accept=".pdf,.doc,.docx,.txt,.rtf,.odt,.zip,.csv,.xlsx,.xls" onChange={(e) => { send(Array.from(e.target.files || [])); e.target.value = ''; }} />
      </div>
      <ErrorNote error={err} />
      {report && (
        <div className="note ok col gap4">
          <span className="strong">{report.added} added, {report.merged} matched to people already here, {report.skipped} skipped, {report.failed} couldn't be read.</span>
          {report.items.filter((i) => i.outcome === 'failed' || i.outcome === 'skipped').slice(0, 8).map((i, n) => <span key={n} className="small">{i.item}: {i.message || i.outcome}</span>)}
        </div>
      )}
    </div>
  );
}
