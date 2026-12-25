use crate::ipc::ChannelEffects;
use std::f32::consts::TAU;
use std::f64::consts::PI;

#[derive(Clone, Copy)]
struct Biquad {
    b0: f32,
    b1: f32,
    b2: f32,
    a1: f32,
    a2: f32,
    z1_l: f32,
    z2_l: f32,
    z1_r: f32,
    z2_r: f32,
}

impl Biquad {
    fn normalize(b0: f64, b1: f64, b2: f64, a0: f64, a1: f64, a2: f64) -> Self {
        Self {
            b0: (b0 / a0) as f32,
            b1: (b1 / a0) as f32,
            b2: (b2 / a0) as f32,
            a1: (a1 / a0) as f32,
            a2: (a2 / a0) as f32,
            z1_l: 0.0,
            z2_l: 0.0,
            z1_r: 0.0,
            z2_r: 0.0,
        }
    }

    fn high_pass(fs: f64, f0: f64, q: f64) -> Self {
        let w0 = 2.0 * PI * f0 / fs;
        let cos_w0 = w0.cos();
        let alpha = w0.sin() / (2.0 * q);
        Self::normalize(
            (1.0 + cos_w0) * 0.5,
            -(1.0 + cos_w0),
            (1.0 + cos_w0) * 0.5,
            1.0 + alpha,
            -2.0 * cos_w0,
            1.0 - alpha,
        )
    }

    fn low_pass(fs: f64, f0: f64, q: f64) -> Self {
        let w0 = 2.0 * PI * f0 / fs;
        let cos_w0 = w0.cos();
        let alpha = w0.sin() / (2.0 * q);
        Self::normalize(
            (1.0 - cos_w0) * 0.5,
            1.0 - cos_w0,
            (1.0 - cos_w0) * 0.5,
            1.0 + alpha,
            -2.0 * cos_w0,
            1.0 - alpha,
        )
    }

    fn low_shelf(fs: f64, f0: f64, q: f64, gain_db: f64) -> Self {
        let a = 10f64.powf(gain_db / 40.0);
        let w0 = 2.0 * PI * f0 / fs;
        let cos_w0 = w0.cos();
        let alpha = w0.sin() / (2.0 * q);
        let two_sqrt_a_alpha = 2.0 * a.sqrt() * alpha;
        Self::normalize(
            a * ((a + 1.0) - (a - 1.0) * cos_w0 + two_sqrt_a_alpha),
            2.0 * a * ((a - 1.0) - (a + 1.0) * cos_w0),
            a * ((a + 1.0) - (a - 1.0) * cos_w0 - two_sqrt_a_alpha),
            (a + 1.0) + (a - 1.0) * cos_w0 + two_sqrt_a_alpha,
            -2.0 * ((a - 1.0) + (a + 1.0) * cos_w0),
            (a + 1.0) + (a - 1.0) * cos_w0 - two_sqrt_a_alpha,
        )
    }

    #[inline]
    fn set_coeffs_from(&mut self, other: &Self) {
        self.b0 = other.b0;
        self.b1 = other.b1;
        self.b2 = other.b2;
        self.a1 = other.a1;
        self.a2 = other.a2;
    }

    #[inline]
    fn process(&mut self, l: f32, r: f32) -> (f32, f32) {
        let out_l = self.b0 * l + self.z1_l;
        self.z1_l = self.b1 * l - self.a1 * out_l + self.z2_l;
        self.z2_l = self.b2 * l - self.a2 * out_l;

        let out_r = self.b0 * r + self.z1_r;
        self.z1_r = self.b1 * r - self.a1 * out_r + self.z2_r;
        self.z2_r = self.b2 * r - self.a2 * out_r;

        (out_l, out_r)
    }
}

struct CombFilter {
    buf: Vec<f32>,
    idx: usize,
    filter_store: f32,
}

impl CombFilter {
    fn new(len: usize) -> Self {
        Self {
            buf: vec![0.0; len.max(1)],
            idx: 0,
            filter_store: 0.0,
        }
    }

