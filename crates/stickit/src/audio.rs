//! Markdown audio: fetching `![alt](url)` sources and playing `.wav`, `.ogg`, `.flac` and
//! `.mp3` through rodio.
//!
//! Audio shares the picture syntax; an embed whose address ends in one of those extensions is
//! a player instead of an image. Remote files are fetched on worker threads like images, so the
//! UI only looks at the cache and the event loop wakes when a fetch finishes. Playback lives on
//! one thread that owns the output stream: the UI sends play/pause/seek commands and reads the
//! shared playback state for its progress bar.

use crate::markdown;
use rodio::Source as _;
use rodio::{Decoder, OutputStream, OutputStreamBuilder, Sink};
use std::collections::HashMap;
use std::fs::File;
use std::io::{Cursor, Read};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, LazyLock, Mutex, OnceLock};
use std::time::Duration;

/// Largest remote response we keep in memory. Local files stream from disk instead.
const MAX_BYTES: u64 = 64 * 1024 * 1024;
/// Fetched audio kept in memory before the oldest ready entries are dropped.
const BUDGET: usize = 96 * 1024 * 1024;
/// Concurrent downloads. Audio files are large, so this stays small.
const WORKERS: usize = 2;
/// How often the player refreshes its position and notices a finished track.
const TICK: Duration = Duration::from_millis(100);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Status {
    /// A remote fetch is in progress.
    Pending,
    /// Bytes (remote) or the file (local) are ready.
    Ready,
    /// The file could not be fetched, decoded, or played.
    Failed,
}

struct Entry {
    status: Status,
    bytes: Option<Arc<[u8]>>,
    size: usize,
}

static CACHE: LazyLock<Mutex<HashMap<String, Entry>>> = LazyLock::new(|| Mutex::new(HashMap::new()));
static QUEUE: LazyLock<mpsc::Sender<String>> = LazyLock::new(start_workers);
static WAKE: OnceLock<Box<dyn Fn() + Send + Sync>> = OnceLock::new();
static PLAYER: LazyLock<mpsc::Sender<Cmd>> = LazyLock::new(start_player);
static STATE: LazyLock<Mutex<Option<Playback>>> = LazyLock::new(|| Mutex::new(None));
/// The global player volume, shared by every note and mirrored into `[audio] volume`.
static VOLUME: AtomicU32 = AtomicU32::new(1.0f32.to_bits());
/// The volume to restore when the speaker icon unmutes.
static MUTED_FROM: AtomicU32 = AtomicU32::new(1.0f32.to_bits());

/// What the audio thread is playing. Cloned cheaply for painting and hit testing.
#[derive(Clone, Debug)]
pub struct Playback {
    pub url: String,
    pub paused: bool,
    pub position: Duration,
    pub duration: Option<Duration>,
}

enum Source {
    Bytes(Arc<[u8]>),
    File(PathBuf),
}

enum Cmd {
    Play(String, Source),
    Pause,
    Resume,
    Seek(Duration),
    Volume(f32),
}

/// Where a finished fetch or a playback change tells the event loop to repaint.
pub fn set_wake(wake: impl Fn() + Send + Sync + 'static) {
    let _ = WAKE.set(Box::new(wake));
}

/// The state of `url`, without starting a fetch.
pub fn status(url: &str) -> Status {
    let cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    cache.get(url).map_or(Status::Pending, |e| e.status)
}

/// Returns `url`'s state, starting a background fetch the first time it is seen. Local files
/// are checked in place; their bytes are read only when playback starts.
pub fn request(url: &str) -> Status {
    let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(entry) = cache.get(url) {
        return entry.status;
    }
    if !markdown::is_audio_url(url) {
        cache.insert(url.to_string(), Entry { status: Status::Failed, bytes: None, size: 0 });
        return Status::Failed;
    }
    let local = crate::image::file_path(url);
    let status = match &local {
        Some(path) => {
            if std::fs::metadata(path).is_ok_and(|m| m.is_file()) {
                Status::Ready
            } else {
                Status::Failed
            }
        }
        None if url.starts_with("http://") || url.starts_with("https://") => Status::Pending,
        None => Status::Failed,
    };
    cache.insert(url.to_string(), Entry { status, bytes: None, size: 0 });
    drop(cache);
    if status == Status::Pending {
        QUEUE.send(url.to_string()).ok();
    }
    status
}

