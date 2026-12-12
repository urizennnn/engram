//! Dictation: record from the default microphone, then transcribe on this computer with Whisper (whisper.cpp).
//! Nothing leaves the machine. The model is downloaded once, from Settings.
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use whisper_rs::{FullParams, SamplingStrategy, WhisperContext, WhisperContextParameters};

type R<T> = Result<T, String>;

pub const MODEL_FILE: &str = "ggml-base.en.bin";
pub const MODEL_URL: &str = "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-base.en.bin";
pub const MODEL_BYTES: u64 = 147_964_211;
pub const MODEL_SHA256: &str = "a03779c86df3323075f5e796cb2ce5029f00ec8869eee3fdfb897afe36c6d002";
const RATE: u32 = 16_000; // what Whisper expects

pub fn model_path(root: &Path) -> PathBuf {
    root.join("models").join(MODEL_FILE)
}

struct Recording {
    stop: mpsc::Sender<()>,
    done: mpsc::Receiver<(Vec<f32>, u32)>,
}

#[derive(Default)]
pub struct Dictation {
    rec: Mutex<Option<Recording>>,
    model: Mutex<Option<Arc<WhisperContext>>>,
}

impl Dictation {
    /// Start recording. The stream lives on its own thread, since audio streams can't move between threads.
    pub fn start(&self, root: &Path) -> R<()> {
        if !model_path(root).exists() {
            return Err("Download the speech model first: Settings → Dictation".into());
        }
        let mut rec = self.rec.lock().unwrap();
        if rec.is_some() {
            return Err("Already recording".into());
        }
        let (stop_tx, stop_rx) = mpsc::channel();
        let (done_tx, done_rx) = mpsc::channel();
        let (ready_tx, ready_rx) = mpsc::channel::<R<()>>();
        std::thread::spawn(move || {
            let samples = Arc::new(Mutex::new(Vec::<f32>::new()));
            let stream = match open(samples.clone()) {
                Ok((s, rate)) => {
                    let _ = ready_tx.send(Ok(()));
                    (s, rate)
                }
                Err(e) => return drop(ready_tx.send(Err(e))),
            };
            let _ = stop_rx.recv(); // stop, or start() was dropped
            drop(stream.0);
            let v = std::mem::take(&mut *samples.lock().unwrap());
            let _ = done_tx.send((v, stream.1));
        });
        ready_rx.recv().map_err(|_| "The microphone stopped".to_string())??;
        *rec = Some(Recording { stop: stop_tx, done: done_rx });
        Ok(())
    }

    /// Free the speech model (and its GPU memory). Call before the app exits.
    pub fn unload(&self) {
        self.cancel();
        self.model.lock().unwrap().take();
    }

    pub fn cancel(&self) {
        if let Some(r) = self.rec.lock().unwrap().take() {
            let _ = r.stop.send(());
        }
    }

    /// Stop recording and return the recording as 16 kHz mono, ready for Whisper.
    pub fn stop(&self) -> R<Vec<f32>> {
        let r = self.rec.lock().unwrap().take().ok_or("Not recording")?;
        let _ = r.stop.send(());
        let (samples, rate) = r.done.recv().map_err(|_| "The microphone stopped".to_string())?;
        let audio = resample(&samples, rate, RATE);
        if audio.len() < RATE as usize / 3 {
            return Err("That was too short to hear anything".into());
        }
        // Whisper invents words ("you") for silence, and silence is what macOS sends when the mic is blocked.
        if silent(&audio) {
            return Err("Engram heard only silence. Check that the microphone works and that Engram may use it: System Settings → Privacy & Security → Microphone.".into());
        }
        Ok(audio)
    }

    /// Transcribe 16 kHz mono audio. Slow (around a second): run it off the main thread.
    pub fn transcribe(&self, root: &Path, audio: &[f32]) -> R<String> {
        let ctx = {
            let mut m = self.model.lock().unwrap();
            if m.is_none() {
                whisper_rs::install_logging_hooks(); // keep whisper.cpp's chatter out of stderr
                let path = model_path(root);
                let c = WhisperContext::new_with_params(&path, WhisperContextParameters::default())
                    .map_err(|e| format!("Could not load the speech model: {e}"))?;
                *m = Some(Arc::new(c));
            }
            m.clone().unwrap()
        };
        let mut state = ctx.create_state().map_err(|e| e.to_string())?;
        let mut p = FullParams::new(SamplingStrategy::Greedy { best_of: 1 });
        p.set_language(Some("en"));
        p.set_print_progress(false);
        p.set_print_realtime(false);
        p.set_print_special(false);
        p.set_print_timestamps(false);
        p.set_no_context(true);
        p.set_suppress_blank(true);
        state.full(p, audio).map_err(|e| format!("Transcription failed: {e}"))?;
        let mut text = String::new();
        for seg in state.as_iter() {
            text += &seg.to_str_lossy().map_err(|e| e.to_string())?;
        }
        Ok(clean(&text))
    }
}