    #[inline]
    fn process(&mut self, input: f32, feedback: f32, damp: f32) -> f32 {
        let out = self.buf[self.idx];
        self.filter_store = out * (1.0 - damp) + self.filter_store * damp;
        self.buf[self.idx] = input + self.filter_store * feedback;
        self.idx += 1;
        if self.idx >= self.buf.len() {
            self.idx = 0;
        }
        out
    }
}

struct AllPassFilter {
    buf: Vec<f32>,
    idx: usize,
}

impl AllPassFilter {
    fn new(len: usize) -> Self {
        Self {
            buf: vec![0.0; len.max(1)],
            idx: 0,
        }
    }

    #[inline]
    fn process(&mut self, input: f32) -> f32 {
        let buf_out = self.buf[self.idx];
        let out = -input + buf_out;
        self.buf[self.idx] = input + buf_out * 0.5;
        self.idx += 1;
        if self.idx >= self.buf.len() {
            self.idx = 0;
        }
        out
    }
}

pub struct EffectsChain {
    fs: f64,
    cfg: ChannelEffects,
    hpf_lowcut: Biquad,
    bass_shelf: Biquad,
    radio_hpf: Biquad,
    radio_lpf: Biquad,
    crossfeed_lpf: Biquad,

    // Dynamics state
    gate_env: f32,
    gate_gain: f32,
    comp_env: f32,
    limiter_env: f32,

    // Robot ring-modulator phase
    robot_phase: f32,

    // Pitch shifter (dual-tap delay line)
    pitch_buf_l: Vec<f32>,
    pitch_buf_r: Vec<f32>,
    pitch_write: usize,
    pitch_phase: f32,

    // Crossfeed delay line (~0.35 ms)
    cf_buf_l: Vec<f32>,
    cf_buf_r: Vec<f32>,
    cf_idx: usize,

    // Echo delay line (~320 ms)
    echo_buf_l: Vec<f32>,
    echo_buf_r: Vec<f32>,
    echo_idx: usize,

    // Freeverb-style stereo reverb
    combs_l: [CombFilter; 4],
    combs_r: [CombFilter; 4],
    allpass_l: [AllPassFilter; 2],
    allpass_r: [AllPassFilter; 2],
}

impl EffectsChain {
    pub fn new(sample_rate: u32) -> Self {
        let fs = (sample_rate.max(8000)) as f64;
        let scale = fs / 44100.0;
        let s = |n: usize| ((n as f64) * scale).round().max(1.0) as usize;

        let pitch_len = s(2205); // ~50 ms window
        let cf_len = s(16); // ~0.35 ms
        let echo_len = s(14112); // ~320 ms

        Self {
            fs,
            cfg: ChannelEffects::default(),
            hpf_lowcut: Biquad::high_pass(fs, 85.0, 0.707),
            bass_shelf: Biquad::low_shelf(fs, 95.0, 0.707, 0.0),
            radio_hpf: Biquad::high_pass(fs, 360.0, 0.9),
            radio_lpf: Biquad::low_pass(fs, 2700.0, 0.9),
            crossfeed_lpf: Biquad::low_pass(fs, 700.0, 0.707),
            gate_env: 0.0,
            gate_gain: 1.0,
            comp_env: 0.0,
            limiter_env: 0.0,
            robot_phase: 0.0,
            pitch_buf_l: vec![0.0; pitch_len],
            pitch_buf_r: vec![0.0; pitch_len],
            pitch_write: 0,
            pitch_phase: 0.0,
            cf_buf_l: vec![0.0; cf_len],
            cf_buf_r: vec![0.0; cf_len],
            cf_idx: 0,
            echo_buf_l: vec![0.0; echo_len],
            echo_buf_r: vec![0.0; echo_len],
            echo_idx: 0,
            combs_l: [
                CombFilter::new(s(1116)),
                CombFilter::new(s(1188)),
                CombFilter::new(s(1277)),
                CombFilter::new(s(1356)),
            ],
            combs_r: [
                CombFilter::new(s(1139)),
                CombFilter::new(s(1211)),
                CombFilter::new(s(1300)),
                CombFilter::new(s(1379)),
            ],
            allpass_l: [AllPassFilter::new(s(556)), AllPassFilter::new(s(441))],
            allpass_r: [AllPassFilter::new(s(579)), AllPassFilter::new(s(464))],
        }
    }

