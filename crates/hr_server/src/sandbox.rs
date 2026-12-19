//! Reading resume files in a separate process. PDF, Word and RTF readers are
//! big, and a file built to break them can make them use all the memory or
//! spin forever. Each file is read by a child copy of this program
//! (`hr-server read-file <ext>`) with its own memory and CPU limits, so the
//! worst a bad file can do is end that child; the server carries on.

use anyhow::{anyhow, bail, Result};
use std::path::Path;
use std::time::Duration;

/// The most text one file may give back (a long resume is about 50 KB).
pub const MAX_TEXT: usize = 8 * 1024 * 1024;

/// What the child does: read the file from stdin, write its text to stdout.
pub fn child_main(ext: &str) -> i32 {
    use std::io::{Read, Write};
    let mut bytes = Vec::new();
    if std::io::stdin().take(256 * 1024 * 1024).read_to_end(&mut bytes).is_err() {
        return 3;
    }
    match hr_core::extract::extract_bytes(&bytes, ext) {
        Ok(text) => {
            let mut out = std::io::stdout();
            if out.write_all(text.as_bytes()).is_err() { return 3; }
            0
        }
        Err(e) => {
            eprint!("{e}");
            2
        }
    }
}

/// Read one file in a child process with `memory_mb` of memory and
/// `seconds` of time at most.
pub async fn read_in_child(program: &Path, ext: &str, bytes: Vec<u8>, memory_mb: u64, seconds: u64) -> Result<String> {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    if !ext.chars().all(|c| c.is_ascii_alphanumeric()) || ext.len() > 8 {
        bail!("unsupported file type");
    }
    let mut cmd = tokio::process::Command::new(program);
    cmd.arg("read-file").arg(ext)
        .env_clear()
        // One memory arena: glibc otherwise reserves address space per thread.
        .env("MALLOC_ARENA_MAX", "1")
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true);
    #[cfg(unix)]
    {
        let mem = memory_mb.max(64) * 1024 * 1024;
        let cpu = seconds.max(1);
        unsafe {
            cmd.pre_exec(move || {
                let as_lim = libc::rlimit { rlim_cur: mem as libc::rlim_t, rlim_max: mem as libc::rlim_t };
                let cpu_lim = libc::rlimit { rlim_cur: cpu as libc::rlim_t, rlim_max: (cpu + 1) as libc::rlim_t };
                let no_files = libc::rlimit { rlim_cur: 0, rlim_max: 0 };
                if libc::setrlimit(libc::RLIMIT_AS, &as_lim) != 0 { return Err(std::io::Error::last_os_error()); }
                if libc::setrlimit(libc::RLIMIT_CPU, &cpu_lim) != 0 { return Err(std::io::Error::last_os_error()); }
                // The reader never needs to write files or start programs.
                let _ = libc::setrlimit(libc::RLIMIT_FSIZE, &no_files);
                let _ = libc::setrlimit(libc::RLIMIT_NPROC, &no_files);
                Ok(())
            });
        }
    }
    let mut child = cmd.spawn().map_err(|e| anyhow!("couldn't start the file reader: {e}"))?;
    let mut stdin = child.stdin.take().unwrap();
    let mut stdout = child.stdout.take().unwrap();
    let mut stderr = child.stderr.take().unwrap();
    let work = async move {
        let feed = async move {
            let _ = stdin.write_all(&bytes).await;
            drop(stdin);
        };
        let mut text = Vec::new();
        let mut err = Vec::new();
        let read_out = async { (&mut stdout).take(MAX_TEXT as u64 + 1).read_to_end(&mut text).await };
        let read_err = async { (&mut stderr).take(4096).read_to_end(&mut err).await };
        let (_, a, b) = tokio::join!(feed, read_out, read_err);
        a?; b?;
        let status = child.wait().await?;
        Ok::<_, anyhow::Error>((status, text, err))
    };
    let (status, text, err) = match tokio::time::timeout(Duration::from_secs(seconds + 5), work).await {
        Ok(r) => r?,
        Err(_) => bail!("reading this file took too long; try saving it again as a simpler PDF"),
    };
    if text.len() > MAX_TEXT {
        bail!("this file has far more text than a resume");
    }
    match status.code() {
        Some(0) => Ok(String::from_utf8_lossy(&text).into_owned()),
        Some(2) => bail!("{}", String::from_utf8_lossy(&err).chars().take(300).collect::<String>()),
        _ => bail!("this file couldn't be read safely (it needed too much memory or time); try saving it again as a simpler PDF"),
    }
}
