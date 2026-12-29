//! Turning an interview recording into adaptive HLS streams, the way video
//! sites do it: the file is cut into one-minute pieces, and every piece is
//! encoded into every quality at the same time by separate ffmpeg runs.
//! Each run has its own memory and time limit, and ffmpeg is only allowed to
//! read ordinary video and audio files from local disk, so a file made to
//! trick it (a playlist pointing at /etc/passwd, say) is refused.

use anyhow::{anyhow, bail, Context, Result};
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use hmac::{Hmac, Mac};
use serde::Serialize;
use sha2::Sha256;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use uuid::Uuid;

/// The only kinds of file ffmpeg may open: MP4/MOV/M4A, Matroska/WebM, Ogg,
/// WAV and MP3. Playlists, concat lists, image sequences and the like are
/// refused before any decoding starts.
pub const FORMATS: &str = "mov,matroska,webm,ogg,wav,mp3";
/// The only decoders ffmpeg may use: the usual video and audio codecs of
/// calls and phone recordings. Rarely used decoders, where most of ffmpeg's
/// security bugs have been found, are never reached.
pub const DECODERS: &str = "h264,hevc,vp8,vp9,av1,libdav1d,mpeg4,aac,aac_fixed,opus,libopus,vorbis,mp3,mp3float,flac,pcm_s16le,pcm_s24le,pcm_s32le,pcm_f32le,pcm_u8,pcm_mulaw,pcm_alaw";
/// Bigger pictures than this are refused (a 4K call is 3840 wide).
pub const MAX_SIDE: u32 = 4096;
/// Every stream piece is this long; a chunk holds ten of them.
pub const SEGMENT_SECONDS: u32 = 6;
pub const CHUNK_SECONDS: u32 = 60;

#[derive(Debug, Clone)]
pub struct Probe {
    pub format: String,
    pub duration: f64,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub has_audio: bool,
}

#[derive(Debug, Clone, Serialize, serde::Deserialize, PartialEq)]
pub struct Rendition {
    /// "360p", "720p", "1080p" or "audio".
    pub name: String,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub video_kbps: u32,
    pub audio_kbps: u32,
    /// For the master playlist.
    pub codecs: String,
}

const LADDER: [(&str, u32, u32, &str, &str); 3] = [
    ("360p", 360, 800, "3.0", "avc1.4d401e"),
    ("720p", 720, 2800, "3.1", "avc1.4d401f"),
    ("1080p", 1080, 5000, "4.0", "avc1.4d4028"),
];

pub fn rendition_names() -> [&'static str; 4] {
    ["360p", "720p", "1080p", "audio"]
}

fn even(v: f64) -> u32 {
    let v = v.round() as u32;
    (v + (v % 2)).max(2)
}

/// Which qualities to make: every video size up to the source's own (never
/// blown up past it), plus audio only.
pub fn plan(p: &Probe) -> Result<Vec<Rendition>> {
    let mut out = vec![];
    if let (Some(w), Some(h)) = (p.width, p.height) {
        if w > 0 && h > 0 {
            let mut picked: Vec<(&str, u32, u32, &str)> = LADDER.iter().filter(|r| r.1 <= h).map(|r| (r.0, r.1, r.2, r.4)).collect();
            if picked.is_empty() {
                // Smaller than 360p: one stream at its own size.
                picked.push(("360p", even(h as f64), 800, "avc1.4d401e"));
            }
            for (name, height, kbps, codec) in picked {
                let width = even(w as f64 * height as f64 / h as f64);
                let audio_kbps = if p.has_audio { 128 } else { 0 };
                out.push(Rendition {
                    name: name.into(), width: Some(width), height: Some(height), video_kbps: kbps, audio_kbps,
                    codecs: if p.has_audio { format!("{codec},mp4a.40.2") } else { codec.into() },
                });
            }
        }
    }
    if p.has_audio {
        out.push(Rendition { name: "audio".into(), width: None, height: None, video_kbps: 0, audio_kbps: 96, codecs: "mp4a.40.2".into() });
    }
    if out.is_empty() {
        bail!("the file has no sound or picture that can be played");
    }
    Ok(out)
}

