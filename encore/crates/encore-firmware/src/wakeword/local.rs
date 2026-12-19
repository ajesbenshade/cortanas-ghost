//! Optional, speaker-dependent template matching. No audio leaves while idle.
use std::collections::VecDeque;
use std::path::Path;

type Frame = [f32; 16];
fn feature(samples: &[i16]) -> Frame {
    let mut window = [0f32; 512];
    for (i, x) in samples.iter().enumerate() {
        window[i] = *x as f32 * (std::f32::consts::PI * i as f32 / 512.).sin().powi(2);
    }
    let fft = microfft::real::rfft_512(&mut window);
    let mut out = [0.; 16];
    for (i, bin) in fft[3..131].chunks(8).enumerate() {
        out[i] = (1. + bin.iter().map(|z| z.re * z.re + z.im * z.im).sum::<f32>()).ln();
    }
    let mean = out.iter().sum::<f32>() / 16.;
    let norm = out
        .iter()
        .map(|x| (x - mean).powi(2))
        .sum::<f32>()
        .sqrt()
        .max(1.);
    for x in &mut out {
        *x = (*x - mean) / norm;
    }
    out
}

pub struct LocalWake {
    models: Vec<(String, Vec<Frame>)>,
    history: VecDeque<Frame>,
    pending: Vec<i16>,
}

impl LocalWake {
    pub fn load() -> Option<Self> {
        let dir = Path::new("/lsync/encore/wake");
        if !dir.exists() && std::env::var_os("ENCORE_LOCAL_WAKE").is_none() {
            return None;
        }
        let mut models = vec![];
        if let Ok(files) = dir.read_dir() {
            for entry in files.flatten().take(24) {
                let p = entry.path();
                if p.extension().and_then(|s| s.to_str()) != Some("pcm")
                    || !entry.file_type().is_ok_and(|t| t.is_file())
                    || !entry
                        .metadata()
                        .is_ok_and(|m| (12288..=65536).contains(&m.len()))
                {
                    continue;
                }
                if let Ok(data) = std::fs::read(&p) {
                    let name = p
                        .file_stem()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .split('.')
                        .next()
                        .unwrap_or_default()
                        .to_string();
                    let samples: Vec<_> = data
                        .chunks_exact(2)
                        .map(|b| i16::from_le_bytes([b[0], b[1]]))
                        .collect();
                    models.push((name, samples.chunks_exact(512).map(feature).collect()));
                }
            }
        }
        Some(Self {
            models,
            history: VecDeque::new(),
            pending: vec![],
        })
    }

    pub fn feed(&mut self, samples: &[i16]) -> Option<String> {
        self.pending.extend_from_slice(samples);
        while self.pending.len() >= 512 {
            self.history.push_back(feature(&self.pending[..512]));
            self.pending.drain(..512);
            if self.history.len() > 80 {
                self.history.pop_front();
            }
            let mut best = (0.83, None);
            for (name, model) in &self.models {
                for scale in [90, 100, 110] {
                    let n = model.len() * scale / 100;
                    if self.history.len() < n {
                        continue;
                    }
                    let score = model
                        .iter()
                        .enumerate()
                        .map(|(i, a)| {
                            let b = &self.history[self.history.len() - n + i * n / model.len()];
                            a.iter().zip(b).map(|(x, y)| x * y).sum::<f32>()
                        })
                        .sum::<f32>()
                        / model.len() as f32;
                    if score > best.0 {
                        best = (score, Some(name.clone()));
                    }
                }
            }
            if best.1.is_some() {
                self.history.clear();
                self.pending.clear();
                return best.1;
            }
        }
        None
    }
}

#[test]
fn match_enrolled_sample_only() {
    let wave: Vec<i16> = (0..8192)
        .map(|i| ((i as f32 * 0.00001 * i as f32).sin() * 10000.) as i16)
        .collect();
    let mut wake = LocalWake {
        models: vec![("test".into(), wave.chunks_exact(512).map(feature).collect())],
        history: VecDeque::new(),
        pending: vec![],
    };
    assert!(wake.feed(&[0; 8192]).is_none());
    assert_eq!(wake.feed(&wave).as_deref(), Some("test"));
}
