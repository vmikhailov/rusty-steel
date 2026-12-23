use std::f64::consts::PI;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(u8)]
pub enum EqPreset {
    Flat = 0,
    MusicDeep = 1,
    Clarity = 2,
    FpsFootsteps = 3,
    BroadcastMic = 4,
}

impl EqPreset {
    pub fn from_u8(v: u8) -> Self {
        match v {
            1 => Self::MusicDeep,
            2 => Self::Clarity,
            3 => Self::FpsFootsteps,
            4 => Self::BroadcastMic,
            _ => Self::Flat,
        }
    }

    pub fn from_name(name: &str) -> Self {
        match name {
            "Music: Deep" => Self::MusicDeep,
            "Clarity" => Self::Clarity,
            "FPS Footsteps" => Self::FpsFootsteps,
            "Broadcast Mic" => Self::BroadcastMic,
            _ => Self::Flat,
        }
    }
}

#[derive(Clone, Copy)]
struct BiquadStereo {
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

impl BiquadStereo {
    #[inline]
    fn process(&mut self, l: f32, r: f32) -> (f32, f32) {
        // Transposed Direct Form II
        let out_l = self.b0 * l + self.z1_l;
        self.z1_l = self.b1 * l - self.a1 * out_l + self.z2_l;
        self.z2_l = self.b2 * l - self.a2 * out_l;

        let out_r = self.b0 * r + self.z1_r;
        self.z1_r = self.b1 * r - self.a1 * out_r + self.z2_r;
        self.z2_r = self.b2 * r - self.a2 * out_r;

        (out_l, out_r)
    }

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

    fn low_shelf(fs: f64, f0: f64, q: f64, gain_db: f64) -> Self {
        let a = 10f64.powf(gain_db / 40.0);
        let w0 = 2.0 * PI * f0 / fs;
        let cos_w0 = w0.cos();
        let sin_w0 = w0.sin();
        let alpha = sin_w0 / (2.0 * q);
        let two_sqrt_a_alpha = 2.0 * a.sqrt() * alpha;

        let b0 = a * ((a + 1.0) - (a - 1.0) * cos_w0 + two_sqrt_a_alpha);
        let b1 = 2.0 * a * ((a - 1.0) - (a + 1.0) * cos_w0);
        let b2 = a * ((a + 1.0) - (a - 1.0) * cos_w0 - two_sqrt_a_alpha);
        let a0 = (a + 1.0) + (a - 1.0) * cos_w0 + two_sqrt_a_alpha;
        let a1 = -2.0 * ((a - 1.0) + (a + 1.0) * cos_w0);
        let a2 = (a + 1.0) + (a - 1.0) * cos_w0 - two_sqrt_a_alpha;
        Self::normalize(b0, b1, b2, a0, a1, a2)
    }

    fn high_shelf(fs: f64, f0: f64, q: f64, gain_db: f64) -> Self {
        let a = 10f64.powf(gain_db / 40.0);
        let w0 = 2.0 * PI * f0 / fs;
        let cos_w0 = w0.cos();
        let sin_w0 = w0.sin();
        let alpha = sin_w0 / (2.0 * q);
        let two_sqrt_a_alpha = 2.0 * a.sqrt() * alpha;

        let b0 = a * ((a + 1.0) + (a - 1.0) * cos_w0 + two_sqrt_a_alpha);
        let b1 = -2.0 * a * ((a - 1.0) + (a + 1.0) * cos_w0);
        let b2 = a * ((a + 1.0) + (a - 1.0) * cos_w0 - two_sqrt_a_alpha);
        let a0 = (a + 1.0) - (a - 1.0) * cos_w0 + two_sqrt_a_alpha;
        let a1 = 2.0 * ((a - 1.0) - (a + 1.0) * cos_w0);
        let a2 = (a + 1.0) - (a - 1.0) * cos_w0 - two_sqrt_a_alpha;
        Self::normalize(b0, b1, b2, a0, a1, a2)
    }

