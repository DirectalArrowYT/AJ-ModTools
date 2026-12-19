//! UE 5.4's tonemapper, baked into a colour lookup table the way the engine bakes it
//! (Shaders/Private/PostProcessCombineLUTs.usf, TonemapCommon.ush FilmToneMap, ACES.ush), for the sRGB output device.
//! The viewport looks colours up in it after exposure and vignette, as PostProcessTonemap.usf does.
//!
//! AJ's stages all use /Game/Adventure/Blueprint/Stage/BP_PostProcessVolumeActor, whose post-process settings turn
//! the film curve off (ToneCurveAmount 0, ExpandGamut 0) and grade with ColorGamma (0.869, 0.869, 0.92): bright
//! colours clip at white as in an LDR renderer, and the glow comes from bloom. `Grade::aj()` is that.

type M3 = [[f32; 3]; 3];

/// rows, as the HLSL initialisers are written (mul(M, v) = M * v)
const AP0_2_XYZ: M3 = [[0.9525523959, 0.0, 0.0000936786], [0.3439664498, 0.7281660966, -0.0721325464], [0.0, 0.0, 1.0088251844]];
const XYZ_2_AP0: M3 = [[1.0498110175, 0.0, -0.0000974845], [-0.4959030231, 1.3733130458, 0.0982400361], [0.0, 0.0, 0.9912520182]];
const AP1_2_XYZ: M3 = [[0.6624541811, 0.1340042065, 0.1561876870], [0.2722287168, 0.6740817658, 0.0536895174], [-0.0055746495, 0.0040607335, 1.0103391003]];
const XYZ_2_AP1: M3 = [[1.6410233797, -0.3248032942, -0.2364246952], [-0.6636628587, 1.6153315917, 0.0167563477], [0.0117218943, -0.0082844420, 0.9883948585]];
const AP0_2_AP1_MAT: M3 = [[1.4514393161, -0.2365107469, -0.2149285693], [-0.0765537734, 1.1762296998, -0.0996759264], [0.0083161484, -0.0060324498, 0.9977163014]];
const XYZ_2_SRGB: M3 = [[3.2409699419, -1.5373831776, -0.4986107603], [-0.9692436363, 1.8759675015, 0.0415550574], [0.0556300797, -0.2039769589, 1.0569715142]];
const SRGB_2_XYZ: M3 = [[0.4123907993, 0.3575843394, 0.1804807884], [0.2126390059, 0.7151686788, 0.0721923154], [0.0193308187, 0.1191947798, 0.9505321522]];
const D65_2_D60: M3 = [[1.0130349146, 0.0061052578, -0.0149709436], [0.0076982301, 0.9981633521, -0.0050320385], [-0.0028413174, 0.0046851567, 0.9245061375]];
const D60_2_D65: M3 = [[0.9872240087, -0.0061132286, 0.0159532883], [-0.0075983718, 1.0018614847, 0.0053300358], [0.0030725771, -0.0050959615, 1.0816806031]];
const WIDE_2_XYZ: M3 = [[0.5441691, 0.2395926, 0.1666943], [0.2394656, 0.7021530, 0.0583814], [-0.0023439, 0.0361834, 1.0552183]];
const BLUE_CORRECT: M3 = [[0.9404372683, -0.0183068787, 0.0778696104], [0.0083786969, 0.8286599939, 0.1629613092], [0.0005471261, -0.0008833746, 1.0003362486]];
const BLUE_CORRECT_INV: M3 = [[1.06318, 0.0233956, -0.0865726], [-0.0106337, 1.20632, -0.19569], [-0.000590887, 0.00105248, 0.999538]];
const AP1_RGB2Y: [f32; 3] = [0.2722287168, 0.6740817658, 0.0536895174];

