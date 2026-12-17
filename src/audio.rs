//! Audio: resampling to 16 kHz mono, in-process FLAC encoding, and file decoding (Core Audio's ExtAudioFile).
//!
//! The microphone path and `verbatim transcribe <file>` share the resampler and the encoder; only the source differs.

use flacenc::component::{BitRepr, StreamInfo};
use flacenc::config;
use flacenc::error::{Verified, Verify};
use flacenc::source::{Fill, FrameBuf};
use std::ffi::c_void;
use std::path::Path;

pub const RATE: u32 = 16_000;
const BLOCK: usize = 4096;

/// Streaming windowed-sinc resampler (mono f32 in, mono f32 out at 16 kHz). The kernel is precomputed
/// in `PHASES` fractional phases, so arbitrary rates (44.1 k, 48 k, 96 k) cost one table lookup per tap.
pub struct Resampler {
    step: f64,
    half: usize,
    table: Vec<f32>,
    buf: Vec<f32>,
    t: f64,
}

const PHASES: usize = 256;

impl Resampler {
    pub fn new(in_rate: u32) -> Self {
        let step = in_rate as f64 / RATE as f64;
        // Cutoff just under the output Nyquist (relative to the input rate); wider kernel when decimating.
        let cutoff = 0.45 / step.max(1.0);
        let half = (16.0 * step.max(1.0)).ceil() as usize;
        let taps = 2 * half;
        let mut table = vec![0f32; PHASES * taps];
        for p in 0..PHASES {
            let frac = p as f64 / PHASES as f64;
            let row = &mut table[p * taps..(p + 1) * taps];
            let mut sum = 0.0;
            for (k, v) in row.iter_mut().enumerate() {
                // Tap k sits at input offset (k - half + 1) from floor(t); distance from t:
                let x = k as f64 - half as f64 + 1.0 - frac;
                let sinc = if x == 0.0 {
                    1.0
                } else {
                    (std::f64::consts::PI * 2.0 * cutoff * x).sin()
                        / (std::f64::consts::PI * x)
                        / (2.0 * cutoff)
                };
                let w = x / half as f64; // -1..1
                let blackman = if w.abs() >= 1.0 {
                    0.0
                } else {
                    0.42 + 0.5 * (std::f64::consts::PI * w).cos()
                        + 0.08 * (2.0 * std::f64::consts::PI * w).cos()
                };
                *v = (sinc * blackman) as f32;
                sum += sinc * blackman;
            }
            for v in row.iter_mut() {
                *v /= sum as f32; // unity DC gain per phase
            }
        }
        Self {
            step,
            half,
            table,
            buf: vec![0.0; half],
            t: half as f64,
        }
    }

    /// Appends input samples and emits every output sample whose kernel is fully covered.
    pub fn push(&mut self, input: &[f32], out: &mut Vec<f32>) {
        self.buf.extend_from_slice(input);
        let taps = 2 * self.half;
        loop {
            let i = self.t.floor() as usize;
            if i + self.half >= self.buf.len() {
                break;
            }
            let p = (((self.t - i as f64) * PHASES as f64) as usize).min(PHASES - 1);
            let row = &self.table[p * taps..(p + 1) * taps];
            let win = &self.buf[i + 1 - self.half..=i + self.half];
            out.push(row.iter().zip(win).map(|(a, b)| a * b).sum());
            self.t += self.step;
        }
        let drop = (self.t.floor() as usize + 1).saturating_sub(self.half);
        if drop > 0 {
            self.buf.drain(..drop);
            self.t -= drop as f64;
        }
    }

    /// Flushes the tail (pads with silence).
    pub fn finish(&mut self, out: &mut Vec<f32>) {
        let pad = vec![0.0; self.half + 1];
        self.push(&pad, out);
    }
}