/// The currently playing track, if any.
pub fn playback() -> Option<Playback> {
    STATE.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

/// Whether `url` is the current track.
pub fn is_current(url: &str) -> bool {
    STATE.lock().unwrap_or_else(|e| e.into_inner()).as_ref().is_some_and(|p| p.url == url)
}

/// Whether `url` is the current track and not paused.
pub fn is_playing(url: &str) -> bool {
    STATE.lock().unwrap_or_else(|e| e.into_inner()).as_ref().is_some_and(|p| p.url == url && !p.paused)
}

/// The current player volume, 0 = silent, 1 = full.
pub fn volume() -> f32 {
    f32::from_bits(VOLUME.load(Ordering::Relaxed)).clamp(0.0, 1.0)
}

/// Applies `value` to every player now and to tracks started later. The app mirrors this into
/// `[audio] volume` and saves the file when the slider settles.
pub fn set_volume(value: f32) {
    let value = value.clamp(0.0, 1.0);
    VOLUME.store(value.to_bits(), Ordering::Relaxed);
    if value > 0.0 {
        MUTED_FROM.store(value.to_bits(), Ordering::Relaxed);
    }
    // Only an existing track needs the command; starting the player thread just to set a
    // preference would open an idle thread with nothing to play.
    if STATE.lock().unwrap_or_else(|e| e.into_inner()).is_some() {
        send(&player(), Cmd::Volume(value));
    }
}

/// Mutes the current volume, or restores the last one. Returns the new volume so the note can
/// mirror and persist it.
pub fn toggle_mute() -> f32 {
    let current = volume();
    let next = if current > 0.0 {
        MUTED_FROM.store(current.to_bits(), Ordering::Relaxed);
        0.0
    } else {
        let last = f32::from_bits(MUTED_FROM.load(Ordering::Relaxed));
        if last > 0.0 {
            last
        } else {
            1.0
        }
    };
    set_volume(next);
    next
}

/// Starts `url` if it is not current, otherwise pauses or resumes it.
pub fn toggle(url: &str) {
    let tx = player();
    {
        let mut state = STATE.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(current) = state.as_mut().filter(|p| p.url == url) {
            let cmd = if current.paused { Cmd::Resume } else { Cmd::Pause };
            current.paused = !current.paused;
            drop(state);
            send(&tx, cmd);
            wake();
            return;
        }
    }
    match status(url) {
        Status::Ready => {}
        Status::Pending => return,
        Status::Failed => {
            eprintln!("stickit: audio {url}: could not be loaded");
            return;
        }
    }
    match source(url) {
        Ok(source) => send(&tx, Cmd::Play(url.to_string(), source)),
        Err(e) => {
            eprintln!("stickit: audio {url}: {e}");
            mark_failed(url);
        }
    }
}

/// Seeks the current track to `fraction` (0..=1) of its duration.
pub fn seek(url: &str, fraction: f32) {
    if !fraction.is_finite() {
        return;
    }
    let Some(duration) = playback().filter(|p| p.url == url).and_then(|p| p.duration) else { return };
    let at = duration.mul_f32(fraction.clamp(0.0, 1.0));
    if let Some(current) = STATE.lock().unwrap_or_else(|e| e.into_inner()).as_mut().filter(|p| p.url == url) {
        current.position = at;
    }
    send(&player(), Cmd::Seek(at));
    wake();
}

/// A file name to show when an audio embed has no alt text.
pub fn display_name(url: &str) -> String {
    if let Some(path) = crate::image::file_path(url) {
        if let Some(name) = path.file_name().and_then(|n| n.to_str()) {
            if !name.is_empty() {
                return name.to_string();
            }
        }
    }
    let path = url.split(['?', '#']).next().unwrap_or(url);
    let name = path.rsplit(['/', '\\']).find(|part| !part.is_empty()).unwrap_or(path);
    if name.is_empty() {
        "Audio".to_string()
    } else {
        name.to_string()
    }
}

fn player() -> mpsc::Sender<Cmd> {
    PLAYER.clone()
}

fn send(tx: &mpsc::Sender<Cmd>, cmd: Cmd) {
    tx.send(cmd).ok();
}

fn start_player() -> mpsc::Sender<Cmd> {
    let (tx, rx) = mpsc::channel();
    if let Err(e) = std::thread::Builder::new().name("stickit-audio".into()).spawn(move || run_player(rx)) {
        eprintln!("stickit: audio thread: {e}");
    }
    tx
}

fn run_player(rx: mpsc::Receiver<Cmd>) {
    let mut stream: Option<OutputStream> = None;
    let mut sink: Option<Sink> = None;
    let mut current: Option<(String, Option<Duration>)> = None;
    let mut paused = false;
    loop {
        let timeout = if sink.is_some() && !paused { TICK } else { Duration::from_secs(3600) };
        match rx.recv_timeout(timeout) {
            Ok(Cmd::Play(url, source)) => {
                // Dropping the old sink stops it.
                sink = None;
                current = None;
                if stream.is_none() {
                    match OutputStreamBuilder::open_default_stream() {
                        Ok(s) => stream = Some(s),
                        Err(e) => eprintln!("stickit: no audio output: {e}"),
                    }
                }
                let Some(output) = stream.as_ref() else {
                    eprintln!("stickit: audio {url}: no output stream");
                    mark_failed(&url);
                    set_playback(None);
                    continue;
                };
                let next = Sink::connect_new(output.mixer());
                match append(&next, source) {
                    Ok(duration) => {
                        next.set_volume(volume());
                        next.play();
                        current = Some((url.clone(), duration));
                        paused = false;
                        set_playback(Some(Playback { url, paused: false, position: Duration::ZERO, duration }));
                        sink = Some(next);
                    }
                    Err(e) => {
                        eprintln!("stickit: audio {url}: {e}");
                        mark_failed(&url);
                        set_playback(None);
                    }
                }
            }
            Ok(Cmd::Pause) => {
                if let Some(s) = &sink {
                    s.pause();
                }
                paused = true;
                set_paused(true);
            }
            Ok(Cmd::Resume) => {
                if let Some(s) = &sink {
                    s.play();
                }
                paused = false;
                set_paused(false);
            }
            Ok(Cmd::Seek(at)) => {
                if let Some(s) = &sink {
                    if let Err(e) = s.try_seek(at) {
                        eprintln!("stickit: audio seek: {e}");
                    }
                }
                if let Some((url, _)) = &current {
                    update_position(url, at);
                }
            }
            Ok(Cmd::Volume(value)) => {
                if let Some(s) = &sink {
                    s.set_volume(value);
                }
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => break,
        }
        if let Some(s) = &sink {
            if s.empty() {
                sink = None;
                current = None;
                paused = false;
                set_playback(None);
            } else if let Some((url, _)) = &current {
                update_position(url, s.get_pos());
            }
        }
    }
    drop(sink);
    drop(stream);
}

fn append(sink: &Sink, source: Source) -> Result<Option<Duration>, String> {
    match source {
        Source::Bytes(bytes) => {
            let len = bytes.len() as u64;
            let decoder = Decoder::builder()
                .with_data(Cursor::new(bytes))
                .with_byte_len(len)
                .with_seekable(true)
                .build()
                .map_err(|e| e.to_string())?;
            let duration = decoder.total_duration();
            sink.append(decoder);
            Ok(duration)
        }
        Source::File(path) => {
            let file = File::open(&path).map_err(|e| format!("{}: {e}", path.display()))?;
            // `try_from(File)` passes the file length and seekability, so the demuxer can
            // seek backwards as well as forwards.
            let decoder = Decoder::try_from(file).map_err(|e| e.to_string())?;
            let duration = decoder.total_duration();
            sink.append(decoder);
            Ok(duration)
        }
    }
}

fn source(url: &str) -> Result<Source, String> {
    let cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    let entry = cache.get(url).ok_or("audio is not loaded")?;
    if entry.status != Status::Ready {
        return Err(match entry.status {
            Status::Pending => "audio is still loading".into(),
            _ => "audio could not be loaded".into(),
        });
    }
    if let Some(bytes) = &entry.bytes {
        return Ok(Source::Bytes(bytes.clone()));
    }
    crate::image::file_path(url).map(Source::File).ok_or_else(|| "unsupported audio address".into())
}

fn set_playback(value: Option<Playback>) {
    *STATE.lock().unwrap_or_else(|e| e.into_inner()) = value;
    wake();
}

fn set_paused(paused: bool) {
    let mut state = STATE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(current) = state.as_mut() {
        current.paused = paused;
    }
    drop(state);
    wake();
}

fn update_position(url: &str, position: Duration) {
    let mut state = STATE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(current) = state.as_mut().filter(|p| p.url == url) {
        current.position = position;
    }
}

fn mark_failed(url: &str) {
    if let Some(entry) = CACHE.lock().unwrap_or_else(|e| e.into_inner()).get_mut(url) {
        entry.status = Status::Failed;
        entry.bytes = None;
        entry.size = 0;
    }
    wake();
}

fn wake() {
    if let Some(wake) = WAKE.get() {
        wake();
    }
}

fn start_workers() -> mpsc::Sender<String> {
    let (tx, rx) = mpsc::channel::<String>();
    let rx = Arc::new(Mutex::new(rx));
    for _ in 0..WORKERS {
        let rx = rx.clone();
        let spawned = std::thread::Builder::new().name("stickit-audio-fetch".into()).spawn(move || loop {
            let next = {
                let guard = rx.lock().unwrap_or_else(|e| e.into_inner());
                guard.recv()
            };
            let Ok(url) = next else { break };
            let result = load(&url);
            let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
            match result {
                Ok(bytes) => {
                    let size = bytes.len();
                    cache.insert(url, Entry { status: Status::Ready, bytes: Some(bytes), size });
                    trim(&mut cache);
                }
                Err(e) => {
                    eprintln!("stickit: audio {url}: {e}");
                    cache.insert(url, Entry { status: Status::Failed, bytes: None, size: 0 });
                }
            }
            drop(cache);
            wake();
        });
        if spawned.is_err() {
            break;
        }
    }
    tx
}

/// Drops the oldest ready remote files until the cache fits its budget. A track that is
/// already playing keeps its bytes through the decoder's `Arc`, so playback is unaffected.
fn trim(cache: &mut HashMap<String, Entry>) {
    let mut total: usize = cache.values().map(|e| e.size).sum();
    if total <= BUDGET {
        return;
    }
    let ready: Vec<(String, usize)> =
        cache.iter().filter(|(_, e)| e.bytes.is_some()).map(|(url, e)| (url.clone(), e.size)).collect();
    for (url, size) in ready {
        if let Some(entry) = cache.get_mut(&url) {
            if entry.bytes.is_some() {
                entry.bytes = None;
                entry.status = Status::Failed;
                entry.size = 0;
                total = total.saturating_sub(size);
            }
        }
        if total <= BUDGET {
            break;
        }
    }
}

fn load(url: &str) -> Result<Arc<[u8]>, String> {
    if !(url.starts_with("http://") || url.starts_with("https://")) {
        return Err("unsupported audio address".into());
    }
    let response = ureq::get(url)
        .set("User-Agent", concat!("Stick-itt/", env!("CARGO_PKG_VERSION")))
        .set("Accept", "audio/*,*/*;q=0.8")
        .timeout(Duration::from_secs(20))
        .call()
        .map_err(|e| e.to_string())?;
    let mut bytes = Vec::new();
    response.into_reader().take(MAX_BYTES + 1).read_to_end(&mut bytes).map_err(|e| e.to_string())?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err("response is too large".into());
    }
    Ok(Arc::from(bytes.into_boxed_slice()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn audio_names_fall_back_to_the_file() {
        assert_eq!(display_name("file:///C:/Music/song.mp3"), "song.mp3");
        assert_eq!(display_name("https://example.com/a/Episode%201.flac?x=1"), "Episode%201.flac");
        assert_eq!(display_name("https://example.com/"), "example.com");
    }

    #[test]
    fn local_files_are_ready_without_fetching() {
        let path = std::env::temp_dir().join(format!("stickit-audio-{}-local.wav", std::process::id()));
        std::fs::write(&path, b"RIFF").unwrap();
        let url = format!("file://{}", path.display());
        assert_eq!(request(&url), Status::Ready);
        assert!(source(&url).is_ok());
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn volume_is_global_and_clamped() {
        let old = volume();
        set_volume(0.42);
        assert!((volume() - 0.42).abs() < 0.001);
        assert_eq!(toggle_mute(), 0.0);
        assert_eq!(volume(), 0.0);
        assert!((toggle_mute() - 0.42).abs() < 0.001, "unmute restores the last volume");
        set_volume(2.0);
        assert_eq!(volume(), 1.0);
        set_volume(-1.0);
        assert_eq!(volume(), 0.0);
        set_volume(old);
    }

    fn wav(seconds: f32) -> Vec<u8> {
        // Mono 8 kHz 16-bit PCM silence, enough to seek within.
        let samples = vec![0i16; (8000.0 * seconds) as usize];
        let data_len = (samples.len() * 2) as u32;
        let mut wav = Vec::new();
        wav.extend_from_slice(b"RIFF");
        wav.extend_from_slice(&(36 + data_len).to_le_bytes());
        wav.extend_from_slice(b"WAVEfmt ");
        wav.extend_from_slice(&16u32.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes());
        wav.extend_from_slice(&8000u32.to_le_bytes());
        wav.extend_from_slice(&16000u32.to_le_bytes());
        wav.extend_from_slice(&2u16.to_le_bytes());
        wav.extend_from_slice(&16u16.to_le_bytes());
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&data_len.to_le_bytes());
        for sample in samples {
            wav.extend_from_slice(&sample.to_le_bytes());
        }
        wav
    }

    #[test]
    fn wav_bytes_decode() {
        let wav = wav(0.1);
        let decoder = Decoder::new(std::io::Cursor::new(wav)).expect("wav decodes");
        assert_eq!(decoder.sample_rate(), 8000);
        assert!(decoder.total_duration().is_some());
    }

    #[test]
    fn seeking_backwards_needs_byte_len() {
        let wav = wav(4.0);
        let len = wav.len() as u64;
        let mut bytes = Decoder::builder()
            .with_data(Cursor::new(wav.clone()))
            .with_byte_len(len)
            .with_seekable(true)
            .build()
            .expect("remote bytes decode");
        assert!(bytes.try_seek(Duration::from_secs(3)).is_ok(), "forward");
        assert!(bytes.try_seek(Duration::from_secs(1)).is_ok(), "backward");

        let path = std::env::temp_dir().join(format!("stickit-audio-{}-seek.wav", std::process::id()));
        std::fs::write(&path, wav).unwrap();
        let mut file = Decoder::try_from(File::open(&path).unwrap()).expect("file decodes");
        assert!(file.try_seek(Duration::from_secs(3)).is_ok(), "forward");
        assert!(file.try_seek(Duration::from_secs(1)).is_ok(), "backward");
        let _ = std::fs::remove_file(path);
    }
}
