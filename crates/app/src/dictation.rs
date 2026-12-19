//! Desktop microphone capture and realtime speech-to-text.

use beep_fleet::Desk;
use beep_proto::ApiKey;
use bytes::Bytes;
use cpal::{
    Device, FromSample, Sample, SampleFormat, SizedSample, Stream, StreamConfig,
    traits::{DeviceTrait, HostTrait, StreamTrait},
};
use flashmind_llm::{ElevenLabsProvider, MistralProvider, elevenlabs, mistral};
use futures::StreamExt as _;
use secrecy::SecretString;
use std::{
    sync::{Arc, Mutex, PoisonError},
    thread,
    time::Duration,
};
use tokio::{
    sync::{mpsc, oneshot},
    time::timeout,
};

const PCM_RATE: u64 = 16_000;
const CHUNK_BYTES: usize = 3_200;
const AUDIO_QUEUE: usize = 128;
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(20);
const DRAIN_TIMEOUT: Duration = Duration::from_millis(2500);

pub(crate) enum Provider {
    ElevenLabs(SecretString, Option<String>),
    Mistral(SecretString, Option<String>),
}

fn language(requested: Option<String>, max: usize) -> Option<String> {
    let base = requested?.trim().split('-').next()?.to_ascii_lowercase();
    match base.as_str() {
        "nb" | "nn" => Some("no".into()),
        _ if (2..=max).contains(&base.len()) && base.bytes().all(|b| b.is_ascii_alphabetic()) => {
            Some(base)
        }
        _ => None,
    }
}
impl Provider {
    pub(crate) fn from_desk(desk: &Desk) -> Option<Self> {
        desk.api_key_secret(ApiKey::ElevenLabs)
            .map(|key| Self::ElevenLabs(key, language(desk.dictation().language, 3)))
            .or_else(|| {
                desk.api_key_secret(ApiKey::Mistral)
                    .map(|key| Self::Mistral(key, language(desk.dictation().language, 2)))
            })
    }

    pub(crate) fn label(&self) -> &'static str {
        match self {
            Self::ElevenLabs(..) => "scribe_v3_live",
            Self::Mistral(..) => "voxtral-mini-transcribe-realtime-3-0",
        }
    }
}

pub(crate) enum Update {
    Level(u8),
    Partial(String),
    Committed(String),
}

pub(crate) async fn run(
    provider: Provider,
    stop: oneshot::Receiver<()>,
    emit: impl FnMut(Update) + Send,
    sent_ms: &mut u64,
) -> Result<(), &'static str> {
    let Capture {
        stop: mic,
        audio,
        mut errors,
    } = open_capture()?;
    let transcribe = transcribe(provider, audio, emit, sent_ms);
    tokio::pin!(transcribe);

    tokio::select! {
        result = &mut transcribe => result,
        error = errors.recv() => Err(error.unwrap_or("The microphone stopped.")),
        _ = stop => {
            drop(mic);
            timeout(DRAIN_TIMEOUT, &mut transcribe).await.unwrap_or(Ok(()))
        }
    }
}

// Both providers expose the same audio sink operations with different event types.
macro_rules! stream_audio {
    ($session:expr, $audio:expr, $emit:expr, $sent_bytes:expr, $apply:expr) => {{
        let (sink, mut events) = $session.split();

        loop {
            tokio::select! {
                chunk = $audio.recv() => {
                    let Some(Chunk { pcm, level }) = chunk else { break };
                    $emit(Update::Level(level));
                    let len = pcm.len() as u64;
                    sink.send(pcm).await.map_err(|_| "The transcription connection was lost.")?;
                    $sent_bytes += len;
                }
                event = events.next() => match event {
                    Some(Ok(event)) => $apply(event, &mut $emit),
                    _ => return Err("The transcription stream closed."),
                }
            }
        }

        sink.finish()
            .await
            .map_err(|_| "Could not finish transcription.")?;
        while let Some(event) = events.next().await {
            $apply(
                event.map_err(|_| "The transcription stream closed.")?,
                &mut $emit,
            );
        }

        Ok(())
    }};
}