/// The top playlist that lets a player switch quality as the connection
/// changes. Built from the recording's row, so it never sits in storage.
pub fn master_playlist(rs: &[Rendition]) -> String {
    let mut s = String::from("#EXTM3U\n#EXT-X-VERSION:3\n#EXT-X-INDEPENDENT-SEGMENTS\n");
    for r in rs {
        let bw = ((r.video_kbps + r.audio_kbps) as u64 * 1100).max(64_000);
        s.push_str(&format!("#EXT-X-STREAM-INF:BANDWIDTH={bw},CODECS=\"{}\"", r.codecs));
        if let (Some(w), Some(h)) = (r.width, r.height) {
            s.push_str(&format!(",RESOLUTION={w}x{h}"));
        }
        s.push_str(&format!("\n{}/index.m3u8\n", r.name));
    }
    s
}

/// Is `name` a stream piece file this module writes (c0003_0007.ts)?
pub fn is_segment_name(name: &str) -> bool {
    let b = name.as_bytes();
    b.len() == 13 && b[0] == b'c' && b[1..5].iter().all(u8::is_ascii_digit) && b[5] == b'_'
        && b[6..10].iter().all(u8::is_ascii_digit) && name.ends_with(".ts")
}

pub struct Limits {
    pub ffmpeg: PathBuf,
    pub ffprobe: PathBuf,
    pub memory_mb: u64,
    pub seconds: u64,
    pub parallel: usize,
}

impl Limits {
    pub fn from_settings(s: &crate::config::Settings) -> Result<Limits> {
        let parallel = if s.transcode_parallel == 0 {
            std::thread::available_parallelism().map(|n| n.get()).unwrap_or(2)
        } else { s.transcode_parallel };
        Ok(Limits {
            ffmpeg: find_program(&s.ffmpeg).context("ffmpeg isn't installed on this server (set HR_FFMPEG)")?,
            ffprobe: find_program(&s.ffprobe).context("ffprobe isn't installed on this server (set HR_FFPROBE)")?,
            memory_mb: s.transcode_memory_mb.max(256),
            seconds: s.transcode_seconds.max(10),
            parallel: parallel.clamp(1, 32),
        })
    }
}

/// The full path of a program, looked up now, because ffmpeg runs with an
/// empty environment (no PATH).
pub fn find_program(name: &str) -> Result<PathBuf> {
    let p = Path::new(name);
    if p.is_absolute() {
        return if p.is_file() { Ok(p.to_path_buf()) } else { Err(anyhow!("{name} not found")) };
    }
    for dir in std::env::var("PATH").unwrap_or_default().split(':') {
        let c = Path::new(dir).join(name);
        if c.is_file() { return Ok(c); }
    }
    Err(anyhow!("{name} not found"))
}

pub(crate) fn limited(program: &Path, memory_mb: u64, cpu_seconds: u64) -> tokio::process::Command {
    let mut cmd = tokio::process::Command::new(program);
    cmd.env_clear()
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true);
    #[cfg(unix)]
    {
        let mem = memory_mb * 1024 * 1024;
        unsafe {
            cmd.pre_exec(move || {
                let set = |res, cur: u64, max: u64| {
                    let l = libc::rlimit { rlim_cur: cur as libc::rlim_t, rlim_max: max as libc::rlim_t };
                    if libc::setrlimit(res, &l) != 0 { Err(std::io::Error::last_os_error()) } else { Ok(()) }
                };
                set(libc::RLIMIT_AS, mem, mem)?;
                set(libc::RLIMIT_CPU, cpu_seconds, cpu_seconds + 5)?;
                // No single file written may pass 1 GB, and no core dumps.
                set(libc::RLIMIT_FSIZE, 1 << 30, 1 << 30)?;
                set(libc::RLIMIT_CORE, 0, 0)?;
                Ok(())
            });
        }
    }
    cmd
}

pub(crate) async fn run(mut cmd: tokio::process::Command, wall: Duration, what: &str) -> Result<Vec<u8>> {
    let child = cmd.spawn().with_context(|| format!("could not start {what}"))?;
    let out = match tokio::time::timeout(wall, child.wait_with_output()).await {
        Ok(r) => r?,
        Err(_) => bail!("{what} took too long and was stopped"),
    };
    if !out.status.success() {
        let err: String = String::from_utf8_lossy(&out.stderr).lines().last().unwrap_or("").chars().take(200).collect();
        #[cfg(unix)]
        {
            use std::os::unix::process::ExitStatusExt;
            if out.status.signal().is_some() {
                bail!("{what} needed too much memory or time and was stopped");
            }
        }
        bail!("{what} failed: {err}");
    }
    Ok(out.stdout)
}