    pub fn update_config(&mut self, next: ChannelEffects) {
        if (next.bass_boost - self.cfg.bass_boost).abs() > 0.001 {
            let db = next.bass_boost.clamp(0.0, 1.0) as f64 * 9.0;
            self.bass_shelf
                .set_coeffs_from(&Biquad::low_shelf(self.fs, 95.0, 0.707, db));
        }
        self.cfg = next;
    }

    #[inline]
    fn read_frac(buf: &[f32], pos: f32) -> f32 {
        let len = buf.len() as f32;
        let mut p = pos % len;
        if p < 0.0 {
            p += len;
        }
        let i0 = p as usize;
        let i1 = (i0 + 1) % buf.len();
        let frac = p - i0 as f32;
        buf[i0] + (buf[i1] - buf[i0]) * frac
    }

    #[inline]
    pub fn process(&mut self, mut l: f32, mut r: f32) -> (f32, f32) {
        // 1. Low-cut (85 Hz HPF)
        if self.cfg.low_cut {
            (l, r) = self.hpf_lowcut.process(l, r);
        }

        // 2. Bass boost
        if self.cfg.bass_boost > 0.01 {
            (l, r) = self.bass_shelf.process(l, r);
        }

        // 3. Noise gate (-45 dB threshold ~ 0.0056)
        if self.cfg.noise_gate {
            let peak = l.abs().max(r.abs());
            let coeff = if peak > self.gate_env { 0.02 } else { 0.0008 };
            self.gate_env += (peak - self.gate_env) * coeff;
            let target = if self.gate_env > 0.0056 { 1.0 } else { 0.0 };
            let g_coeff = if target > self.gate_gain { 0.015 } else { 0.001 };
            self.gate_gain += (target - self.gate_gain) * g_coeff;
            l *= self.gate_gain;
            r *= self.gate_gain;
        }

        // 4. Pitch shift (dual-tap granular delay)
        if self.cfg.pitch.abs() > 0.02 {
            let len = self.pitch_buf_l.len() as f32;
            self.pitch_buf_l[self.pitch_write] = l;
            self.pitch_buf_r[self.pitch_write] = r;

            // pitch in [-1.0, 1.0] -> rate in [0.55, 1.75]
            let rate = if self.cfg.pitch < 0.0 {
                1.0 + self.cfg.pitch * 0.45
            } else {
                1.0 + self.cfg.pitch * 0.75
            };
            let step = (1.0 - rate) / len;
            self.pitch_phase = (self.pitch_phase + step).rem_euclid(1.0);
            let ph2 = (self.pitch_phase + 0.5).rem_euclid(1.0);

            let w = self.pitch_write as f32;
            let d1 = self.pitch_phase * len;
            let d2 = ph2 * len;
            let w1 = 1.0 - (2.0 * self.pitch_phase - 1.0).abs();
            let w2 = 1.0 - (2.0 * ph2 - 1.0).abs();

            l = Self::read_frac(&self.pitch_buf_l, w - d1) * w1
                + Self::read_frac(&self.pitch_buf_l, w - d2) * w2;
            r = Self::read_frac(&self.pitch_buf_r, w - d1) * w1
                + Self::read_frac(&self.pitch_buf_r, w - d2) * w2;

            self.pitch_write += 1;
            if self.pitch_write >= self.pitch_buf_l.len() {
                self.pitch_write = 0;
            }
        }

        // 5. Robot voice (75 Hz ring modulator + metallic blend)
        if self.cfg.robot > 0.01 {
            let mix = self.cfg.robot.clamp(0.0, 1.0);
            self.robot_phase += 75.0 / (self.fs as f32);
            if self.robot_phase >= 1.0 {
                self.robot_phase -= 1.0;
            }
            let carrier = (self.robot_phase * TAU).sin();
            let mod_l = l * carrier;
            let mod_r = r * carrier;
            l = l * (1.0 - mix) + mod_l * mix * 1.4;
            r = r * (1.0 - mix) + mod_r * mix * 1.4;
        }

        // 6. Walkie-talkie / Radio
        if self.cfg.radio {
            (l, r) = self.radio_hpf.process(l, r);
            (l, r) = self.radio_lpf.process(l, r);
            l = (l * 2.4).tanh() * 0.65;
            r = (r * 2.4).tanh() * 0.65;
        }

        // 7. Compressor (Smart Volume: -18 dB threshold, 4:1 ratio, makeup gain)
        if self.cfg.compressor {
            let peak = l.abs().max(r.abs());
            let coeff = if peak > self.comp_env { 0.01 } else { 0.0005 };
            self.comp_env += (peak - self.comp_env) * coeff;
            let thresh = 0.125; // ~ -18 dB
            let gain = if self.comp_env > thresh {
                let over = self.comp_env / thresh;
                let compressed = thresh * over.powf(0.25);
                (compressed / self.comp_env) * 1.35
            } else {
                1.35
            };
            l *= gain;
            r *= gain;
        }

        // 8. Stereo width (M/S)
        if (self.cfg.stereo_width - 1.0).abs() > 0.01 {
            let mid = (l + r) * 0.5;
            let side = (l - r) * 0.5 * self.cfg.stereo_width.clamp(0.0, 2.0);
            l = mid + side;
            r = mid - side;
        }

        // 9. Headphone binaural crossfeed
        if self.cfg.crossfeed {
            let dl = self.cf_buf_l[self.cf_idx];
            let dr = self.cf_buf_r[self.cf_idx];
            self.cf_buf_l[self.cf_idx] = l;
            self.cf_buf_r[self.cf_idx] = r;
            self.cf_idx += 1;
            if self.cf_idx >= self.cf_buf_l.len() {
                self.cf_idx = 0;
            }
            let (fl, fr) = self.crossfeed_lpf.process(dl, dr);
            l = l * 0.85 + fr * 0.22;
            r = r * 0.85 + fl * 0.22;
        }

        // 10. Echo / Delay (320 ms, 0.38 feedback)
        if self.cfg.echo > 0.01 {
            let mix = self.cfg.echo.clamp(0.0, 1.0) * 0.7;
            let dl = self.echo_buf_l[self.echo_idx];
            let dr = self.echo_buf_r[self.echo_idx];
            self.echo_buf_l[self.echo_idx] = l + dl * 0.38;
            self.echo_buf_r[self.echo_idx] = r + dr * 0.38;
            self.echo_idx += 1;
            if self.echo_idx >= self.echo_buf_l.len() {
                self.echo_idx = 0;
            }
            l += dl * mix;
            r += dr * mix;
        }

        // 11. Reverb (Freeverb-style 4 combs + 2 all-pass)
        if self.cfg.reverb > 0.01 {
            let mix = self.cfg.reverb.clamp(0.0, 1.0) * 0.55;
            let dry = 1.0 - mix * 0.35;
            let in_mono = (l + r) * 0.015;
            let mut wl = 0.0f32;
            let mut wr = 0.0f32;
            for i in 0..4 {
                wl += self.combs_l[i].process(in_mono, 0.82, 0.25);
                wr += self.combs_r[i].process(in_mono, 0.82, 0.25);
            }
            for i in 0..2 {
                wl = self.allpass_l[i].process(wl);
                wr = self.allpass_r[i].process(wr);
            }
            l = l * dry + wl * mix;
            r = r * dry + wr * mix;
        }

        // 12. Brickwall Limiter (-0.5 dB ceiling ~ 0.944)
        if self.cfg.limiter {
            let peak = l.abs().max(r.abs());
            let coeff = if peak > self.limiter_env { 0.2 } else { 0.002 };
            self.limiter_env += (peak - self.limiter_env) * coeff;
            let ceil = 0.944;
            if self.limiter_env > ceil {
                let g = ceil / self.limiter_env;
                l *= g;
                r *= g;
            }
            l = l.clamp(-ceil, ceil);
            r = r.clamp(-ceil, ceil);
        }

        (l, r)
    }
}
