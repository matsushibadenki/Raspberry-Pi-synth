//! Rebuild the acoustic action calibration with
//! cargo run --release --offline -p piano-engine --example regulate
use piano_engine::design::{hammer_velocity, Unison, MIDI_LO, NKEYS};
use piano_engine::engine::{Engine, MAX_BLOCK};
use piano_engine::leveling::Leveling;
use piano_engine::loudness::{note_loudness, sone_to_phon};
use std::path::Path;

const RATES: [f32; 4] = [44100.0, 48000.0, 88200.0, 96000.0];
const TOUCH: [f32; 15] = [
    0.03, 0.06, 0.09, 0.12, 0.15, 0.18, 0.21, 0.25, 0.29, 0.33, 0.43, 0.56, 0.65, 0.75, 0.97,
];

fn calibrate(fs: f64) -> Vec<f32> {
    let mut piano = Engine::with_unison(fs, Unison::Acoustic);
    // Measure the instrument with the app's nominal action and case, dry and with flat EQ.
    piano.room_amount = 0.0;
    piano.set_hardness(0.45);
    piano.set_warmth(0.35);
    piano.set_attack_grain(0.4);
    piano.knock = 0.8;
    piano.body = 0.45;
    piano.cabinet_amount = 0.12;
    piano.lid_amount = 0.35;
    piano.duplex_amount = 0.26;
    let base = Leveling::new(fs);
    let mut scale: [[f64; TOUCH.len()]; NKEYS] =
        std::array::from_fn(|i| TOUCH.map(|v| base.scale(MIDI_LO + i, v as f64)));
    // Re-measure after the first pass. The short treble strings can respond
    // very differently once the hammer contact time changes.
    regulate(&mut piano, &mut scale, 0.82);
    regulate(&mut piano, &mut scale, 0.52);
    scale.into_iter().flatten().map(|s| s as f32).collect()
}

fn regulate(piano: &mut Engine, scale: &mut [[f64; TOUCH.len()]; NKEYS], amount: f64) {
    let fs = piano.fs;
    let mut left = vec![0.0; (0.30 * fs) as usize];
    let mut right = left.clone();
    let mut measured = [[0.0; TOUCH.len()]; NKEYS];
    let mut errors = [[0.0; TOUCH.len()]; NKEYS];
    let speeds = TOUCH.map(|v| hammer_velocity(v as f64));
    for (j, speed) in speeds.iter().copied().enumerate() {
        let mut levels = [0.0; NKEYS];
        for (i, level) in levels.iter_mut().enumerate() {
            piano.all_off();
            let note = MIDI_LO + i;
            piano.strike_key(note, speed * scale[i][j], speed);
            for (l, r) in left.chunks_mut(MAX_BLOCK).zip(right.chunks_mut(MAX_BLOCK)) {
                let n = l.len();
                piano.process(n);
                l.copy_from_slice(&piano.out_l[..n]);
                r.copy_from_slice(&piano.out_r[..n]);
            }
            let phon = sone_to_phon(note_loudness(&left, &right, fs));
            let power: f64 = left
                .iter()
                .chain(&right)
                .map(|s| f64::from(*s).powi(2))
                .sum();
            let spl = 100.0 + 10.0 * (power / (2 * left.len()) as f64).log10();
            *level = 0.6 * phon + 0.4 * spl;
        }
        // Keep the register contour. Reduce isolated jumps without flattening
        // the differences in radiation and unison beating between neighbours.
        for i in 0..NKEYS {
            let region = &levels[i.saturating_sub(3)..(i + 4).min(NKEYS)];
            let local = region.iter().sum::<f64>() / region.len() as f64;
            errors[i][j] = local - levels[i];
            measured[i][j] = levels[i];
        }
    }

    for (i, row) in errors.iter().enumerate() {
        let original = scale[i];
        let scale = &mut scale[i];
        for j in 0..TOUCH.len() {
            // Felt compliance can make an extra dB of hammer speed worth
            // several dB of sound, especially on short strings at pp.
            let lo = j.saturating_sub(1);
            let hi = (j + 1).min(row.len() - 1);
            let ratio = speeds[hi] * original[hi] / (speeds[lo] * original[lo]);
            let response = (measured[i][hi] - measured[i][lo]) / (20.0 * ratio.log10()).max(0.5);
            let error = 0.6 * row[j] + 0.2 * (row[lo] + row[hi]);
            let db = (amount * error / response.clamp(1.0, 5.0)).clamp(-2.4, 2.4);
            scale[j] = original[j] * 10.0_f64.powf(db / 20.0);
        }
        // Keep at least a quarter of the nominal log-speed slope through
        // pianissimo. Ease excess soft-note compensation from the top down.
        for j in (0..TOUCH.len() - 1).rev() {
            let limit = scale[j + 1] * (speeds[j + 1] / speeds[j]).powf(0.75);
            scale[j] = scale[j].min(limit);
        }
    }
}

fn main() -> std::io::Result<()> {
    let mut data = Vec::new();
    data.extend((RATES.len() as u32).to_le_bytes());
    data.extend((TOUCH.len() as u32).to_le_bytes());
    data.extend(TOUCH.into_iter().flat_map(f32::to_le_bytes));
    let jobs = RATES.map(|fs| std::thread::spawn(move || calibrate(fs as f64)));
    for (rate, job) in RATES.into_iter().zip(jobs) {
        data.extend(rate.to_le_bytes());
        data.extend(job.join().unwrap().into_iter().flat_map(f32::to_le_bytes));
    }
    std::fs::write(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("data/acoustic_leveling.bin"),
        data,
    )
}