/// What the file holds. Anything but the allowed formats is refused here.
pub async fn probe(l: &Limits, input: &Path) -> Result<Probe> {
    let mut cmd = limited(&l.ffprobe, l.memory_mb.min(1024), 60);
    cmd.args(["-v", "error", "-protocol_whitelist", "file", "-format_whitelist", FORMATS, "-codec_whitelist", DECODERS,
        "-show_entries", "format=format_name,duration:stream=codec_type,width,height", "-of", "json"])
        .arg(input);
    let out = run(cmd, Duration::from_secs(90), "Reading the recording").await
        .map_err(|_| anyhow!("this doesn't look like a video or audio file that can be played (use MP4, MOV, WebM, MKV, M4A, MP3, WAV or Ogg)"))?;
    let v: serde_json::Value = serde_json::from_slice(&out).context("ffprobe gave no answer")?;
    let format = v["format"]["format_name"].as_str().unwrap_or("").to_string();
    let duration: f64 = v["format"]["duration"].as_str().and_then(|d| d.parse().ok()).unwrap_or(0.0);
    let streams = v["streams"].as_array().cloned().unwrap_or_default();
    let video = streams.iter().find(|s| s["codec_type"] == "video" && s["width"].as_u64().unwrap_or(0) > 0);
    let has_audio = streams.iter().any(|s| s["codec_type"] == "audio");
    if !FORMATS.split(',').any(|f| format.split(',').any(|g| g == f)) {
        bail!("this file type isn't allowed for recordings");
    }
    if !(duration.is_finite() && duration > 0.0) {
        bail!("the recording seems to be empty");
    }
    let side = |k: &str| video.and_then(|s| s[k].as_u64()).unwrap_or(0);
    if side("width") > MAX_SIDE as u64 || side("height") > MAX_SIDE as u64 {
        bail!("the video picture is larger than 4K, which isn't supported");
    }
    Ok(Probe {
        format,
        duration,
        width: video.and_then(|s| s["width"].as_u64()).map(|x| x as u32),
        height: video.and_then(|s| s["height"].as_u64()).map(|x| x as u32),
        has_audio,
    })
}

/// The ffmpeg arguments for one chunk of one quality.
pub fn chunk_args(input: &Path, out_dir: &Path, r: &Rendition, chunk: u32, start: f64, len: f64) -> Vec<String> {
    let mut a: Vec<String> = vec![
        "-v".into(), "error".into(), "-nostdin".into(), "-y".into(),
        "-protocol_whitelist".into(), "file".into(), "-format_whitelist".into(), FORMATS.into(),
        "-codec_whitelist".into(), DECODERS.into(),
        "-ss".into(), format!("{start:.3}"), "-t".into(), format!("{len:.3}"),
        "-i".into(), input.display().to_string(),
    ];
    if r.name == "audio" {
        a.extend(["-map", "0:a:0", "-vn"].map(String::from));
    } else {
        let (h, level) = (r.height.unwrap_or(360), LADDER.iter().find(|x| x.0 == r.name).map(|x| x.3).unwrap_or("3.1"));
        let kbps = r.video_kbps;
        a.extend(["-map".into(), "0:v:0".into(), "-map".into(), "0:a:0?".into(),
            "-vf".into(), format!("scale=-2:{h}"),
            "-c:v".into(), "libx264".into(), "-preset".into(), "veryfast".into(),
            "-profile:v".into(), "main".into(), "-level".into(), level.into(), "-pix_fmt".into(), "yuv420p".into(),
            "-b:v".into(), format!("{kbps}k"), "-maxrate".into(), format!("{}k", kbps * 107 / 100), "-bufsize".into(), format!("{}k", kbps * 2),
            // A key picture every 6 seconds, so every piece starts cleanly
            // and players can switch quality at any piece.
            "-force_key_frames".into(), format!("expr:gte(t,n_forced*{SEGMENT_SECONDS})"), "-sc_threshold".into(), "0".into(),
            "-threads".into(), "2".into()]);
    }
    if r.audio_kbps > 0 {
        a.extend(["-c:a".into(), "aac".into(), "-b:a".into(), format!("{}k", r.audio_kbps), "-ac".into(), "2".into(), "-ar".into(), "48000".into()]);
    }
    let dir = out_dir.join(&r.name);
    a.extend([
        // Each chunk's timestamps carry on from the one before.
        "-output_ts_offset".into(), format!("{start:.3}"),
        "-f".into(), "hls".into(), "-hls_time".into(), SEGMENT_SECONDS.to_string(), "-hls_playlist_type".into(), "vod".into(),
        "-hls_segment_filename".into(), dir.join(format!("c{chunk:04}_%04d.ts")).display().to_string(),
        dir.join(format!("c{chunk:04}.m3u8")).display().to_string(),
    ]);
    a
}

