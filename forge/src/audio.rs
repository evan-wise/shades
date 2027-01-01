//! `shades-forge listen`: what the sound that is playing is like, in words and a
//! few numbers, for an agent that cannot hear it. Records the default output's
//! monitor through PipeWire; nothing is stored.

use std::process::Command as Process;
use std::time::Duration;

use crate::process;
use crate::Result;

const RATE: f64 = 22_050.0;
/// Samples per window, and between windows.
const WINDOW: usize = 1024;
const HOP: usize = 256;
/// Quieter than this (of full scale) is silence.
const SILENCE: f64 = 1e-3;
/// Least growth from window to window, as a share of the spectrum's level, that
/// is taken for hits rather than ripple.
const LEAST_ONSET: f64 = 0.01;
const BANDS: [(&str, f64, f64); 5] = [
    ("sub-bass", 20.0, 80.0),
    ("bass", 80.0, 250.0),
    ("low mids", 250.0, 1000.0),
    ("high mids", 1000.0, 4000.0),
    ("treble", 4000.0, 11_000.0),
];

pub fn describe(seconds: f64) -> Result<String> {
    if !(2.0..=30.0).contains(&seconds) {
        return Err("listen for 2 to 30 seconds".into());
    }
    let count = (seconds * RATE) as usize;
    let mut p = Process::new("timeout");
    // pw-record runs until it is stopped. Its exit status says only that it was.
    p.args([&format!("{:.1}", seconds + 0.5), "pw-record", "-P", "{ stream.capture.sink = true }", "--rate", "22050", "--channels", "1", "--format", "s16", "--raw", "-"]);
    let out = process::run(&mut p, "", None, Duration::from_secs_f64(seconds + 5.0))?;
    let samples: Vec<f64> =
        out.stdout.chunks_exact(2).take(count).map(|b| f64::from(i16::from_le_bytes([b[0], b[1]])) / 32768.0).collect();
    if samples.len() < RATE as usize {
        return Err(format!("pw-record gave {} samples: {}", samples.len(), out.stderr.trim()).into());
    }
    Ok(report(&samples))
}

fn report(samples: &[f64]) -> String {
    let rms = (samples.iter().map(|s| s * s).sum::<f64>() / samples.len() as f64).sqrt();
    if rms < SILENCE {
        return "Silence: nothing is playing.".into();
    }
    let peak = samples.iter().fold(0.0f64, |a, s| a.max(s.abs()));
    let spectra = spectra(samples);
    let hz = |bin: usize| bin as f64 * RATE / WINDOW as f64;
    let mut power = vec![0.0; WINDOW / 2];
    for s in &spectra {
        for (sum, p) in power.iter_mut().zip(s) {
            *sum += p * p;
        }
    }
    let total: f64 = power.iter().sum::<f64>().max(1e-12);
    let shares = BANDS.map(|(name, low, high)| {
        let share: f64 = power.iter().enumerate().filter(|(i, _)| (low..high).contains(&hz(*i))).map(|(_, p)| p).sum();
        format!("{name} {:.0}%", 100.0 * share / total)
    });
    let centroid = power.iter().enumerate().map(|(i, p)| hz(i) * p).sum::<f64>() / total;
    let crest = 20.0 * (peak / rms).log10();
    let mut text = format!(
        "Loudness: {:.0} dBFS, {}\nEnergy: {}\nTone: {} (spectral centroid {centroid:.0} Hz)\n",
        20.0 * rms.log10(),
        if crest > 16.0 { "very dynamic" } else if crest > 11.0 { "lively" } else { "dense and even" },
        shares.join(", "),
        if centroid < 500.0 { "dark" } else if centroid < 1500.0 { "warm" } else { "bright" },
    );
    text += &match tempo(&spectra) {
        Some((bpm, strength)) => format!("Tempo: about {bpm:.0} BPM (or half or double), {} beat", if strength > 0.35 { "a strong" } else { "a soft" }),
        None => "Tempo: no clear beat".into(),
    };
    text
}

/// Magnitudes of each window's lower half.
fn spectra(samples: &[f64]) -> Vec<Vec<f64>> {
    let hann: Vec<f64> =
        (0..WINDOW).map(|i| 0.5 - 0.5 * (std::f64::consts::TAU * i as f64 / WINDOW as f64).cos()).collect();
    (0..)
        .map(|k| k * HOP)
        .take_while(|start| start + WINDOW <= samples.len())
        .map(|start| {
            let mut re: Vec<f64> = samples[start..start + WINDOW].iter().zip(&hann).map(|(s, w)| s * w).collect();
            let mut im = vec![0.0; WINDOW];
            fft(&mut re, &mut im);
            re.iter().zip(&im).take(WINDOW / 2).map(|(a, b)| a.hypot(*b)).collect()
        })
        .collect()
}