    fn peaking(fs: f64, f0: f64, q: f64, gain_db: f64) -> Self {
        let a = 10f64.powf(gain_db / 40.0);
        let w0 = 2.0 * PI * f0 / fs;
        let cos_w0 = w0.cos();
        let sin_w0 = w0.sin();
        let alpha = sin_w0 / (2.0 * q);

        let b0 = 1.0 + alpha * a;
        let b1 = -2.0 * cos_w0;
        let b2 = 1.0 - alpha * a;
        let a0 = 1.0 + alpha / a;
        let a1 = -2.0 * cos_w0;
        let a2 = 1.0 - alpha / a;
        Self::normalize(b0, b1, b2, a0, a1, a2)
    }

    fn high_pass(fs: f64, f0: f64, q: f64) -> Self {
        let w0 = 2.0 * PI * f0 / fs;
        let cos_w0 = w0.cos();
        let sin_w0 = w0.sin();
        let alpha = sin_w0 / (2.0 * q);

        let b0 = (1.0 + cos_w0) / 2.0;
        let b1 = -(1.0 + cos_w0);
        let b2 = (1.0 + cos_w0) / 2.0;
        let a0 = 1.0 + alpha;
        let a1 = -2.0 * cos_w0;
        let a2 = 1.0 - alpha;
        Self::normalize(b0, b1, b2, a0, a1, a2)
    }
}

pub struct EqChain {
    preset: EqPreset,
    sample_rate: u32,
    preamp: f32,
    bands: Vec<BiquadStereo>,
}

impl EqChain {
    pub fn new(preset: EqPreset, sample_rate: u32) -> Self {
        let mut chain = Self {
            preset,
            sample_rate,
            preamp: 1.0,
            bands: Vec::new(),
        };
        chain.rebuild();
        chain
    }

    pub fn set_preset(&mut self, preset: EqPreset) {
        if self.preset != preset {
            self.preset = preset;
            self.rebuild();
        }
    }

    #[inline]
    pub fn process(&mut self, mut l: f32, mut r: f32) -> (f32, f32) {
        if self.bands.is_empty() {
            return (l, r);
        }
        l *= self.preamp;
        r *= self.preamp;
        for b in &mut self.bands {
            (l, r) = b.process(l, r);
        }
        (l, r)
    }

    fn rebuild(&mut self) {
        self.bands.clear();
        let fs = (self.sample_rate.max(8000)) as f64;

        match self.preset {
            EqPreset::Flat => {
                self.preamp = 1.0;
            }
            EqPreset::MusicDeep => {
                // Warm sub/bass boost + clean top end, -2 dB preamp to avoid clipping
                self.preamp = 10f32.powf(-2.0 / 20.0);
                self.bands.push(BiquadStereo::low_shelf(fs, 85.0, 0.7, 5.0));
                self.bands.push(BiquadStereo::peaking(fs, 320.0, 0.9, -1.5));
                self.bands.push(BiquadStereo::high_shelf(fs, 9500.0, 0.7, 2.5));
            }
            EqPreset::Clarity => {
                // Voice focus: cut rumble, boost vocal presence
                self.preamp = 10f32.powf(-1.5 / 20.0);
                self.bands.push(BiquadStereo::high_pass(fs, 110.0, 0.707));
                self.bands.push(BiquadStereo::peaking(fs, 2600.0, 1.0, 3.5));
                self.bands.push(BiquadStereo::high_shelf(fs, 8000.0, 0.7, 1.5));
            }
            EqPreset::FpsFootsteps => {
                // Trim explosion mud, emphasize footsteps (2.5 - 6 kHz)
                self.preamp = 10f32.powf(-2.0 / 20.0);
                self.bands.push(BiquadStereo::low_shelf(fs, 100.0, 0.7, -4.5));
                self.bands.push(BiquadStereo::peaking(fs, 3200.0, 1.1, 4.5));
                self.bands.push(BiquadStereo::peaking(fs, 5500.0, 1.2, 3.0));
            }
            EqPreset::BroadcastMic => {
                // Tight low-cut + warm body + crisp presence
                self.preamp = 10f32.powf(-1.5 / 20.0);
                self.bands.push(BiquadStereo::high_pass(fs, 85.0, 0.707));
                self.bands.push(BiquadStereo::peaking(fs, 180.0, 1.0, 2.0));
                self.bands.push(BiquadStereo::peaking(fs, 4500.0, 1.0, 3.0));
            }
        }
    }
}