fn mm(a: &M3, b: &M3) -> M3 {
    let mut o = [[0.0; 3]; 3];
    for (r, row) in o.iter_mut().enumerate() {
        for (c, v) in row.iter_mut().enumerate() {
            *v = (0..3).map(|k| a[r][k] * b[k][c]).sum();
        }
    }
    o
}
fn mv(m: &M3, v: [f32; 3]) -> [f32; 3] {
    [0, 1, 2].map(|r| m[r][0] * v[0] + m[r][1] * v[1] + m[r][2] * v[2])
}
fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn lerp3(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    [0, 1, 2].map(|i| a[i] + (b[i] - a[i]) * t)
}
fn desat(c: [f32; 3], amount: f32) -> [f32; 3] {
    let y = dot(c, AP1_RGB2Y);
    lerp3([y; 3], c, amount)
}

fn rgb_2_saturation(c: [f32; 3]) -> f32 {
    let mn = c[0].min(c[1]).min(c[2]);
    let mx = c[0].max(c[1]).max(c[2]);
    (mx.max(1e-10) - mn.max(1e-10)) / mx.max(1e-2)
}
fn rgb_2_yc(c: [f32; 3]) -> f32 {
    let [r, g, b] = c;
    let chroma = (b * (b - g) + g * (g - r) + r * (r - b)).max(0.0).sqrt();
    (b + g + r + 1.75 * chroma) / 3.0
}
fn sigmoid_shaper(x: f32) -> f32 {
    let t = (1.0 - (0.5 * x).abs()).max(0.0);
    0.5 * (1.0 + x.signum() * (1.0 - t * t))
}
fn glow_fwd(yc: f32, gain: f32, mid: f32) -> f32 {
    if yc <= 2.0 / 3.0 * mid {
        gain
    } else if yc >= 2.0 * mid {
        0.0
    } else {
        gain * (mid / yc - 0.5)
    }
}
fn rgb_2_hue(c: [f32; 3]) -> f32 {
    let mut h = if c[0] == c[1] && c[1] == c[2] {
        0.0
    } else {
        (3f32.sqrt() * (c[1] - c[2])).atan2(2.0 * c[0] - c[1] - c[2]).to_degrees()
    };
    if h < 0.0 {
        h += 360.0;
    }
    h.clamp(0.0, 360.0)
}
fn smoothstep(a: f32, b: f32, x: f32) -> f32 {
    let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// the film curve's settings (FPostProcessSettings Film*)
#[derive(Clone, Copy, Debug)]
pub struct Film {
    pub slope: f32,
    pub toe: f32,
    pub shoulder: f32,
    pub black_clip: f32,
    pub white_clip: f32,
}

impl Default for Film {
    fn default() -> Film {
        Film { slope: 0.88, toe: 0.55, shoulder: 0.26, black_clip: 0.0, white_clip: 0.04 }
    }
}

/// the colour settings the LUT is baked from (FPostProcessSettings), only those AJ's stages set
#[derive(Clone, Copy, Debug)]
pub struct Grade {
    pub film: Film,
    pub tone_curve_amount: f32,
    pub expand_gamut: f32,
    pub blue_correction: f32,
    /// ColorGamma.xyz * w
    pub gamma: [f32; 3],
}

impl Default for Grade {
    /// UE's defaults
    fn default() -> Grade {
        Grade { film: Film::default(), tone_curve_amount: 1.0, expand_gamut: 1.0, blue_correction: 0.6, gamma: [1.0; 3] }
    }
}

impl Grade {
    /// BP_PostProcessVolumeActor's overrides (the stages' instances don't change these)
    pub fn aj() -> Grade {
        Grade { tone_curve_amount: 0.0, expand_gamut: 0.0, gamma: [0.868888, 0.868888, 0.92], ..Grade::default() }
    }
}

/// TonemapCommon.ush FilmToneMap: AP1 in, AP1 out
fn film_tone_map(ap1: [f32; 3], f: &Film) -> [f32; 3] {
    let ap1_2_ap0 = mm(&XYZ_2_AP0, &AP1_2_XYZ);
    let mut ap0 = mv(&ap1_2_ap0, ap1);
    // glow module
    let sat = rgb_2_saturation(ap0);
    let yc = rgb_2_yc(ap0);
    let s = sigmoid_shaper((sat - 0.4) / 0.2);
    let glow = 1.0 + glow_fwd(yc, 0.05 * s, 0.08);
    ap0 = ap0.map(|v| v * glow);
    // red modifier
    let hue = rgb_2_hue(ap0);
    let mut centered = hue;
    if centered < -180.0 {
        centered += 360.0;
    } else if centered > 180.0 {
        centered -= 360.0;
    }
    let w = smoothstep(0.0, 1.0, 1.0 - (2.0 * centered / 135.0).abs());
    ap0[0] += w * w * sat * (0.03 - ap0[0]) * (1.0 - 0.82);

    let mut c = mv(&AP0_2_AP1_MAT, ap0).map(|v| v.max(0.0));
    c = desat(c, 0.96);
    let toe_scale = 1.0 + f.black_clip - f.toe;
    let shoulder_scale = 1.0 + f.white_clip - f.shoulder;
    let (in_match, out_match) = (0.18f32, 0.18f32);
    let toe_match = if f.toe > 0.8 {
        (1.0 - f.toe - out_match) / f.slope + in_match.log10()
    } else {
        let bt = (out_match + f.black_clip) / toe_scale - 1.0;
        in_match.log10() - 0.5 * ((1.0 + bt) / (1.0 - bt)).ln() * (toe_scale / f.slope)
    };
    let straight_match = (1.0 - f.toe) / f.slope - toe_match;
    let shoulder_match = f.shoulder / f.slope - straight_match;
    let tone = c.map(|v| {
        let lc = v.log10();
        let straight = f.slope * (lc + straight_match);
        let toe = -f.black_clip + (2.0 * toe_scale) / (1.0 + ((-2.0 * f.slope / toe_scale) * (lc - toe_match)).exp());
        let shoulder = (1.0 + f.white_clip) - (2.0 * shoulder_scale) / (1.0 + ((2.0 * f.slope / shoulder_scale) * (lc - shoulder_match)).exp());
        let toe = if lc < toe_match { toe } else { straight };
        let shoulder = if lc > shoulder_match { shoulder } else { straight };
        let mut t = ((lc - toe_match) / (shoulder_match - toe_match)).clamp(0.0, 1.0);
        if shoulder_match < toe_match {
            t = 1.0 - t;
        }
        t = (3.0 - 2.0 * t) * t * t;
        let r = toe + (shoulder - toe) * t;
        if r.is_nan() {
            0.0
        } else {
            r
        }
    });
    desat(tone, 0.93).map(|v| v.max(0.0))
}

/// GammaCorrectionCommon.ush LogToLin
pub fn log_to_lin(x: f32) -> f32 {
    ((x - 444.0 / 1023.0) * 14.0).exp2() * 0.18
}

fn linear_to_srgb(l: f32) -> f32 {
    if l < 0.00313067 {
        l * 12.92
    } else {
        l.powf(1.0 / 2.4) * 1.055 - 0.055
    }
}

/// the display (sRGB-encoded) colour UE's tonemapper gives a linear scene colour (after exposure)
pub fn tonemap(lin: [f32; 3], g: &Grade) -> [f32; 3] {
    let srgb_2_ap1 = mm(&XYZ_2_AP1, &mm(&D65_2_D60, &SRGB_2_XYZ));
    let ap1_2_srgb = mm(&XYZ_2_SRGB, &mm(&D60_2_D65, &AP1_2_XYZ));
    let ap0_2_ap1 = mm(&XYZ_2_AP1, &AP0_2_XYZ);
    let ap1_2_ap0 = mm(&XYZ_2_AP0, &AP1_2_XYZ);
    let mut ap1 = mv(&srgb_2_ap1, lin);
    // expand bright saturated colours outside sRGB (ExpandGamut 1)
    let luma = dot(ap1, AP1_RGB2Y);
    if luma > 0.0 {
        let chroma = ap1.map(|v| v / luma - 1.0);
        let dist = dot(chroma, chroma);
        let amount = (1.0 - (-4.0 * dist).exp2()) * (1.0 - (-4.0 * g.expand_gamut * luma * luma).exp2());
        let expand = mm(&mm(&XYZ_2_AP1, &WIDE_2_XYZ), &ap1_2_srgb);
        ap1 = lerp3(ap1, mv(&expand, ap1), amount);
    }
    let blue = mm(&ap0_2_ap1, &mm(&BLUE_CORRECT, &ap1_2_ap0));
    let blue_inv = mm(&ap0_2_ap1, &mm(&BLUE_CORRECT_INV, &ap1_2_ap0));
    // ColorCorrectAll with only ColorGamma set: every band reduces to pow(c, 1 / gamma)
    ap1 = [0, 1, 2].map(|i| ap1[i].max(0.0).powf(1.0 / g.gamma[i]));
    ap1 = lerp3(ap1, mv(&blue, ap1), g.blue_correction);
    ap1 = lerp3(ap1, film_tone_map(ap1, &g.film), g.tone_curve_amount);
    ap1 = lerp3(ap1, mv(&blue_inv, ap1), g.blue_correction);
    mv(&ap1_2_srgb, ap1).map(|v| linear_to_srgb(v.max(0.0)).clamp(0.0, 1.0))
}

/// a stage's colour-grading LUT (FPostProcessSettings ColorGradingLUT): UE's unwrapped 16x(16*16) strip, red along
/// x within a slice, green along y, blue across slices, holding display (sRGB-encoded) values; weighted by
/// ColorGradingIntensity against the neutral LUT (PostProcessCombineLUTs: LUTWeights[0] neutral, [1] this one)
#[derive(Clone, Debug)]
pub struct StageLut {
    size: usize,
    px: Vec<[f32; 3]>,
    pub intensity: f32,
}

impl StageLut {
    /// from the exported texture (w = size * size, h = size)
    pub fn from_image(img: &crate::import::Image, intensity: f32) -> Option<StageLut> {
        let size = img.h as usize;
        if size < 2 || img.w as usize != size * size || img.rgba.len() < size * size * size * 4 {
            return None;
        }
        let px = img.rgba.chunks(4).map(|c| [c[0] as f32 / 255.0, c[1] as f32 / 255.0, c[2] as f32 / 255.0]).collect();
        Some(StageLut { size, px, intensity })
    }

    /// UnwrappedTexture3DSample: bilinear within the two nearest blue slices, then a lerp between them
    pub fn sample(&self, c: [f32; 3]) -> [f32; 3] {
        let n = self.size;
        let f = (n - 1) as f32;
        let at = |r: usize, g: usize, b: usize| self.px[g * n * n + b * n + r];
        let split = |v: f32| {
            let x = v.clamp(0.0, 1.0) * f;
            let i = (x.floor() as usize).min(n - 2);
            (i, x - i as f32)
        };
        let ((r0, fr), (g0, fg), (b0, fb)) = (split(c[0]), split(c[1]), split(c[2]));
        let mut out = [0.0f32; 3];
        for (db, wb) in [(0, 1.0 - fb), (1, fb)] {
            for (dg, wg) in [(0, 1.0 - fg), (1, fg)] {
                for (dr, wr) in [(0, 1.0 - fr), (1, fr)] {
                    let p = at(r0 + dr, g0 + dg, b0 + db);
                    let w = wb * wg * wr;
                    for k in 0..3 {
                        out[k] += p[k] * w;
                    }
                }
            }
        }
        out
    }

    /// the graded display colour: neutral and this LUT blended by the intensity
    pub fn grade(&self, c: [f32; 3]) -> [f32; 3] {
        let l = self.sample(c);
        [0, 1, 2].map(|k| c[k] + (l[k] - c[k]) * self.intensity)
    }
}

/// LUT edge length (r.LUT.Size)
pub const LUT_SIZE: u32 = 32;

/// the LUT as Rgb10a2Unorm texels (x = red fastest, then green, then blue), indexed by the log encoding of
/// PostProcessTonemap.usf ColorLookupTable
pub fn lut(grade: &Grade) -> Vec<u32> {
    lut_with(grade, None)
}

/// the LUT with a stage's colour-grading LUT on top
pub fn lut_with(grade: &Grade, stage: Option<&StageLut>) -> Vec<u32> {
    let n = LUT_SIZE;
    let zero = log_to_lin(0.0);
    let mut out = Vec::with_capacity((n * n * n) as usize);
    for b in 0..n {
        for g in 0..n {
            for r in 0..n {
                let enc = [r, g, b].map(|i| i as f32 / (n - 1) as f32);
                let lin = enc.map(|e| log_to_lin(e) - zero);
                let c = tonemap(lin, grade);
                let c = stage.map_or(c, |s| s.grade(c));
                let q = c.map(|v| (v * 1023.0).round() as u32);
                out.push(q[0] | q[1] << 10 | q[2] << 20 | 3 << 30);
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grey_and_white() {
        let f = Grade::default();
        // middle grey stays near middle grey (0.18 linear = 0.46 sRGB; the curve lands a little under)
        let g = tonemap([0.18; 3], &f);
        assert!((g[0] - g[2]).abs() < 0.01 && g[0] > 0.35 && g[0] < 0.5, "{g:?}");
        // very bright saturates to white without clipping hue to a primary first
        let w = tonemap([50.0; 3], &f);
        assert!(w.iter().all(|v| *v > 0.97), "{w:?}");
        assert_eq!(tonemap([0.0; 3], &f), [0.0; 3]);
        assert_eq!(lut(&f).len(), 32 * 32 * 32);
        // AJ: no curve, so 1.0 is white and 0.5 is ~0.5^(1.15) in sRGB
        let a = Grade::aj();
        let w = tonemap([1.0; 3], &a);
        assert!(w.iter().all(|v| *v > 0.99), "{w:?}");
        let h = tonemap([0.5; 3], &a);
        assert!(h[0] > 0.62 && h[0] < 0.72 && h[2] > h[0], "{h:?}");
    }
}

#[cfg(test)]
mod stage_lut_tests {
    use super::*;

    fn neutral(n: u32, f: impl Fn([f32; 3]) -> [f32; 3]) -> crate::import::Image {
        let mut rgba = Vec::new();
        for g in 0..n {
            for b in 0..n {
                for r in 0..n {
                    let c = f([r, g, b].map(|i| i as f32 / (n - 1) as f32));
                    rgba.extend(c.map(|v| (v * 255.0).round() as u8));
                    rgba.push(255);
                }
            }
        }
        crate::import::Image { w: n * n, h: n, rgba }
    }

    #[test]
    fn neutral_lut_changes_nothing_and_intensity_blends() {
        let id = StageLut::from_image(&neutral(16, |c| c), 1.0).unwrap();
        for c in [[0.2, 0.5, 0.9], [1.0, 0.0, 0.3], [0.03, 0.97, 0.5]] {
            let g = id.grade(c);
            assert!((0..3).all(|k| (g[k] - c[k]).abs() < 0.004), "{c:?} -> {g:?}");
        }
        // a LUT that zeroes blue, at intensity 0.35: blue keeps 65 %
        let nb = StageLut::from_image(&neutral(16, |c| [c[0], c[1], 0.0]), 0.35).unwrap();
        let g = nb.grade([0.5, 0.5, 0.8]);
        assert!((g[2] - 0.8 * 0.65).abs() < 0.004 && (g[0] - 0.5).abs() < 0.004, "{g:?}");
        // wrong size: refused
        assert!(StageLut::from_image(&crate::import::Image { w: 10, h: 10, rgba: vec![0; 400] }, 1.0).is_none());
    }
}