/// In-place radix-2 transform. Lengths must be a power of two.
fn fft(re: &mut [f64], im: &mut [f64]) {
    let n = re.len();
    let mut j = 0;
    for i in 1..n {
        let mut bit = n >> 1;
        while j & bit != 0 {
            j ^= bit;
            bit >>= 1;
        }
        j |= bit;
        if i < j {
            re.swap(i, j);
            im.swap(i, j);
        }
    }
    let mut len = 2;
    while len <= n {
        let angle = -std::f64::consts::TAU / len as f64;
        for start in (0..n).step_by(len) {
            for k in 0..len / 2 {
                let (s, c) = (angle * k as f64).sin_cos();
                let (a, b) = (start + k, start + k + len / 2);
                let (x, y) = (re[b] * c - im[b] * s, re[b] * s + im[b] * c);
                (re[b], im[b]) = (re[a] - x, im[a] - y);
                (re[a], im[a]) = (re[a] + x, im[a] + y);
            }
        }
        len *= 2;
    }
}

/// Beats a minute, and how regular they are (0 to 1), from how the onsets
/// repeat. None without a clear pulse.
fn tempo(spectra: &[Vec<f64>]) -> Option<(f64, f64)> {
    // Onsets: where the spectrum grows. Logs make quiet hits count too.
    let mut onset: Vec<f64> = spectra
        .windows(2)
        .map(|w| w[1].iter().zip(&w[0]).map(|(b, a)| ((1.0 + 10.0 * b).ln() - (1.0 + 10.0 * a).ln()).max(0.0)).sum())
        .collect();
    let mean = onset.iter().sum::<f64>() / onset.len().max(1) as f64;
    // A steady sound ripples a little as its phase moves through the windows, and
    // that repeats too.
    let level = spectra.iter().flatten().map(|m| (1.0 + 10.0 * m).ln()).sum::<f64>() / spectra.len().max(1) as f64;
    if mean < LEAST_ONSET * level {
        return None;
    }
    onset.iter_mut().for_each(|o| *o -= mean);
    let energy: f64 = onset.iter().map(|o| o * o).sum();
    let per_minute = 60.0 * RATE / HOP as f64;
    let (shortest, longest) = ((per_minute / 180.0) as usize, (per_minute / 60.0) as usize);
    if energy <= 0.0 || onset.len() < longest * 2 {
        return None;
    }
    let (lag, strength) = (shortest..=longest)
        .map(|lag| {
            let sum: f64 = onset.iter().zip(&onset[lag..]).map(|(a, b)| a * b).sum();
            // As if all lags overlapped equally; tempos near 115 win ties.
            let fair = sum / energy * onset.len() as f64 / (onset.len() - lag) as f64;
            let octaves = (per_minute / lag as f64 / 115.0).log2();
            (lag, fair, fair * (-0.5 * octaves * octaves).exp())
        })
        .max_by(|a, b| a.2.total_cmp(&b.2))
        .map(|(lag, fair, _)| (lag, fair))?;
    (strength > 0.12).then(|| (per_minute / lag as f64, strength))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Decaying noise-like clicks at `bpm` over a quiet tone.
    fn beat(bpm: f64) -> Vec<f64> {
        let period = 60.0 / bpm;
        (0..(8.0 * RATE) as usize)
            .map(|i| {
                let t = i as f64 / RATE;
                let since = t % period;
                let hash = ((i as f64 * 12.9898).sin() * 43758.5453).fract();
                0.05 * (std::f64::consts::TAU * 220.0 * t).sin() + 0.6 * hash * (-since * 40.0).exp()
            })
            .collect()
    }

    #[test]
    fn finds_the_tempo() {
        for bpm in [84.0, 120.0, 140.0] {
            let (found, _) = tempo(&spectra(&beat(bpm))).unwrap();
            assert!((found - bpm).abs() < 4.0, "{bpm}: {found}");
        }
    }

    #[test]
    fn a_steady_tone_has_no_beat_and_sits_in_its_band() {
        let tone: Vec<f64> =
            (0..(6.0 * RATE) as usize).map(|i| 0.3 * (std::f64::consts::TAU * 150.0 * i as f64 / RATE).sin()).collect();
        let text = report(&tone);
        assert!(text.contains(" bass 9") || text.contains(" bass 100%"), "{text}");
        assert!(text.contains("no clear beat"), "{text}");
        assert!(report(&vec![0.0; 50_000]).starts_with("Silence"));
    }
}