async fn transcribe(
    provider: Provider,
    mut audio: mpsc::Receiver<Chunk>,
    mut emit: impl FnMut(Update) + Send,
    sent_ms: &mut u64,
) -> Result<(), &'static str> {
    // The guard keeps audio already sent if the drain times out.
    let mut sent = AudioDuration {
        bytes: 0,
        ms: sent_ms,
    };
    let model = provider.label();
    match provider {
        Provider::ElevenLabs(key, language) => {
            let provider = ElevenLabsProvider::new(key)
                .map_err(|_| "Could not configure ElevenLabs dictation.")?;
            let request = elevenlabs::RealtimeTranscriptionRequest::new(model)
                .with_commit_strategy(elevenlabs::CommitStrategy::Vad);
            let request = if let Some(code) = language {
                request.with_language_code(code)
            } else {
                request
            };
            let session = timeout(HANDSHAKE_TIMEOUT, provider.realtime_transcription(request))
                .await
                .map_err(|_| "Timed out connecting to ElevenLabs.")?
                .map_err(|_| "Could not start ElevenLabs dictation.")?;
            stream_audio!(session, audio, emit, sent.bytes, apply_elevenlabs)
        }
        Provider::Mistral(key, language) => {
            let provider = MistralProvider::new(key);
            let request = mistral::RealtimeTranscriptionRequest::new(model);
            let request = if let Some(code) = language {
                request.with_language(code)
            } else {
                request
            };
            let session = timeout(HANDSHAKE_TIMEOUT, provider.realtime_transcription(request))
                .await
                .map_err(|_| "Timed out connecting to Mistral.")?
                .map_err(|_| "Could not start Mistral dictation.")?;
            let mut partial = String::new();
            let mut apply = move |event, emit: &mut _| apply_mistral(event, &mut partial, emit);
            stream_audio!(session, audio, emit, sent.bytes, apply)
        }
    }
}

struct AudioDuration<'a> {
    bytes: u64,
    ms: &'a mut u64,
}

impl Drop for AudioDuration<'_> {
    fn drop(&mut self) {
        *self.ms = self.bytes.saturating_mul(1000) / (PCM_RATE * 2);
    }
}

fn apply_elevenlabs(event: elevenlabs::TranscriptionEvent, emit: &mut impl FnMut(Update)) {
    match event {
        elevenlabs::TranscriptionEvent::Partial(text) => emit(Update::Partial(text)),
        elevenlabs::TranscriptionEvent::Committed(text) => emit(Update::Committed(text)),
        elevenlabs::TranscriptionEvent::CommittedWithTimestamps(segment) => {
            emit(Update::Committed(segment.text));
        }
        _ => {}
    }
}

fn apply_mistral(
    event: mistral::TranscriptionEvent,
    partial: &mut String,
    emit: &mut impl FnMut(Update),
) {
    match event {
        mistral::TranscriptionEvent::TextDelta(text) => {
            partial.push_str(&text);
            emit(Update::Partial(partial.clone()));
        }
        mistral::TranscriptionEvent::Done(done) => {
            let text = if done.text.trim().is_empty() {
                std::mem::take(partial)
            } else {
                done.text
            };
            emit(Update::Committed(text));
        }
        _ => {}
    }
}

struct Capture {
    // Dropping the sender stops the thread, including when the async session is aborted.
    stop: oneshot::Sender<()>,
    audio: mpsc::Receiver<Chunk>,
    errors: mpsc::Receiver<&'static str>,
}

fn open_capture() -> Result<Capture, &'static str> {
    let (stop, stopped) = oneshot::channel();
    let (audio_tx, audio) = mpsc::channel(AUDIO_QUEUE);
    let (error_tx, errors) = mpsc::channel(1);

    // CPAL streams can be thread-affine. Create, run and drop the stream on its own thread.
    thread::Builder::new()
        .name("beep-dictation".into())
        .spawn(move || {
            if let Err(error) = capture(stopped, audio_tx, &error_tx) {
                let _ = error_tx.try_send(error);
            }
        })
        .map_err(|_| "Could not start the microphone.")?;
    Ok(Capture {
        stop,
        audio,
        errors,
    })
}

