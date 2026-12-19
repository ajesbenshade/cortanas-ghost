//! Built-in microphone room tuning. Compare nearby frequencies, never boost nulls.
use crate::protocol::{EqBand, FilterType};

pub const HZ: [u16; 9] = [80, 100, 125, 160, 200, 250, 315, 400, 500];
pub type Curve = [i16; 9];
pub const RATE: usize = 48000;
pub const STEP: usize = RATE * 3 / 4;
pub const DURATION: usize = STEP * 18;

pub fn index(i: usize) -> usize {
    if i < 9 {
        i
    } else {
        17 - i
    }
}

/// Faded, equal-amplitude probes with a silent tail for each frequency.
pub fn probe(frame: usize) -> f32 {
    if frame >= DURATION {
        return 0.;
    }
    let pos = frame % STEP;
    let len = RATE * 3 / 5;
    if pos >= len {
        return 0.;
    }
    let envelope = pos.min(len - pos).min(2400) as f32 / 2400.;
    let cycles = pos as f32 * HZ[index(frame / STEP)] as f32 / RATE as f32;
    (std::f32::consts::TAU * cycles).sin() * 0.035 * envelope
}

fn level(x: &[[i16; 2]], ch: usize, hz: u16) -> f64 {
    let w = std::f64::consts::TAU * hz as f64 / RATE as f64;
    let (sn, cs) = w.sin_cos();
    let (mut a, mut b, mut re, mut im) = (1., 0., 0., 0.);
    for sample in x {
        let v = sample[ch] as f64;
        re += v * a;
        im += v * b;
        (a, b) = (a * cs - b * sn, b * cs + a * sn);
    }
    2. * re.hypot(im) / x.len() as f64
}

pub fn measure(room: &[[i16; 2]], quiet: &[[i16; 2]], hz: u16) -> Result<[f64; 2], &'static str> {
    if room.len() < RATE / 4 || quiet.len() < RATE / 4 {
        return Err("Incomplete microphone reading. Try again.");
    }
    if room
        .iter()
        .chain(quiet)
        .flatten()
        .any(|x| x.unsigned_abs() > 32000)
    {
        return Err("Microphone clipped. Lower volume and retry.");
    }
    let mut db = [0.; 2];
    for ch in 0..2 {
        let signal = level(room, ch, hz);
        let floor = level(quiet, ch, hz).max(4.);
        let power = room.iter().map(|x| (x[ch] as f64).powi(2)).sum::<f64>() / room.len() as f64;
        if signal < floor * 5. || signal * signal < 0.55 * power {
            return Err("Weak or noisy signal. Check mute and pause other sound.");
        }
        db[ch] = 20. * signal.log10();
    }
    Ok(db)
}

pub fn correction(data: &[[f64; 2]; 18]) -> Result<Curve, &'static str> {
    let mut result = [0; 9];
    for i in 0..9 {
        if (0..2).any(|ch| (data[i][ch] - data[17 - i][ch]).abs() > 3.) {
            return Err("Readings changed between passes. Keep the room quiet and retry.");
        }
    }
    // Use the smaller, repeatable local prominence across both DSP paths.
    // The edge probes are references, never extrapolate beyond them.
    for i in 1..8 {
        let mut peak = 4.0_f64;
        for j in [i, 17 - i] {
            for ch in 0..2 {
                let nearby = (data[j - 1][ch] + data[j + 1][ch]) / 2.;
                peak = peak.min((data[j][ch] - nearby - 2.) * 0.65);
            }
        }
        result[i] = -(10. * peak.max(0.)).round() as i16;
    }
    Ok(result)
}

pub fn bands(curve: Curve) -> [EqBand; 9] {
    std::array::from_fn(|i| EqBand {
        freq_hz: HZ[i],
        gain_cb: curve[i].clamp(-40, 0),
        q_x10: 35,
        filter_type: FilterType::Peak,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn synthetic_room() {
        let quiet = vec![[0; 2]; RATE / 4];
        let mut data = [[0.; 2]; 18];
        for (i, reading) in data.iter_mut().enumerate() {
            let gain = if index(i) == 3 { 4. } else { 1. };
            let tone: Vec<_> = (9600..24000)
                .map(|n| [(probe(i * STEP + n) * gain * 30000.) as i16; 2])
                .collect();
            *reading = measure(&tone, &quiet, HZ[index(i)]).unwrap();
        }
        assert_eq!(correction(&data).unwrap(), [0, 0, 0, -40, 0, 0, 0, 0, 0]);
        data[3][0] += 6.;
        assert!(correction(&data).is_err());
        assert!(measure(&quiet, &quiet, 100).is_err());
        assert!(measure(&vec![[32767; 2]; RATE / 4], &quiet, 100).is_err());
    }
    #[test]
    fn saved_curve_attenuates_both_channels() {
        let mut eq = crate::dsp::StereoEq::new(RATE as f32);
        eq.set_bands(&bands([0, 0, 0, -40, 0, 0, 0, 0, 0]), true);
        let mut samples: Vec<i32> = (0..24000)
            .flat_map(|i| [(probe(3 * STEP + i) * i32::MAX as f32) as i32; 2])
            .collect();
        let power = |x: &[i32], ch: usize| {
            x[24000 + ch..]
                .iter()
                .step_by(2)
                .map(|v| (*v as f64).powi(2))
                .sum::<f64>()
        };
        let before = power(&samples, 0);
        eq.process_interleaved(&mut samples);
        for ch in 0..2 {
            let db = 10. * (power(&samples, ch) / before).log10();
            assert!((db + 4.).abs() < 0.1, "{db}");
        }
    }
    #[test]
    fn no_change_when_flat_or_only_one_path_peaks() {
        let mut d = [[30.; 2]; 18];
        d[2][0] = 42.;
        d[15][0] = 42.;
        assert_eq!(correction(&d).unwrap(), [0; 9]);
        assert_eq!(probe(DURATION), 0.);
        assert_eq!(probe(STEP - 1), 0.);
    }
}