/// STREAMINFO for 16 kHz mono 16-bit with a fixed 4096-sample block: `fLaC` + 4-byte block header + 34 bytes.
/// `total == 0` means "unknown", which keeps a file valid while it is still being written.
fn flac_header(min_frame: u32, max_frame: u32, total: u64) -> [u8; HEADER] {
    let mut h = [0u8; HEADER];
    h[..4].copy_from_slice(b"fLaC");
    h[4] = 0x80; // last metadata block, type 0 (STREAMINFO)
    h[5..8].copy_from_slice(&[0, 0, 34]);
    h[8..10].copy_from_slice(&(BLOCK as u16).to_be_bytes()); // min block size: fixed-blocksize stream
    h[10..12].copy_from_slice(&(BLOCK as u16).to_be_bytes()); // max block size (only the last frame may be shorter)
    h[12..15].copy_from_slice(&min_frame.to_be_bytes()[1..]);
    h[15..18].copy_from_slice(&max_frame.to_be_bytes()[1..]);
    // sample rate (20 bits) | channels - 1 = 0 (3 bits) | bits per sample - 1 = 15 (5 bits) | total samples (36 bits)
    let packed: u64 = (RATE as u64) << 44 | 15 << 36 | (total & 0xF_FFFF_FFFF);
    h[18..26].copy_from_slice(&packed.to_be_bytes());
    // MD5 (bytes 26..42) left zero: "not computed".
    h
}
const HEADER: usize = 42;

/// FLAC, 16 kHz mono 16-bit, encoded block by block as samples arrive so stopping costs one block, not the
/// whole take. With a file, frames go straight to it (a crash keeps the audio) and nothing accumulates in
/// memory; without one, the stream is built in memory.
pub struct FlacWriter {
    cfg: Verified<config::Encoder>,
    info: StreamInfo,
    fb: FrameBuf,
    pending: Vec<i32>,
    frame: flacenc::bitsink::ByteSink,
    out: Option<Vec<u8>>,
    file: Option<std::fs::File>,
    len: u64,
    frame_no: usize,
    samples: u64,
    min_frame: u32,
    max_frame: u32,
}

/// What an encoder produced. `bytes` is set only when there was no file to write to.
pub struct Encoded {
    pub bytes: Option<Vec<u8>>,
    pub len: u64,
    pub seconds: f64,
    /// Peak input level; 0.0 means silence (e.g. microphone access denied).
    pub peak: f32,
}

impl FlacWriter {
    pub fn new(file: Option<std::fs::File>) -> Self {
        let mut w = Self {
            cfg: config::Encoder::default()
                .into_verified()
                .expect("default FLAC config is valid"),
            info: StreamInfo::new(RATE as usize, 1, 16).expect("valid stream info"),
            fb: FrameBuf::with_size(1, BLOCK).expect("valid block size"),
            pending: Vec::with_capacity(BLOCK * 2),
            frame: flacenc::bitsink::ByteSink::new(),
            out: if file.is_some() {
                None
            } else {
                Some(Vec::new())
            },
            file,
            len: 0,
            frame_no: 0,
            samples: 0,
            min_frame: u32::MAX,
            max_frame: 0,
        };
        w.emit(&flac_header(0, 0, 0));
        w
    }

    /// Appends to the file, or to memory. If the file can't be written (disk full), what it already holds
    /// is read back and the take continues in memory, so no audio is lost.
    fn emit(&mut self, bytes: &[u8]) {
        use std::io::{Read, Seek, SeekFrom, Write};
        if let Some(f) = self.file.as_mut() {
            match f.write_all(bytes) {
                Ok(()) => {
                    self.len += bytes.len() as u64;
                    return;
                }
                Err(e) => {
                    eprintln!("recording file write failed, continuing in memory: {e}");
                    let mut kept = Vec::with_capacity(self.len as usize);
                    let _ = f
                        .seek(SeekFrom::Start(0))
                        .and_then(|_| Read::by_ref(f).take(self.len).read_to_end(&mut kept));
                    self.len = kept.len() as u64;
                    self.out = Some(kept);
                    self.file = None;
                }
            }
        }
        if let Some(out) = self.out.as_mut() {
            out.extend_from_slice(bytes);
            self.len += bytes.len() as u64;
        }
    }