/// Encode every chunk of every quality, `parallel` ffmpeg runs at a time,
/// then join each quality's chunk playlists into one.
pub async fn transcode(l: &Limits, input: &Path, out_dir: &Path, p: &Probe, rs: &[Rendition]) -> Result<()> {
    let chunks = (p.duration / CHUNK_SECONDS as f64).ceil().max(1.0) as u32;
    for r in rs {
        tokio::fs::create_dir_all(out_dir.join(&r.name)).await?;
    }
    let sem = Arc::new(tokio::sync::Semaphore::new(l.parallel));
    let mut set = tokio::task::JoinSet::new();
    for c in 0..chunks {
        let start = (c * CHUNK_SECONDS) as f64;
        let len = (p.duration - start).min(CHUNK_SECONDS as f64);
        if len <= 0.0 { break; }
        for r in rs {
            let args = chunk_args(input, out_dir, r, c, start, len);
            let (sem, program, mem, secs) = (sem.clone(), l.ffmpeg.clone(), l.memory_mb, l.seconds);
            set.spawn(async move {
                let _permit = sem.acquire_owned().await?;
                let mut cmd = limited(&program, mem, secs * 3);
                cmd.args(&args);
                run(cmd, Duration::from_secs(secs), "Encoding the recording").await.map(|_| ())
            });
        }
    }
    while let Some(done) = set.join_next().await {
        if let Err(e) = done.map_err(|e| anyhow!(e)).and_then(|r| r) {
            set.abort_all();
            return Err(e);
        }
    }
    for r in rs {
        join_chunks(&out_dir.join(&r.name), chunks).await?;
    }
    Ok(())
}

/// Write `index.m3u8` from c0000.m3u8, c0001.m3u8, … and remove those.
pub async fn join_chunks(dir: &Path, chunks: u32) -> Result<()> {
    let mut items: Vec<(f64, String, bool)> = vec![];
    for c in 0..chunks {
        let p = dir.join(format!("c{c:04}.m3u8"));
        let text = match tokio::fs::read_to_string(&p).await { Ok(t) => t, Err(_) if c > 0 => break, Err(e) => return Err(e.into()) };
        let mut dur: Option<f64> = None;
        let mut first = true;
        for line in text.lines().map(str::trim) {
            if let Some(d) = line.strip_prefix("#EXTINF:") {
                dur = d.trim_end_matches(',').split(',').next().and_then(|x| x.parse().ok());
            } else if !line.is_empty() && !line.starts_with('#') {
                if !is_segment_name(line) { bail!("unexpected file in an encoded playlist"); }
                items.push((dur.take().unwrap_or(SEGMENT_SECONDS as f64), line.to_string(), first && c > 0));
                first = false;
            }
        }
        tokio::fs::remove_file(&p).await?;
    }
    if items.is_empty() { bail!("encoding made no stream pieces"); }
    let target = items.iter().map(|i| i.0).fold(0.0, f64::max).ceil() as u32;
    let mut s = format!("#EXTM3U\n#EXT-X-VERSION:3\n#EXT-X-TARGETDURATION:{}\n#EXT-X-MEDIA-SEQUENCE:0\n#EXT-X-PLAYLIST-TYPE:VOD\n", target.max(1));
    for (d, name, disc) in items {
        if disc { s.push_str("#EXT-X-DISCONTINUITY\n"); }
        s.push_str(&format!("#EXTINF:{d:.6},\n{name}\n"));
    }
    s.push_str("#EXT-X-ENDLIST\n");
    tokio::fs::write(dir.join("index.m3u8"), s).await?;
    Ok(())
}

// ---------- Signed playback links ----------

type HmacSha = Hmac<Sha256>;