/// Open the default microphone, appending mono samples to `out`. Returns the stream and its sample rate.
fn open(out: Arc<Mutex<Vec<f32>>>) -> R<(cpal::Stream, u32)> {
    let device = cpal::default_host().default_input_device().ok_or("No microphone found")?;
    let config = device.default_input_config().map_err(|e| format!("Microphone unavailable: {e}"))?;
    let (channels, rate) = (config.channels() as usize, config.sample_rate());
    let err = |e| eprintln!("microphone: {e}");
    // A forgotten recording stops growing after 10 minutes (about 115 MB at 48 kHz); the first 10 minutes are kept.
    let max = rate as usize * 600;
    let stream = match config.sample_format() {
        cpal::SampleFormat::F32 => device.build_input_stream::<f32, _, _>(config.config(), move |d, _| push(&out, d, channels, max, |s| s), err, None),
        cpal::SampleFormat::I16 => device.build_input_stream::<i16, _, _>(config.config(), move |d, _| push(&out, d, channels, max, |s| s as f32 / 32768.0), err, None),
        f => return Err(format!("Unsupported microphone format {f:?}")),
    }
    .map_err(|e| format!("Could not open the microphone: {e}"))?;
    stream.play().map_err(|e| format!("Could not start the microphone (is Engram allowed to use it?): {e}"))?;
    Ok((stream, rate))
}

fn push<T: Copy>(out: &Mutex<Vec<f32>>, data: &[T], channels: usize, max: usize, f: impl Fn(T) -> f32) {
    let mut o = out.lock().unwrap();
    for frame in data.chunks(channels.max(1)).take(max.saturating_sub(o.len())) {
        o.push(frame.iter().map(|&s| f(s)).sum::<f32>() / frame.len() as f32);
    }
}

/// Linear resampling: plenty for speech.
fn resample(x: &[f32], from: u32, to: u32) -> Vec<f32> {
    if from == to || x.is_empty() {
        return x.to_vec();
    }
    let n = (x.len() as u64 * to as u64 / from as u64) as usize;
    let step = from as f64 / to as f64;
    (0..n)
        .map(|i| {
            let p = i as f64 * step;
            let (j, t) = (p as usize, (p.fract()) as f32);
            let a = x[j.min(x.len() - 1)];
            let b = x[(j + 1).min(x.len() - 1)];
            a + (b - a) * t
        })
        .collect()
}

/// Whisper's text without its markers for silence and sounds, like [BLANK_AUDIO] or (wind blowing).
/// No sound above about -54 dBFS: a blocked or muted microphone.
fn silent(audio: &[f32]) -> bool {
    audio.iter().all(|x| x.abs() < 0.002)
}

fn clean(text: &str) -> String {
    let mut out = String::new();
    let mut depth = 0;
    for c in text.chars() {
        match c {
            '[' | '(' => depth += 1,
            ']' | ')' if depth > 0 => depth -= 1,
            _ if depth == 0 => out.push(c),
            _ => {}
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resamples_and_cleans() {
        let x: Vec<f32> = (0..48_000).map(|i| (i as f32 / 48.0).sin()).collect();
        assert_eq!(resample(&x, 48_000, 16_000).len(), 16_000);
        assert_eq!(resample(&x, 16_000, 16_000).len(), 48_000);
        assert_eq!(clean(" [BLANK_AUDIO] "), "");
        let buf = Mutex::new(vec![]);
        push(&buf, &[1.0f32, 3.0, 5.0, 7.0, 9.0, 11.0], 2, 2, |s| s); // stereo to mono, stopping at the cap
        assert_eq!(*buf.lock().unwrap(), vec![2.0, 6.0]);
        assert!(silent(&[0.0; 16_000]) && silent(&[0.001; 100]) && !silent(&x));
        assert_eq!(clean(" Fix the  login bug (keyboard clicking) please."), "Fix the login bug please.");
    }

    /// Real transcription. Needs the model in ~/Engram/models and a 16 kHz float WAV, e.g.
    /// `say -o /tmp/t.wav --data-format=LEF32@16000 "Fix the login bug"`, then
    /// `DICTATION_WAV=/tmp/t.wav cargo test transcribes -- --ignored`.
    #[test]
    #[ignore]
    fn transcribes() {
        let wav = std::fs::read(std::env::var("DICTATION_WAV").unwrap()).unwrap();
        let at = wav.windows(4).position(|w| w == b"data").unwrap() + 8;
        let audio: Vec<f32> = wav[at..].chunks_exact(4).map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])).collect();
        let root = PathBuf::from(std::env::var("HOME").unwrap()).join("Engram");
        let d = Dictation::default();
        let t0 = std::time::Instant::now();
        let text = d.transcribe(&root, &audio).unwrap();
        let t1 = std::time::Instant::now();
        d.transcribe(&root, &audio).unwrap(); // the model is loaded once; later dictations are this fast
        eprintln!("TRANSCRIPT (first {:?}, then {:?}): {text}", t1 - t0, t1.elapsed());
        assert!(text.contains("billing service") && text.contains("refunds"), "{text}");
    }
}