    pub fn push(&mut self, samples: &[f32]) {
        self.pending.extend(
            samples
                .iter()
                .map(|s| (s.clamp(-1.0, 1.0) * 32767.0).round() as i32),
        );
        while self.pending.len() >= BLOCK {
            self.encode(BLOCK);
        }
    }

    fn encode(&mut self, n: usize) {
        self.fb
            .fill_interleaved(&self.pending[..n])
            .expect("mono block fits");
        let frame =
            flacenc::encode_fixed_size_frame(&self.cfg, &self.fb, self.frame_no, &self.info)
                .expect("16-bit samples encode");
        let mut sink = std::mem::take(&mut self.frame);
        sink.clear();
        frame.write(&mut sink).expect("in-memory sink");
        let size = sink.as_slice().len() as u32;
        self.min_frame = self.min_frame.min(size);
        self.max_frame = self.max_frame.max(size);
        self.emit(sink.as_slice());
        self.frame = sink;
        self.frame_no += 1;
        self.samples += n as u64;
        self.pending.drain(..n);
    }

    pub fn seconds(&self) -> f64 {
        (self.samples + self.pending.len() as u64) as f64 / RATE as f64
    }

    /// Flushes the last block and writes the final header. A file is fsynced; returns (in-memory bytes, length).
    pub fn finish(mut self) -> (Option<Vec<u8>>, u64) {
        if !self.pending.is_empty() {
            let n = self.pending.len();
            self.encode(n);
        }
        let min = if self.min_frame == u32::MAX {
            0
        } else {
            self.min_frame
        };
        let h = flac_header(min, self.max_frame, self.samples);
        if let Some(mut f) = self.file.take() {
            use std::io::{Seek, SeekFrom, Write};
            let r = f
                .seek(SeekFrom::Start(0))
                .and_then(|_| f.write_all(&h))
                .and_then(|_| f.sync_all());
            if let Err(e) = r {
                eprintln!("recording file finish failed: {e}");
            }
        }
        if let Some(out) = self.out.as_mut() {
            out[..HEADER].copy_from_slice(&h);
        }
        (self.out, self.len)
    }
}

/// Encodes mono samples at `rate` through the same resampler and encoder the microphone uses.
pub struct Encoder {
    rs: Resampler,
    tmp: Vec<f32>,
    flac: FlacWriter,
    peak: f32,
}

impl Encoder {
    pub fn new(in_rate: u32, file: Option<std::fs::File>) -> Self {
        Self {
            rs: Resampler::new(in_rate),
            tmp: Vec::new(),
            flac: FlacWriter::new(file),
            peak: 0.0,
        }
    }
    pub fn push(&mut self, mono: &[f32]) {
        self.peak = mono.iter().fold(self.peak, |m, s| m.max(s.abs()));
        self.tmp.clear();
        self.rs.push(mono, &mut self.tmp);
        self.flac.push(&self.tmp);
    }
    pub fn finish(mut self) -> Encoded {
        self.tmp.clear();
        self.rs.finish(&mut self.tmp);
        self.flac.push(&self.tmp);
        let seconds = self.flac.seconds();
        let (bytes, len) = self.flac.finish();
        Encoded {
            bytes,
            len,
            seconds,
            peak: self.peak,
        }
    }
}

// ---- File decoding through Core Audio (WAV, M4A/AAC, MP3, FLAC, CAF, AIFF...), no extra crates. ----