fn token_key(secret: &[u8; 32]) -> Vec<u8> {
    let mut m = HmacSha::new_from_slice(secret).expect("key");
    m.update(b"manthanhr media links v1");
    m.finalize().into_bytes().to_vec()
}

/// A link token for one recording of one company until `expires` (unix
/// seconds). It can't be changed to another recording or company, or
/// lengthened, without the server's secret.
pub fn media_token(secret: &[u8; 32], rec: Uuid, org: Uuid, expires: i64) -> String {
    let mut body = Vec::with_capacity(56);
    body.extend_from_slice(rec.as_bytes());
    body.extend_from_slice(org.as_bytes());
    body.extend_from_slice(&expires.to_be_bytes());
    let mut m = HmacSha::new_from_slice(&token_key(secret)).expect("key");
    m.update(&body);
    let tag = m.finalize().into_bytes();
    body.extend_from_slice(&tag[..16]);
    URL_SAFE_NO_PAD.encode(body)
}

/// The recording and company a token is for, if it's genuine and current.
pub fn check_token(secret: &[u8; 32], token: &str, now: i64) -> Option<(Uuid, Uuid, i64)> {
    if token.len() > 100 { return None; }
    let raw = URL_SAFE_NO_PAD.decode(token).ok()?;
    if raw.len() != 56 { return None; }
    let (body, tag) = raw.split_at(40);
    let mut m = HmacSha::new_from_slice(&token_key(secret)).ok()?;
    m.update(body);
    m.verify_truncated_left(tag).ok()?;
    let rec = Uuid::from_slice(&body[..16]).ok()?;
    let org = Uuid::from_slice(&body[16..32]).ok()?;
    let exp = i64::from_be_bytes(body[32..40].try_into().ok()?);
    if exp < now { return None; }
    Some((rec, org, exp))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn probe(w: Option<u32>, h: Option<u32>, audio: bool) -> Probe {
        Probe { format: "mov".into(), duration: 125.0, width: w, height: h, has_audio: audio }
    }

    #[test]
    fn picks_qualities_up_to_the_source_size() {
        let names = |p| plan(&p).unwrap().into_iter().map(|r| r.name).collect::<Vec<_>>();
        assert_eq!(names(probe(Some(1920), Some(1080), true)), ["360p", "720p", "1080p", "audio"]);
        assert_eq!(names(probe(Some(1280), Some(720), true)), ["360p", "720p", "audio"]);
        assert_eq!(names(probe(Some(320), Some(240), false)), ["360p"]);
        assert_eq!(names(probe(None, None, true)), ["audio"]);
        assert!(plan(&probe(None, None, false)).is_err());
        let r = &plan(&probe(Some(1280), Some(720), true)).unwrap()[0];
        assert_eq!((r.width, r.height), (Some(640), Some(360)));
        let m = master_playlist(&plan(&probe(Some(1280), Some(720), true)).unwrap());
        assert!(m.contains("RESOLUTION=1280x720") && m.contains("audio/index.m3u8") && m.contains("CODECS=\"mp4a.40.2\""));
    }

    #[test]
    fn segment_names_are_strict() {
        assert!(is_segment_name("c0001_0009.ts"));
        for bad in ["../x.ts", "c1_1.ts", "c0001_0009.ts/", "c0001_0009.m3u8", "/etc/passwd", "c0001_000a.ts"] {
            assert!(!is_segment_name(bad), "{bad}");
        }
    }

    #[test]
    fn tokens_cannot_be_moved_or_stretched() {
        let k = [7u8; 32];
        let (rec, org) = (Uuid::new_v4(), Uuid::new_v4());
        let t = media_token(&k, rec, org, 2000);
        assert_eq!(check_token(&k, &t, 1000), Some((rec, org, 2000)));
        assert_eq!(check_token(&k, &t, 2001), None, "expired");
        assert_eq!(check_token(&[8u8; 32], &t, 1000), None, "other server");
        let mut raw = URL_SAFE_NO_PAD.decode(&t).unwrap();
        raw[39] ^= 1; // a later expiry
        assert_eq!(check_token(&k, &URL_SAFE_NO_PAD.encode(&raw), 1000), None);
        let mut raw = URL_SAFE_NO_PAD.decode(&t).unwrap();
        raw[20] ^= 1; // another company
        assert_eq!(check_token(&k, &URL_SAFE_NO_PAD.encode(&raw), 1000), None);
        assert_eq!(check_token(&k, "short", 0), None);
    }
}