fn capture(
    mut stop: oneshot::Receiver<()>,
    audio: mpsc::Sender<Chunk>,
    errors: &mpsc::Sender<&'static str>,
) -> Result<(), &'static str> {
    if stop
        .try_recv()
        .is_err_and(|e| e == oneshot::error::TryRecvError::Closed)
    {
        return Ok(());
    }
    let device = cpal::default_host()
        .default_input_device()
        .ok_or("No microphone found.")?;
    let supported = device
        .default_input_config()
        .map_err(|_| "Could not open the microphone.")?;
    let config = supported.config();
    if config.channels == 0 || config.sample_rate.0 == 0 {
        return Err("The microphone has an invalid audio format.");
    }

    let pcm = Arc::new(Mutex::new(Pcm::new(config.sample_rate.0)));
    let input = Input {
        pcm: pcm.clone(),
        audio: audio.clone(),
        errors: errors.clone(),
    };
    let stream = match supported.sample_format() {
        SampleFormat::F32 => input.stream::<f32>(&device, &config),
        SampleFormat::I16 => input.stream::<i16>(&device, &config),
        SampleFormat::U16 => input.stream::<u16>(&device, &config),
        _ => return Err("The microphone uses an unsupported audio format."),
    }
    .map_err(|_| "Could not open the microphone.")?;

    stream
        .play()
        .map_err(|_| "Could not start the microphone.")?;
    let _ = stop.blocking_recv();
    drop(stream);

    let tail = pcm
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .take_chunk();
    if let Some(tail) = tail {
        let _ = audio.blocking_send(tail);
    }
    Ok(())
}

struct Input {
    pcm: Arc<Mutex<Pcm>>,
    audio: mpsc::Sender<Chunk>,
    errors: mpsc::Sender<&'static str>,
}

impl Input {
    fn stream<T: SizedSample>(
        self,
        device: &Device,
        config: &StreamConfig,
    ) -> Result<Stream, cpal::BuildStreamError>
    where
        f32: FromSample<T>,
    {
        let channels = usize::from(config.channels);
        let stream_errors = self.errors.clone();
        device.build_input_stream(
            config,
            move |input: &[T], _| {
                let mut pcm = self.pcm.lock().unwrap_or_else(PoisonError::into_inner);
                pcm.push(input, channels, |chunk| {
                    if let Err(mpsc::error::TrySendError::Full(_)) = self.audio.try_send(chunk) {
                        let _ = self
                            .errors
                            .try_send("The transcription connection is too slow.");
                    }
                });
            },
            move |_| {
                let _ = stream_errors.try_send("The microphone stopped.");
            },
            None,
        )
    }
}

struct Chunk {
    pcm: Bytes,
    level: u8,
}

struct Pcm {
    rate: u64,
    // Distance to the next output sample, in units of 1/16000 input frames.
    next: u64,
    previous: Option<f32>,
    bytes: Vec<u8>,
    sum_squares: f64,
    level: f64,
}

impl Pcm {
    fn new(rate: u32) -> Self {
        Self {
            rate: u64::from(rate),
            next: 0,
            previous: None,
            bytes: Vec::with_capacity(CHUNK_BYTES),
            sum_squares: 0.0,
            level: 0.0,
        }
    }

    fn push<T: Sample>(&mut self, input: &[T], channels: usize, mut emit: impl FnMut(Chunk))
    where
        f32: FromSample<T>,
    {
        for frame in input.chunks_exact(channels) {
            let sample = frame
                .iter()
                .map(|&sample| f32::from_sample(sample))
                .sum::<f32>()
                / channels as f32;
            let sample = if sample.is_finite() {
                sample.clamp(-1.0, 1.0)
            } else {
                0.0
            };

            if let Some(previous) = self.previous.replace(sample) {
                while self.next <= PCM_RATE {
                    let fraction = self.next as f32 / PCM_RATE as f32;
                    self.write(previous + (sample - previous) * fraction, &mut emit);
                    self.next += self.rate;
                }
                self.next -= PCM_RATE;
            } else {
                self.write(sample, &mut emit);
                self.next = self.rate;
            }
        }
    }

    fn write(&mut self, sample: f32, emit: &mut impl FnMut(Chunk)) {
        self.sum_squares += f64::from(sample).powi(2);
        let value = (sample * 32768.0).round() as i16;
        self.bytes.extend_from_slice(&value.to_le_bytes());
        if self.bytes.len() == CHUNK_BYTES
            && let Some(chunk) = self.take_chunk()
        {
            emit(chunk);
        }
    }

    fn take_chunk(&mut self) -> Option<Chunk> {
        if self.bytes.is_empty() {
            return None;
        }
        let bytes = std::mem::replace(&mut self.bytes, Vec::with_capacity(CHUNK_BYTES));
        let rms = (std::mem::take(&mut self.sum_squares) / (bytes.len() / 2) as f64).sqrt();
        self.level = self.level * 0.65 + rms * 35.0;
        Some(Chunk {
            pcm: Bytes::from(bytes),
            level: self.level.round() as u8,
        })
    }
}

#[cfg(test)]
#[path = "tests/dictation.rs"]
mod tests;