#[repr(C)]
#[derive(Default, Clone, Copy)]
#[allow(non_snake_case)]
struct Asbd {
    mSampleRate: f64,
    mFormatID: u32,
    mFormatFlags: u32,
    mBytesPerPacket: u32,
    mFramesPerPacket: u32,
    mBytesPerFrame: u32,
    mChannelsPerFrame: u32,
    mBitsPerChannel: u32,
    mReserved: u32,
}

#[repr(C)]
#[allow(non_snake_case)]
struct AudioBuffer {
    mNumberChannels: u32,
    mDataByteSize: u32,
    mData: *mut c_void,
}

#[repr(C)]
#[allow(non_snake_case)]
struct AudioBufferList {
    mNumberBuffers: u32,
    mBuffers: [AudioBuffer; 1],
}

type ExtAudioFileRef = *mut c_void;

#[link(name = "AudioToolbox", kind = "framework")]
unsafe extern "C" {
    fn ExtAudioFileOpenURL(url: *const c_void, out: *mut ExtAudioFileRef) -> i32;
    fn ExtAudioFileGetProperty(
        f: ExtAudioFileRef,
        id: u32,
        size: *mut u32,
        data: *mut c_void,
    ) -> i32;
    fn ExtAudioFileSetProperty(f: ExtAudioFileRef, id: u32, size: u32, data: *const c_void) -> i32;
    fn ExtAudioFileRead(f: ExtAudioFileRef, frames: *mut u32, data: *mut AudioBufferList) -> i32;
    fn ExtAudioFileDispose(f: ExtAudioFileRef) -> i32;
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFURLCreateFromFileSystemRepresentation(
        alloc: *const c_void,
        buf: *const u8,
        len: isize,
        is_dir: u8,
    ) -> *const c_void;
    fn CFRelease(cf: *const c_void);
}

const fn fourcc(s: &[u8; 4]) -> u32 {
    u32::from_be_bytes(*s)
}

struct ExtFile(ExtAudioFileRef);
impl Drop for ExtFile {
    fn drop(&mut self) {
        unsafe { ExtAudioFileDispose(self.0) };
    }
}

/// Decodes any Core Audio-readable file in chunks, mixed to mono: `f(samples, sample_rate)` returns false to stop early.
pub fn decode_file(path: &Path, mut f: impl FnMut(&[f32], u32) -> bool) -> Result<(), String> {
    use std::os::unix::ffi::OsStrExt;
    let bytes = path.as_os_str().as_bytes();
    let file = unsafe {
        let url = CFURLCreateFromFileSystemRepresentation(
            std::ptr::null(),
            bytes.as_ptr(),
            bytes.len() as isize,
            0,
        );
        if url.is_null() {
            return Err("invalid path".into());
        }
        let mut f: ExtAudioFileRef = std::ptr::null_mut();
        let st = ExtAudioFileOpenURL(url, &mut f);
        CFRelease(url);
        if st != 0 {
            return Err(format!("cannot open audio file (OSStatus {st})"));
        }
        ExtFile(f)
    };
    let mut src = Asbd::default();
    let mut size = std::mem::size_of::<Asbd>() as u32;
    let st = unsafe {
        ExtAudioFileGetProperty(
            file.0,
            fourcc(b"ffmt"),
            &mut size,
            (&mut src as *mut Asbd).cast(),
        )
    };
    if st != 0 || src.mChannelsPerFrame == 0 || src.mSampleRate <= 0.0 {
        return Err(format!("cannot read audio format (OSStatus {st})"));
    }
    let ch = src.mChannelsPerFrame;
    let client = Asbd {
        mSampleRate: src.mSampleRate,
        mFormatID: fourcc(b"lpcm"),
        mFormatFlags: 1 | 8, // float, packed (interleaved)
        mBytesPerPacket: 4 * ch,
        mFramesPerPacket: 1,
        mBytesPerFrame: 4 * ch,
        mChannelsPerFrame: ch,
        mBitsPerChannel: 32,
        mReserved: 0,
    };
    let st = unsafe {
        ExtAudioFileSetProperty(
            file.0,
            fourcc(b"cfmt"),
            size,
            (&client as *const Asbd).cast(),
        )
    };
    if st != 0 {
        return Err(format!("cannot decode audio (OSStatus {st})"));
    }
    let rate = src.mSampleRate.round() as u32;
    let frames_per_read = 8192u32;
    let mut inter = vec![0f32; (frames_per_read * ch) as usize];
    let mut mono = Vec::with_capacity(frames_per_read as usize);
    loop {
        let mut n = frames_per_read;
        let mut list = AudioBufferList {
            mNumberBuffers: 1,
            mBuffers: [AudioBuffer {
                mNumberChannels: ch,
                mDataByteSize: (inter.len() * 4) as u32,
                mData: inter.as_mut_ptr().cast(),
            }],
        };
        let st = unsafe { ExtAudioFileRead(file.0, &mut n, &mut list) };
        if st != 0 {
            return Err(format!("audio decode failed (OSStatus {st})"));
        }
        if n == 0 {
            return Ok(());
        }
        mono.clear();
        mono.extend(
            inter[..(n * ch) as usize]
                .chunks_exact(ch as usize)
                .map(|f| f.iter().sum::<f32>() / ch as f32),
        );
        if !f(&mono, rate) {
            return Ok(());
        }
    }
}

/// Decodes a file and encodes it to FLAC, into `out` when given (nothing is then held in memory).
pub fn encode_file(path: &Path, out: Option<std::fs::File>) -> Result<Encoded, String> {
    let mut out = out;
    let mut enc: Option<Encoder> = None;
    decode_file(path, |mono, rate| {
        enc.get_or_insert_with(|| Encoder::new(rate, out.take()))
            .push(mono);
        true
    })?;
    Ok(enc
        .unwrap_or_else(|| Encoder::new(RATE, out.take()))
        .finish())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(rate: u32, hz: f32, secs: f32) -> Vec<f32> {
        (0..(rate as f32 * secs) as usize)
            .map(|i| 0.5 * (2.0 * std::f32::consts::PI * hz * i as f32 / rate as f32).sin())
            .collect()
    }

    fn amplitude_at(x: &[f32], rate: u32, hz: f32) -> f32 {
        // Single-bin DFT magnitude, normalised so a 0.5-amplitude sine reads 0.5.
        let (mut re, mut im) = (0f64, 0f64);
        for (i, s) in x.iter().enumerate() {
            let a = 2.0 * std::f64::consts::PI * hz as f64 * i as f64 / rate as f64;
            re += *s as f64 * a.cos();
            im += *s as f64 * a.sin();
        }
        (2.0 * (re * re + im * im).sqrt() / x.len() as f64) as f32
    }

    #[test]
    fn resampler_keeps_speech_band_and_rejects_aliases() {
        for in_rate in [44_100, 48_000] {
            let mut rs = Resampler::new(in_rate);
            let mut out = Vec::new();
            // Feed in odd-sized chunks, as the audio callback does.
            for chunk in tone(in_rate, 1000.0, 1.0).chunks(441) {
                rs.push(chunk, &mut out);
            }
            rs.finish(&mut out);
            assert!(
                (out.len() as i64 - RATE as i64).abs() < 40,
                "{in_rate}: {} samples",
                out.len()
            );
            let mid = &out[2000..14000];
            let a = amplitude_at(mid, RATE, 1000.0);
            assert!((a - 0.5).abs() < 0.01, "{in_rate}: 1 kHz amplitude {a}");

            // 11 kHz is above the 8 kHz output Nyquist; without filtering it would alias to 5 kHz.
            let mut rs = Resampler::new(in_rate);
            let mut out = Vec::new();
            rs.push(&tone(in_rate, 11_000.0, 1.0), &mut out);
            let alias = amplitude_at(&out[2000..14000], RATE, 5000.0);
            assert!(alias < 0.005, "{in_rate}: alias {alias}");
        }
    }

    #[test]
    fn flac_round_trips_losslessly_through_core_audio() {
        // Odd length: several full blocks plus a partial one.
        let samples: Vec<f32> = (0..(BLOCK * 3 + 1234))
            .map(|i| ((i as f32 * 0.013).sin() * 0.6 + ((i * 7919) % 97) as f32 / 970.0) - 0.05)
            .collect();
        let dir = std::env::temp_dir().join(format!("verbatim-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("t.flac");
        let mut w = FlacWriter::new(Some(std::fs::File::create(&path).unwrap()));
        w.push(&samples[..1000]);
        w.push(&samples[1000..]);
        let (kept, len) = w.finish();
        assert!(kept.is_none(), "a file-backed take keeps nothing in memory");
        // Built in memory instead, the stream is byte-for-byte the same.
        let mut m = FlacWriter::new(None);
        m.push(&samples);
        let (bytes, mlen) = m.finish();
        assert_eq!(std::fs::read(&path).unwrap(), bytes.unwrap());
        assert_eq!(len, mlen);

        // Decode with Core Audio (an independent decoder) at 16 kHz mono: exactly the quantised input.
        let decoded = decode_raw(&path);
        assert_eq!(decoded.len(), samples.len());
        for (i, (d, s)) in decoded.iter().zip(&samples).enumerate() {
            let q = (s.clamp(-1.0, 1.0) * 32767.0).round();
            assert_eq!((d * 32768.0).round(), q, "sample {i}");
        }

        // A take that never finished (crash, forced quit) is still a decodable file with every full block.
        let crashed = dir.join("crashed.flac");
        let mut w = FlacWriter::new(Some(std::fs::File::create(&crashed).unwrap()));
        w.push(&samples);
        drop(w);
        let decoded = decode_raw(&crashed);
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(decoded.len(), BLOCK * 3);
        assert_eq!(
            (decoded[BLOCK * 2 + 5] * 32768.0).round(),
            (samples[BLOCK * 2 + 5] * 32767.0).round()
        );
    }

    /// Test helper: decodes a 16 kHz mono file to f32 without resampling.
    fn decode_raw(path: &Path) -> Vec<f32> {
        use std::os::unix::ffi::OsStrExt;
        let b = path.as_os_str().as_bytes();
        unsafe {
            let url = CFURLCreateFromFileSystemRepresentation(
                std::ptr::null(),
                b.as_ptr(),
                b.len() as isize,
                0,
            );
            let mut f: ExtAudioFileRef = std::ptr::null_mut();
            assert_eq!(ExtAudioFileOpenURL(url, &mut f), 0);
            CFRelease(url);
            let file = ExtFile(f);
            let client = Asbd {
                mSampleRate: 16000.0,
                mFormatID: fourcc(b"lpcm"),
                mFormatFlags: 9,
                mBytesPerPacket: 4,
                mFramesPerPacket: 1,
                mBytesPerFrame: 4,
                mChannelsPerFrame: 1,
                mBitsPerChannel: 32,
                mReserved: 0,
            };
            assert_eq!(
                ExtAudioFileSetProperty(
                    file.0,
                    fourcc(b"cfmt"),
                    40,
                    (&client as *const Asbd).cast()
                ),
                0
            );
            let mut out = Vec::new();
            let mut buf = vec![0f32; 4096];
            loop {
                let mut n = 4096u32;
                let mut list = AudioBufferList {
                    mNumberBuffers: 1,
                    mBuffers: [AudioBuffer {
                        mNumberChannels: 1,
                        mDataByteSize: 16384,
                        mData: buf.as_mut_ptr().cast(),
                    }],
                };
                assert_eq!(ExtAudioFileRead(file.0, &mut n, &mut list), 0);
                if n == 0 {
                    break;
                }
                out.extend_from_slice(&buf[..n as usize]);
            }
            out
        }
    }
}
