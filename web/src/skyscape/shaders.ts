// The skyscape's WGSL. Four passes:
//  1. `lut`: the clear sky in every direction (single scattering in a curved atmosphere, lit by
//     the sun and the moon), into a small table, redone only when the light moves.
//  2. `scene`: at hs resolution, the sky from the table, clouds lit by the sun through them,
//     a rainbow, the hills, fog and lightning inside the clouds. HDR, before exposure.
//  3. `ui`: at hs resolution, each panel's shadow on the scene, a soft contact shade around it
//     and the dry patch under it the rain can't reach.
//  4. `final`: full resolution: rain, snow and the bright marks (sun, moon, stars, the Milky
//     Way's light, bolts), exposure, tone mapping and the theme's brightness band; then, on top,
//     each panel's water beads, the drops running down its sides, splashes and snow on its top.
//
// Everything bright enough to break the band (the sun's disk, moon, stars, bolts, glints) is a
// small mark; everything that fills areas text may sit on keeps to the band.

/** Shared by every pass: the uniform block, the panels, and helpers. */
const COMMON = /* wgsl */ `
struct U {
  res: vec4f,       // target px w, h; css w, h
  time: vec4f,      // seconds, frame, px per css px, still (1 = reduced motion)
  camF: vec4f,      // forward, tanH
  camR: vec4f,      // right, tanV
  camU: vec4f,      // up, exposure bias
  sun: vec4f,       // direction, above-horizon light (0..1)
  moon: vec4f,      // direction, lit fraction
  sunCol: vec4f,    // sunlight through the air, glint strength
  moonCol: vec4f,   // moonlight, night (0..1)
  star0: vec4f,
  star1: vec4f,
  star2: vec4f,
  wx: vec4f,        // cloud, rain, snow, fog
  wx2: vec4f,       // flash level, flash x (-1..1), wind across (m/s), flash seed
  clouds: vec4f,    // drift x, z (km), thunder, cirrus drift
  cover: vec4f,     // wet, snow depth, rainbow, panel count
  shadow: vec4f,    // dx, dy (css px), strength, blur
  band: vec4f,      // min, max luminance; mark headroom; output is linear (1) or sRGB-encoded (0)
  tintNight: vec4f, // linear
  tintLand: vec4f,  // linear
  sunPx: vec4f,     // sun on screen (css px), real land (1: the skyline buffer holds it), horizon (css px from the top)
}
@group(0) @binding(0) var<uniform> u: U;

const PI = 3.14159265;
const TAU = 6.2831853;
const LUMA = vec3f(0.2126, 0.7152, 0.0722);
// The sky table and the scene are half floats; a moonless night is about 1e-7 of the sun, below
// what they hold well, so both are stored this much brighter and scaled back when read.
const STORE = 2048.0;
fn stored(c: vec3f) -> vec3f { return min(c * STORE, vec3f(60000.0)); }

fn hash12(p: vec2f) -> f32 {
  var p3 = fract(vec3f(p.xyx) * 0.1031);
  p3 += dot(p3, p3.yzx + 33.33);
  return fract((p3.x + p3.y) * p3.z);
}
fn hash22(p: vec2f) -> vec2f {
  var p3 = fract(vec3f(p.xyx) * vec3f(0.1031, 0.1030, 0.0973));
  p3 += dot(p3, p3.yzx + 33.33);
  return fract((p3.xx + p3.yz) * p3.zy);
}
fn hash42(p: vec2f) -> vec4f {
  var p4 = fract(vec4f(p.xyxy) * vec4f(0.1031, 0.1030, 0.0973, 0.1099));
  p4 += dot(p4, p4.wzxy + 33.33);
  return fract((p4.xxyz + p4.yzzw) * p4.zywx);
}

fn cameraRay(css: vec2f) -> vec3f {
  let ndc = vec2f(css.x / u.res.z * 2.0 - 1.0, 1.0 - css.y / u.res.w * 2.0);
  return normalize(u.camF.xyz + ndc.x * u.camF.w * u.camR.xyz + ndc.y * u.camR.w * u.camU.xyz);
}

// Compass angle from the view's center, so seams stay behind you.
fn viewAngle(d: vec3f) -> f32 {
  let f = normalize(vec2f(u.camF.x, u.camF.z) + vec2f(1e-6, 0.0));
  return atan2(dot(d, u.camR.xyz), dot(d.xz, f));
}

fn spectrum(t: f32) -> vec3f {
  let r = clamp(1.6 - abs(4.0 * t - 3.2), 0.0, 1.0) + 0.5 * clamp(0.6 - abs(4.0 * t - 0.2), 0.0, 1.0);
  let g = clamp(1.4 - abs(4.0 * t - 2.1), 0.0, 1.0);
  let b = clamp(1.4 - abs(4.0 * t - 0.9), 0.0, 1.0);
  return vec3f(r, g, b);
}

fn lutUv(d: vec3f) -> vec2f {
  let el = asin(clamp(d.y, -1.0, 1.0));
  let az = atan2(d.x, -d.z);
  let v = 0.5 + 0.5 * sign(el) * sqrt(abs(el) / (PI * 0.5));
  return vec2f(fract(az / TAU), clamp(1.0 - v, 0.005, 0.995));
}

// How bright to show the scene: from the clear sky's zenith, adapting part of the way, so
// night stays darker than day without going black.
fn exposure(zenith: vec3f) -> f32 {
  let z = dot(zenith, LUMA);
  return 0.3 * pow(z + 2e-8, -0.8) * u.camU.w;
}

fn tonemap(c: vec3f) -> vec3f {
  // A filmic curve (Narkowicz's fit of ACES), then the theme's band.
  let x = max(c, vec3f(0.0));
  return clamp((x * (2.51 * x + 0.03)) / (x * (2.43 * x + 0.59) + 0.14), vec3f(0.0), vec3f(1.0));
}

// The scene fitted into the theme's band, hue held: the brightest noon sky lands on the band's
// top and a moonless night on its bottom, with the shading between kept. Only the luminance goes
// through the filmic curve; the hue comes from the scene's own light, since tone mapping each
// channel bleaches a bright sky toward white and a clear day would read as grey. Squeezing the
// light that much still washes colors out, so they get a little more saturation. Near black the
// scene's hue is noise, so it hands over to the theme's night tint there.
fn keepWithin(x: vec3f) -> vec3f {
  let c = max(x, vec3f(0.0));
  let lin = dot(c, LUMA);
  let y = tonemap(vec3f(lin)).x;
  let goal = mix(u.band.x, u.band.y, clamp(y, 0.0, 1.0));
  let night = u.tintNight.rgb / max(dot(u.tintNight.rgb, LUMA), 1e-6);
  let hue = mix(night, c / max(lin, 1e-9), smoothstep(0.004, 0.05, y));
  var o = hue * goal;
  o = max(mix(vec3f(goal), o, 1.4), vec3f(0.0));
  return o * (goal / max(dot(o, LUMA), 1e-7));
}

// Bright marks keep their color and may reach the display's headroom.
fn markTone(m: vec3f) -> vec3f {
  let h = u.band.z;
  return h * (vec3f(1.0) - exp(-m / h));
}

fn encode(c: vec3f) -> vec3f {
  if (u.band.w > 0.5) { return c; }
  let a = abs(c);
  let lo = a * 12.92;
  let hi = 1.055 * pow(a, vec3f(1.0 / 2.4)) - 0.055;
  return sign(c) * select(hi, lo, a <= vec3f(0.0031308));
}

fn sdRoundBox(p: vec2f, b: vec2f, r: f32) -> f32 {
  let q = abs(p) - b + r;
  return length(max(q, vec2f(0.0))) + min(max(q.x, q.y), 0.0) - r;
}

struct Panel { r: vec4f, p: vec4f }
@group(0) @binding(1) var<storage, read> panels: array<Panel>;

struct FullOut { @builtin(position) pos: vec4f, @location(0) uv: vec2f }
@vertex fn vsFull(@builtin(vertex_index) i: u32) -> FullOut {
  let xy = vec2f(f32((i << 1u) & 2u), f32(i & 2u));
  var o: FullOut;
  o.pos = vec4f(xy * 2.0 - 1.0, 0.0, 1.0);
  o.uv = vec2f(xy.x, 1.0 - xy.y);
  return o;
}
`

/** The clear sky in every direction: azimuth across, elevation down (zenith at the top). */
export const LUT_WGSL = COMMON + /* wgsl */ `
const RG = 6360.0;
const RT = 6440.0;
const BR = vec3f(5.802e-3, 13.558e-3, 33.1e-3);
const BM = 3.996e-3;
const BME = 4.40e-3;
const BO = vec3f(0.650e-3, 1.881e-3, 0.085e-3);

fn dens(h: f32) -> vec3f { return vec3f(exp(-h / 8.0), exp(-h / 1.2), max(0.0, 1.0 - abs(h - 25.0) / 15.0)); }
fn ext(d: vec3f) -> vec3f { return BR * d.x + vec3f(BME * d.y) + BO * d.z; }
fn exitTop(o: vec3f, d: vec3f) -> f32 {
  let b = dot(o, d);
  let c = dot(o, o) - RT * RT;
  return -b + sqrt(max(b * b - c, 0.0));
}
fn hitsGround(o: vec3f, d: vec3f) -> f32 {
  let b = dot(o, d);
  let c = dot(o, o) - RG * RG;
  let disc = b * b - c;
  if (disc < 0.0 || b > 0.0) { return -1.0; }
  return -b - sqrt(disc);
}
fn toLight(p: vec3f, l: vec3f) -> vec3f {
  // Soft earth shadow: fade over 6 km either side of the line where the earth hides the light.
  let b = dot(p, l);
  var lit = 1.0;
  if (b < 0.0) { lit = smoothstep(-6.0, 6.0, sqrt(max(dot(p, p) - b * b, 0.0)) - RG); }
  let t = exitTop(p, l);
  let ds = t / 6.0;
  var od = vec3f(0.0);
  for (var i = 0; i < 6; i++) {
    let q = p + l * (f32(i) + 0.5) * ds;
    od += ext(dens(length(q) - RG)) * ds;
  }
  return exp(-od) * lit;
}

@fragment fn fsLut(fin: FullOut) -> @location(0) vec4f {
  let v = 1.0 - fin.uv.y;
  let l = v * 2.0 - 1.0;
  let el = sign(l) * l * l * PI * 0.5;
  let az = fin.uv.x * TAU;
  let d = vec3f(cos(el) * sin(az), sin(el), -cos(el) * cos(az));
  let o = vec3f(0.0, RG + 0.2, 0.0);
  var tmax = exitTop(o, d);
  let tg = hitsGround(o, d);
  if (tg > 0.0) { tmax = tg; }
  tmax = min(tmax, 400.0);
  let n = 24;
  let ds = tmax / f32(n);
  let ls = u.sun.xyz;
  let lm = u.moon.xyz;
  let mus = dot(d, ls);
  let mum = dot(d, lm);
  let g = 0.76;
  let pr = 3.0 / (16.0 * PI);
  let prs = pr * (1.0 + mus * mus);
  let prm = pr * (1.0 + mum * mum);
  let pms = (1.0 - g * g) / (4.0 * PI * pow(1.0 + g * g - 2.0 * g * mus, 1.5));
  let pmm = (1.0 - g * g) / (4.0 * PI * pow(1.0 + g * g - 2.0 * g * mum, 1.5));
  let moonI = 2.5e-6 * u.moon.w * step(-0.05, lm.y);
  var od = vec3f(0.0);
  var sum = vec3f(0.0);
  for (var i = 0; i < n; i++) {
    let p = o + d * (f32(i) + 0.5) * ds;
    let dd = dens(length(p) - RG);
    let e = ext(dd) * ds;
    let tv = exp(-(od + e * 0.5));
    od += e;
    let sr = BR * dd.x;
    let sm = BM * dd.y;
    var s = toLight(p, ls) * (sr * prs + vec3f(sm * pms));
    if (moonI > 0.0) { s += toLight(p, lm) * (sr * prm + vec3f(sm * pmm)) * moonI; }
    sum += tv * s * ds;
  }
  // The sun's light is 20 units; a moonless night still has starlight and airglow.
  let glow = vec3f(0.6, 0.75, 1.0) * 6e-8 * (1.0 - abs(d.y) * 0.5);
  return vec4f(stored(sum * 20.0 + glow), 1.0);
}
`

/** The sky, clouds, hills, fog and the glow of lightning, at hs resolution, HDR. */
export const SCENE_WGSL = COMMON + /* wgsl */ `
@group(1) @binding(0) var lut: texture_2d<f32>;
@group(1) @binding(1) var lin: sampler;
@group(1) @binding(2) var noise: texture_2d<f32>;
// The land around the home (far, middle, near), in degrees every half degree of bearing.
@group(1) @binding(3) var<storage, read> skyline: array<f32>;

fn sky(d: vec3f) -> vec3f { return textureSampleLevel(lut, lin, lutUv(d), 0.0).rgb / STORE; }
fn n2(p: vec2f) -> f32 { return textureSampleLevel(noise, lin, p / 256.0, 0.0).r; }
fn fbm(p0: vec2f, oct: i32) -> f32 {
  var p = p0;
  var a = 0.5;
  var s = 0.0;
  let rot = mat2x2f(0.8, 0.6, -0.6, 0.8);
  for (var i = 0; i < oct; i++) {
    s += a * n2(p);
    p = rot * p * 2.03 + vec2f(17.1, 9.3);
    a *= 0.5;
  }
  return s;
}

// Cloud density at a point on the cloud deck (km), for a cover of 0..1.
fn cloudAt(p: vec2f, cover: f32, full: bool) -> f32 {
  let q = p * 0.5 + u.clouds.xy;
  var n: f32;
  if (full) {
    let warp = vec2f(fbm(q * 0.35 + 3.1, 3), fbm(q * 0.35 + 7.7, 3)) - 0.5;
    n = fbm(q + warp * 1.4, 5);
  } else {
    n = fbm(q, 3);
  }
  // fbm sits mostly between 0.3 and 0.65: past about 0.85 cover the deck closes.
  let lo = mix(0.72, 0.0, cover);
  return smoothstep(lo, lo + 0.28, n);
}

// Real hills are drawn this much taller than they are: a mountain range 50 km off is a degree or
// two high, a thin line on a screen.
const LAND_STRETCH = 2.0;

fn skylineAt(layer: u32, bearing: f32) -> f32 {
  let f = fract(bearing / 360.0) * 720.0;
  let i0 = u32(floor(f)) % 720u;
  let i1 = (i0 + 1u) % 720u;
  return mix(skyline[layer * 720u + i0], skyline[layer * 720u + i1], fract(f));
}

fn landHeight(az: f32, bearing: f32, layer: f32) -> f32 {
  // Ridge heights in degrees above the horizon, by view angle, for each layer (0 far .. 2 near).
  let x = az * (3.0 + layer * 5.0) + layer * 41.0;
  let h = fbm(vec2f(x, layer * 37.0 + 5.0), 4);
  let base = mix(2.6, 0.2, layer / 2.0);
  let amp = mix(6.5, 3.2, layer / 2.0);
  let made = base + amp * (h - 0.35);
  if (u.sunPx.z < 0.5) { return made; }
  // The real land, with a little roughness finer than the elevation map, and never quite flat:
  // gentle made-up hills, a third as tall, show where the land is level.
  let rough = 0.3 * (fbm(vec2f(az * (40.0 + layer * 30.0), layer * 11.0 + 3.0), 3) - 0.45);
  return max(skylineAt(u32(layer), bearing) * LAND_STRETCH + rough, made * 0.3);
}

@fragment fn fsScene(fin: FullOut) -> @location(0) vec4f {
  let css = fin.uv * u.res.zw;
  let d = cameraRay(css);
  let zenith = textureLoad(lut, vec2i(0, 0), 0).rgb / STORE;
  let cover = u.wx.x;
  let rain = u.wx.y;
  let snow = u.wx.z;
  let fog = u.wx.w;
  let flash = u.wx2.x;
  let ls = u.sun.xyz;
  let elDeg = degrees(asin(clamp(d.y, -1.0, 1.0)));
  let az = viewAngle(d);
  // The compass bearing (degrees from north toward east) the pixel looks along.
  let bearing = degrees(atan2(d.x, -d.z));
  // Under a thick deck the low sky goes grey too: the clear sky's color only shows through gaps.
  let deck = smoothstep(0.7, 1.0, cover);
  let clearHorizon = sky(normalize(vec3f(d.x, 0.02, d.z)));
  let horizon = mix(clearHorizon, vec3f(dot(clearHorizon, LUMA)) * vec3f(0.92, 0.97, 1.08), deck * 0.8);
  // Light falling on things: the sun and moon through the air, and the sky's glow.
  let sunLight = u.sunCol.rgb * 20.0 * u.sun.w;
  let moonLight = u.moonCol.rgb * 20.0 * 2.5e-6;
  let ambient = zenith * 2.2 + horizon * 0.6;

  var col = sky(d);
  var open = 1.0; // how much of space shows through (stars, sun and moon disks)

  // A rainbow (and a fainter second bow outside it) round the point opposite the sun.
  if (u.cover.z > 0.0) {
    let ang = degrees(acos(clamp(dot(d, -ls), -1.0, 1.0)));
    let t1 = (ang - 40.4) / 2.3;
    let t2 = (53.6 - ang) / 3.2;
    var bow = vec3f(0.0);
    if (t1 > 0.0 && t1 < 1.0) { bow += spectrum(t1) * sin(t1 * PI); }
    if (t2 > 0.0 && t2 < 1.0) { bow += 0.35 * spectrum(t2) * sin(t2 * PI); }
    let dark = select(0.0, 0.12, ang > 42.7 && ang < 50.4);
    col = col * (1.0 - dark * u.cover.z) + bow * sunLight * 0.006 * u.cover.z * smoothstep(-2.0, 6.0, elDeg);
  }

  // High cirrus: thin streaks lit by the sun, pink at dusk.
  if (d.y > 0.0 && cover < 0.95) {
    let t = 9.0 / (d.y + 0.035);
    let p = d.xz * t;
    let c = fbm(vec2f(p.x * 0.08 + u.clouds.w, p.y * 0.3), 4);
    let ci = smoothstep(0.52, 0.85, c) * (0.35 + 0.4 * (1.0 - abs(cover - 0.4))) * smoothstep(0.0, 0.12, d.y);
    let lit = sunLight * 0.02 * (1.0 + 3.0 * pow(max(dot(d, ls), 0.0), 8.0)) + ambient * 0.25 + moonLight * 0.02;
    col = mix(col, lit, ci * 0.55);
    open *= 1.0 - ci * 0.5;
  }

  // The cloud deck, 2 km up, over a curved earth so it thins into haze at the horizon.
  if (d.y > -0.01 && cover > 0.01) {
    let R = 6360.0;
    let H = 2.0;
    let dy = max(d.y, 0.0);
    let t = -R * dy + sqrt(R * R * dy * dy + 2.0 * R * H + H * H);
    let p = d.xz * t;
    let dens = cloudAt(p, cover, true);
    let storm = smoothstep(0.75, 1.0, cover) * (rain * 0.6 + u.clouds.z * 0.5);
    // Light through the cloud toward the sun, two steps; overcast decks are thick.
    let toward = normalize(ls.xz + vec2f(1e-4)) * 1.4;
    let d1 = cloudAt(p + toward, cover, false);
    let d2 = cloudAt(p + toward * 2.5, cover, false);
    let thick = mix(2.2, 5.5, cover * cover) * (1.0 + storm);
    let through = exp(-(d1 + d2 * 0.7) * thick);
    let mu = dot(d, ls);
    let hg = 0.65 + 2.4 * pow(max(mu, 0.0), 12.0);
    let powder = 1.0 - exp(-dens * 4.0);
    var lit = sunLight * 0.0115 * (through * hg * powder + 0.06 * (1.0 - 0.7 * smoothstep(0.7, 1.0, cover))) + ambient * (0.32 - 0.12 * storm) * (1.0 - 0.45 * dens);
    lit += moonLight * 0.012 * (through + 0.1);
    lit *= 1.0 - 0.55 * storm;
    // A thick deck mixes its light into a dull grey underneath.
    lit = mix(lit, vec3f(dot(lit, LUMA)) * vec3f(0.92, 0.97, 1.08), deck * 0.85);
    // Lightning lights the clouds from inside, around where it strikes.
    if (flash > 0.0) {
      let fx = (css.x / u.res.z * 2.0 - 1.0) - u.wx2.y;
      lit += vec3f(0.75, 0.8, 1.0) * flash * exp(-fx * fx * 6.0) * (0.5 + dens) * 0.9 / max(exposure(zenith), 1e-3) * 0.2;
    }
    let haze = smoothstep(0.0, 0.18, d.y);
    let alpha = clamp(dens * mix(0.75, 1.0, cover) * haze + smoothstep(0.7, 0.95, cover) * haze * 0.9, 0.0, 1.0);
    col = mix(col, mix(horizon * 0.9, lit, haze), alpha);
    // The deck hides space down to the horizon, even where it thins into haze.
    open *= 1.0 - max(alpha, deck * 0.97);
  }

  // Hills: three ridges, the far ones fading into the air; snow lightens their tops.
  // The theme's land color gives the hue; the ground reflects about a tenth of the light on it.
  let landCol = u.tintLand.rgb / max(dot(u.tintLand.rgb, LUMA), 1e-5) * 0.1;
  var landHit = false;
  for (var i = 0; i < 3; i++) {
    let layer = f32(i);
    let h = landHeight(az, bearing, layer);
    if (elDeg < h) {
      landHit = true;
      let air = mix(0.72, 0.18, layer / 2.0);
      let shade = landCol * (ambient * 1.4 + sunLight * 0.004 * max(ls.y, 0.0));
      var ground = shade;
      if (snow > 0.0 || u.cover.y > 0.0) {
        let top = smoothstep(h - 2.5, h - 0.2, elDeg);
        ground = mix(ground, (ambient * 1.6 + sunLight * 0.006 * max(ls.y, 0.0)) * 0.6, max(u.cover.y, snow) * (0.45 + 0.4 * top));
      }
      // A few lit windows on the middle hills at night.
      if (i == 1 && u.moonCol.w > 0.3) {
        let cell = floor(vec2f(az * 400.0, elDeg * 4.0));
        let hh = hash12(cell);
        if (hh > 0.985 && elDeg < h - 0.8) { ground += vec3f(1.0, 0.62, 0.3) * 3e-3 / max(exposure(zenith), 1e-6) * u.moonCol.w * 0.05; }
      }
      col = mix(ground, horizon, air * (1.0 - 0.3 * fog));
      open = 0.0;
    }
  }
  if (!landHit && elDeg < 0.0) {
    col = horizon;
    open = 0.0;
  }
  // Rain-soaked ground below the near ridge reflects the sky a little.
  if (elDeg < -3.0 && u.cover.x > 0.0) { col = mix(col, horizon * 0.5, 0.25 * u.cover.x * smoothstep(-3.0, -12.0, elDeg)); }

  // Fog and the grey wall of heavy rain and snow.
  let veil = clamp(fog * mix(0.95, 0.55, smoothstep(-5.0, 30.0, elDeg)) + (rain * 0.35 + snow * 0.4) * smoothstep(25.0, -3.0, elDeg), 0.0, 0.97);
  let fogCol = mix(horizon, ambient * 0.42, 0.5) * (1.0 - 0.3 * rain);
  col = mix(col, fogCol, veil);
  open *= 1.0 - veil;
  return vec4f(stored(col), open);
}
`

/** Panel shadows, contact shade and the dry patch under each, into a hs-resolution layer. */
export const UI_WGSL = COMMON + /* wgsl */ `
struct UiOut { @builtin(position) pos: vec4f, @location(0) css: vec2f, @location(1) @interpolate(flat) id: u32 }

@vertex fn vsUi(@builtin(vertex_index) vi: u32, @builtin(instance_index) id: u32) -> UiOut {
  let r = panels[id].r;
  let pad = u.shadow.w * 2.0 + 18.0;
  let lo = r.xy - vec2f(pad) + min(u.shadow.xy, vec2f(0.0));
  let hi = r.xy + r.zw + vec2f(pad) + max(u.shadow.xy, vec2f(0.0)) + vec2f(0.0, 140.0);
  let corner = vec2f(f32((vi == 1u) || (vi == 2u) || (vi == 4u)), f32((vi == 2u) || (vi == 4u) || (vi == 5u)));
  let css = mix(lo, hi, corner);
  var o: UiOut;
  o.pos = vec4f(css.x / u.res.z * 2.0 - 1.0, 1.0 - css.y / u.res.w * 2.0, 0.0, 1.0);
  o.css = css;
  o.id = id;
  return o;
}

@fragment fn fsUi(fin: UiOut) -> @location(0) vec4f {
  let pr = panels[fin.id];
  let hs = pr.r.zw * 0.5;
  let c = pr.r.xy + hs;
  let d = sdRoundBox(fin.css - c, hs, pr.p.x);
  let ds = sdRoundBox(fin.css - c - u.shadow.xy, hs, pr.p.x);
  let b = u.shadow.w;
  let shadow = (1.0 - smoothstep(-b, b, ds)) * u.shadow.z;
  let contact = exp(-max(d, 0.0) / 9.0) * 0.32 * step(0.0, d);
  // Rain slants with the wind; under a panel it stays dry for a while.
  let below = fin.css.y - (pr.r.y + pr.r.w);
  let slant = -u.wx2.z * 0.08;
  let sx = fin.css.x - slant * max(below, 0.0);
  let inside = smoothstep(pr.r.x - 2.0, pr.r.x + 6.0, sx) * smoothstep(pr.r.x + pr.r.z + 2.0, pr.r.x + pr.r.z - 6.0, sx);
  let dry = inside * smoothstep(0.0, 4.0, below) * smoothstep(130.0, 20.0, below);
  return vec4f(max(shadow, contact), dry, 0.0, 0.0);
}
`

/** Full resolution: the scene with weather in front, marks, tone, then the panels' water and snow. */
export const FINAL_WGSL = COMMON + /* wgsl */ `
@group(1) @binding(0) var sceneTex: texture_2d<f32>;
@group(1) @binding(1) var lin: sampler;
@group(1) @binding(2) var noise: texture_2d<f32>;
@group(1) @binding(3) var lut: texture_2d<f32>;
@group(1) @binding(4) var uiTex: texture_2d<f32>;
@group(1) @binding(5) var edge: sampler;

fn n2(p: vec2f) -> f32 { return textureSampleLevel(noise, lin, p / 256.0, 0.0).r; }
fn zen() -> vec3f { return textureLoad(lut, vec2i(0, 0), 0).rgb / STORE; }
fn sceneAt(css: vec2f) -> vec4f {
  let s = textureSampleLevel(sceneTex, edge, css / u.res.zw, 0.0);
  return vec4f(s.rgb / STORE, s.a);
}

fn starField(d: vec3f, pxAngle: f32) -> vec3f {
  let e = vec3f(dot(u.star0.xyz, d), dot(u.star1.xyz, d), dot(u.star2.xyz, d));
  let a = abs(e);
  var uv: vec2f;
  var face: f32;
  if (a.x >= a.y && a.x >= a.z) { uv = e.yz / a.x; face = sign(e.x); }
  else if (a.y >= a.z) { uv = e.xz / a.y; face = 2.0 + sign(e.y); }
  else { uv = e.xy / a.z; face = 4.0 + sign(e.z); }
  let cells = 180.0;
  let g = (uv * 0.5 + 0.5) * cells;
  let cell = floor(g);
  let h = hash42(cell + face * 1000.0);
  if (h.x > 0.045) { return vec3f(0.0); }
  let at = cell + 0.15 + h.yz * 0.7;
  let dist = length(g - at) * (2.0 / cells) * 0.785 / pxAngle; // in px
  let mag = pow(h.w, 6.0) * 26.0 + 0.2 + h.y * 0.3;
  let tw = select(0.8 + 0.2 * sin(u.time.x * (2.0 + h.y * 4.0) + h.z * 40.0), 1.0, u.time.w > 0.5);
  let tint = mix(vec3f(0.75, 0.85, 1.0), vec3f(1.0, 0.85, 0.7), h.z);
  return tint * mag * tw * exp(-dist * dist * 1.6) * 0.15;
}

fn milkyWay(d: vec3f) -> f32 {
  let e = vec3f(dot(u.star0.xyz, d), dot(u.star1.xyz, d), dot(u.star2.xyz, d));
  // The galactic north pole: RA 192.86°, Dec 27.13°.
  let gp = vec3f(-0.8676, -0.1981, 0.4560);
  let b = dot(e, gp);
  let band = exp(-b * b * 30.0);
  let m = n2(e.xy * 90.0 + e.z * 31.0) * 0.6 + n2(e.yz * 230.0) * 0.4;
  let rift = smoothstep(0.0, 0.5, abs(b * 6.0 + (m - 0.5) * 0.9));
  return band * (0.4 + 0.9 * m) * mix(0.35, 1.0, rift);
}

fn rainLayer(css: vec2f, scale: f32, speed: f32, density: f32, t: f32) -> f32 {
  // Streaks slanted by the wind, falling through columns of cells.
  let slant = -u.wx2.z * 0.08;
  let p = vec2f(css.x + css.y * slant, css.y) / scale;
  let col = floor(p.x / 7.0);
  let hc = hash22(vec2f(col, scale));
  let y = p.y / 60.0 - t * speed * (0.8 + 0.4 * hc.x) + hc.y * 50.0;
  let cell = floor(y);
  let h = hash22(vec2f(col, cell + scale * 13.0));
  if (h.x > density) { return 0.0; }
  let fy = fract(y);
  let len = 0.18 + 0.25 * h.y;
  let along = smoothstep(0.0, len * 0.3, fy) * smoothstep(len, len * 0.6, fy);
  let fx = abs(fract(p.x / 7.0) - 0.5 - (h.y - 0.5) * 0.6) * 7.0 * scale;
  let w = 0.55 * scale;
  return along * smoothstep(w + 0.6, w * 0.3, fx);
}

fn snowLayer(css: vec2f, scale: f32, speed: f32, density: f32, t: f32) -> f32 {
  let cellSize = 46.0 * scale;
  let drift = u.wx2.z * 9.0 * t * (0.5 + scale * 0.5);
  let p = vec2f(css.x - drift, css.y - t * speed * 34.0 * scale);
  let cell = floor(p / cellSize);
  var s = 0.0;
  for (var j = 0; j < 2; j++) {
    for (var i = 0; i < 2; i++) {
      let c = cell + vec2f(f32(i), f32(j)) - 0.5;
      let h = hash42(c + scale * 7.0);
      if (h.x > density) { continue; }
      let wob = vec2f(sin(t * (0.6 + h.y) + h.z * 6.0) * 9.0 * scale, 0.0);
      let at = (c + 0.2 + h.yz * 0.6) * cellSize + wob;
      let r = (0.9 + h.w * 1.6) * scale;
      let dist = length(p - at);
      s += smoothstep(r + 0.8, r * 0.3, dist) * (0.6 + 0.4 * h.w);
    }
  }
  return s;
}

fn bolt(css: vec2f) -> f32 {
  let x0 = (u.wx2.y * 0.5 + 0.5) * u.res.z;
  let top = u.res.w * 0.12;
  let bottom = u.sunPx.w;
  if (css.y < top || css.y > bottom) { return 0.0; }
  let t = (css.y - top) / max(bottom - top, 1.0);
  let s = u.wx2.w;
  let j = (n2(vec2f(t * 9.0, s * 7.0)) - 0.5) * 70.0 + (n2(vec2f(t * 37.0, s * 3.0)) - 0.5) * 22.0 + (t * 2.0 - 1.0) * 30.0 * sin(s);
  let dx = abs(css.x - x0 - j * (0.3 + t));
  return exp(-dx * dx * 0.5) * 1.5 + exp(-dx * 0.07) * 0.08;
}

// The scene where a panel meets it: field and marks, before tone.
fn shade(field: vec3f, mark: vec3f, e: f32) -> vec3f {
  return encode(keepWithin(field * e) + markTone(mark * e));
}

@fragment fn fsFinal(fin: FullOut) -> @location(0) vec4f {
  let css = fin.uv * u.res.zw;
  let d = cameraRay(css);
  let s = sceneAt(css);
  var field = s.rgb;
  let open = s.a;
  let z = zen();
  let e = exposure(z);
  let ui = textureSampleLevel(uiTex, edge, fin.uv, 0.0);
  let t = u.time.x;
  let still = u.time.w > 0.5;
  let pxAngle = 2.0 * u.camR.w / u.res.w;

  var mark = vec3f(0.0);
  // The sun's disk, a little larger than life so it reads; measured on the screen so it stays
  // round near the edges of the wide view.
  let cs = dot(d, u.sun.xyz);
  let rs = 0.0095;
  if (cs > cos(0.12) && u.sun.w > 0.0 && u.sunPx.x > -1e3) {
    let perAngle = u.res.z * 0.5 / u.camF.w; // css px per radian at the middle of the view
    let a = length(css - u.sunPx.xy) / perAngle;
    let disk = smoothstep(rs, rs - pxAngle * 1.5, a);
    // Thin cloud dims it to a pale disk; a real deck hides it.
    let veil = open * smoothstep(0.15, 0.85, open);
    mark += u.sunCol.rgb * 20.0 * u.sun.w * (disk + exp(-a / 0.012) * 0.04) * veil;
  }
  // The moon, lit from the sun's side: its phase and the tilt of its edge come out right.
  let cm = dot(d, u.moon.xyz);
  let rm = 0.0085;
  var moonDisk = 0.0;
  if (cm > cos(rm * 1.5)) {
    let m = u.moon.xyz;
    let t1 = normalize(cross(m, vec3f(0.0, 1.0, 0.0)));
    let t2 = cross(t1, m);
    let q = vec2f(dot(d, t1), dot(d, t2)) / rm;
    let r2 = dot(q, q);
    moonDisk = smoothstep(1.0, 1.0 - pxAngle * 1.5 / rm, sqrt(r2));
    if (r2 < 1.0) {
      let nrm = q.x * t1 + q.y * t2 - sqrt(1.0 - r2) * m;
      let lit = max(dot(nrm, u.sun.xyz), 0.0);
      let maria = 0.72 + 0.28 * n2(q * 6.0 + 40.0) - 0.15 * smoothstep(0.55, 0.7, n2(q * 2.3 + 11.0));
      let light = lit * maria + 0.015;
      let moonMark = vec3f(1.0, 0.97, 0.9) * light * 0.9 / max(e, 1e-6) * moonDisk * open;
      mark += moonMark * mix(0.15, 1.0, u.moonCol.w);
    }
  }
  // Stars and the Milky Way, as night falls and where the sky is clear.
  let night = u.moonCol.w;
  if (night > 0.0 && open > 0.02) {
    let sky = night * open * (1.0 - moonDisk);
    mark += starField(d, pxAngle) / max(e, 1e-6) * sky;
    field += vec3f(0.55, 0.6, 0.75) * milkyWay(d) * 0.05 / max(e, 1e-6) * sky * (1.0 - u.moon.w * 0.6);
  }
  // Lightning: the bolt itself, when it strikes in view.
  if (u.wx2.x > 0.25) {
    mark += vec3f(0.85, 0.9, 1.0) * bolt(css) * u.wx2.x * 2.0 / max(e, 1e-6);
  }
  // The theme's night color, in the dark.
  field += u.tintNight.rgb * night * 0.6 / max(e, 1e-6);

  // Panels' shadows on the scene.
  field *= 1.0 - ui.r;

  // Rain and snow in front of everything, lit by the sky (and lightning).
  let lightRain = (z * 3.0 + vec3f(u.wx2.x * 0.4) / max(e, 1e-6)) ;
  if (!still) {
    if (u.wx.y > 0.0) {
      let r = u.wx.y;
      var streaks = rainLayer(css, 0.6, 9.0, r * 0.55, t) * 0.5 + rainLayer(css, 1.0, 13.0, r * 0.45, t) * 0.75;
      streaks += rainLayer(css, 1.7, 19.0, r * 0.32, t) * (1.0 - ui.g);
      field += lightRain * streaks * 0.5;
    }
    if (u.wx.z > 0.0) {
      let sn = u.wx.z;
      let flakes = snowLayer(css, 0.55, 0.8, sn * 0.7, t) * 0.55 + snowLayer(css, 1.0, 1.1, sn * 0.55, t) * 0.8 + snowLayer(css, 1.6, 1.5, sn * 0.35, t) * (1.0 - ui.g * 0.7);
      field += (z * 4.0 + u.sunCol.rgb * 0.05 * u.sun.w) * flakes;
    }
  }
  // A screen of dither against banding in the dark gradients.
  let dither = (hash12(fin.uv * u.res.xy + fract(t) * 37.0) - 0.5) / 255.0;
  let tone = keepWithin(field * e) + markTone(mark * e);
  return vec4f(encode(tone) + vec3f(dither), 1.0);
}

// ---- Water and snow on panels ----

struct EdgeOut { @builtin(position) pos: vec4f, @location(0) css: vec2f, @location(1) @interpolate(flat) id: u32, @location(2) @interpolate(flat) part: u32 }

@vertex fn vsEdge(@builtin(vertex_index) vi: u32, @builtin(instance_index) inst: u32) -> EdgeOut {
  let id = inst / 3u;
  let part = inst % 3u;
  let r = panels[id].r;
  let rad = panels[id].p.x;
  var lo: vec2f;
  var hi: vec2f;
  if (part == 0u) { lo = r.xy - vec2f(24.0, 52.0); hi = vec2f(r.x + r.z + 24.0, r.y + 2.0); }
  else if (part == 1u) { lo = vec2f(r.x - 9.0, r.y + rad * 0.3); hi = vec2f(r.x + 4.0, r.y + r.w + 190.0); }
  else { lo = vec2f(r.x + r.z - 4.0, r.y + rad * 0.3); hi = vec2f(r.x + r.z + 9.0, r.y + r.w + 190.0); }
  let corner = vec2f(f32((vi == 1u) || (vi == 2u) || (vi == 4u)), f32((vi == 2u) || (vi == 4u) || (vi == 5u)));
  let css = mix(lo, hi, corner);
  var o: EdgeOut;
  o.pos = vec4f(css.x / u.res.z * 2.0 - 1.0, 1.0 - css.y / u.res.w * 2.0, 0.0, 1.0);
  o.css = css;
  o.id = id;
  o.part = part;
  return o;
}

struct Drop { a: f32, q: vec2f, r: f32 }

// A water drop of radius r at c; q is the point on its face (-1..1, y up). Elongated drops
// stretch along y by k.
fn dropAt(p: vec2f, c: vec2f, r: f32, k: f32) -> Drop {
  var q = vec2f(p.x - c.x, c.y - p.y) / r;
  q.y /= k;
  let l = length(q);
  var o: Drop;
  o.q = q;
  o.r = r;
  o.a = smoothstep(1.0, 1.0 - 1.4 / max(r, 0.5), l);
  return o;
}

// A drop seen through: a lens that shows the world flipped, so its top holds the dark ground and
// its bottom the bright sky; dark at the rim where it bends light away, a sharp highlight toward
// the light and a bright caustic focused low on the far side. Returns premultiplied color.
fn drawDrop(p: vec2f, dr: Drop, e: f32) -> vec4f {
  let q = dr.q;
  let nz = sqrt(max(1.0 - dot(q, q), 0.0));
  let behind = sceneAt(p + vec2f(-q.x, q.y) * dr.r * 2.4).rgb * 0.9;
  let rim = pow(1.0 - nz, 1.6);
  let flip = mix(1.55, 0.4, smoothstep(-0.75, 0.65, q.y));
  var field = mix(behind * flip, behind * 0.12, rim * 0.85);
  let ld = normalize(vec2f(-u.shadow.x, u.shadow.y) * 0.08 + vec2f(-0.4, 0.6));
  let hl = smoothstep(0.3, 0.0, length(q - ld * 0.5));
  let caustic = smoothstep(0.5, 0.0, length((q + ld * 0.55) * vec2f(0.8, 1.4)));
  let sky = zen() * 6.0 + u.sunCol.rgb * 20.0 * u.sun.w * 0.012 * u.sunCol.w;
  var mark = sky * (hl * 2.4 + caustic * 0.35 + rim * 0.12) + u.sunCol.rgb * 20.0 * u.sun.w * 0.03 * u.sunCol.w * pow(hl, 3.0);
  field += behind * caustic * 0.6;
  let c = shade(field, mark, e);
  return vec4f(c * dr.a, dr.a);
}

fn over(dst: vec4f, src: vec4f) -> vec4f { return src + dst * (1.0 - src.a); }

@fragment fn fsEdge(fin: EdgeOut) -> @location(0) vec4f {
  let pr = panels[fin.id];
  let r = pr.r;
  let rad = pr.p.x;
  let seed = pr.p.y;
  let p = fin.css;
  let hs = r.zw * 0.5;
  let n = sdRoundBox(p - r.xy - hs, hs, rad); // outward from the panel
  if (n < -0.5) { discard; }
  let wet = u.cover.x;
  let snowD = u.cover.y;
  let still = u.time.w > 0.5;
  let t = select(u.time.x, 0.0, still);
  let e = exposure(zen());
  var acc = vec4f(0.0);
  let lx = p.x - r.x;

  if (fin.part == 0u) {
    // Sun glint along the top edge, sliding under the sun.
    if (u.sunCol.w > 0.0 && n < 2.0) {
      let g = exp(-pow((p.x - u.sunPx.x) / 110.0, 2.0)) * u.sunCol.w * smoothstep(2.0, 0.0, n);
      let c = shade(vec3f(0.0), u.sunCol.rgb * 20.0 * u.sun.w * 0.2 * g, e);
      acc = over(acc, vec4f(c * g, g * 0.85));
    }
    // A thin wet film along the edge.
    if (wet > 0.05 && n < 1.6 && snowD < 0.3) {
      let f = smoothstep(1.6, 0.2, n) * wet * 0.55 * smoothstep(0.0, rad + 2.0, lx) * smoothstep(0.0, rad + 2.0, r.z - lx);
      let c = shade(sceneAt(p - vec2f(0.0, 6.0)).rgb * 1.6 + zen() * 2.0, vec3f(0.0), e);
      acc = over(acc, vec4f(c * f, f));
    }
    // Beads, as water sits on a ledge: a few big flattened domes at uneven gaps, small droplets
    // scattered between them, each swelling as rain falls and now and then rolling off a corner.
    if (wet > 0.02 && snowD < 0.25) {
      for (var layer = 0; layer < 2; layer++) {
        let big = layer == 0;
        let cellW = select(8.0, 30.0, big);
        let k0 = floor(lx / cellW);
        for (var dk = -1; dk <= 1; dk++) {
          let k = k0 + f32(dk);
          let h = hash42(vec2f(k + select(311.0, 0.0, big), seed));
          let odds = select(0.12 + 0.35 * wet, 0.3 + 0.5 * wet, big);
          if (h.x > odds) { continue; }
          let period = select(5.0 + 9.0 * h.y, 9.0 + 16.0 * h.y, big);
          let ph = select(fract(t / period + h.z), 0.55 + 0.3 * h.z, still);
          let grow = smoothstep(0.0, 0.7, ph);
          let size = select(0.9 + 1.7 * h.w * h.w, 4.5 + 6.0 * h.w * h.w + 2.0 * wet, big);
          var rho = size * (0.5 + 0.5 * grow) * (0.75 + 0.25 * wet);
          var cx = (k + 0.5 + (fract(h.w * 13.7) - 0.5) * 0.8) * cellW;
          let toCorner = select(1.0, -1.0, cx < r.z * 0.5);
          var fade = 1.0;
          if (big && ph > 0.86) {
            let sl = (ph - 0.86) / 0.14;
            cx += toCorner * sl * sl * 140.0;
            fade = smoothstep(1.0, 0.6, sl);
          }
          if (cx < rad * 0.6 || cx > r.z - rad * 0.6) { continue; }
          // A sessile drop: wider than tall, its foot flat on the edge.
          let flat = select(0.9, 0.74 + 0.12 * h.z, big);
          let dr = dropAt(vec2f(lx, n), vec2f(cx, rho * flat * 0.2), rho, flat);
          var dd = dr;
          dd.q = vec2f(dr.q.x, -dr.q.y);
          if (dd.a > 0.0 && n >= -0.2) {
            acc = over(acc, drawDrop(p, dd, e) * fade);
          }
        }
      }
      // Splashes where drops land: a crown that flares out from the hit, then droplets thrown
      // up and out that arc back down.
      if (u.wx.y > 0.08 && !still) {
        let sw = 52.0;
        let sk0 = floor(lx / sw);
        let water = shade(sceneAt(p - vec2f(0.0, 10.0)).rgb * 1.2 + zen() * 3.0, zen() * 5.0, e);
        for (var dk = -2; dk <= 2; dk++) {
          let sk = sk0 + f32(dk);
          let h = hash42(vec2f(sk * 3.1, seed + 9.0));
          let period = mix(2.2, 0.45, u.wx.y) * (0.7 + 0.6 * h.x);
          let ph = fract(t / period + h.y);
          let tt = ph * period;
          if (tt > 0.65) { continue; }
          let cx = (sk + 0.2 + 0.6 * h.z) * sw;
          if (cx < rad || cx > r.z - rad) { continue; }
          let power = 0.75 + 0.45 * u.wx.y + 0.3 * h.w;
          // The crown: two walls of water flaring out from the hit for a sixth of a second,
          // thinning as they rise and spread.
          let pp = vec2f(lx, n);
          if (tt < 0.17 && n > -0.3) {
            let grow = sqrt(tt / 0.17);
            let foot = (1.5 + 5.0 * grow) * power;
            let reach = (3.0 + 15.0 * grow) * power;
            let hgt = (2.0 + 9.0 * grow) * power;
            for (var sd = -1; sd <= 1; sd += 2) {
              let s = f32(sd);
              let a0 = vec2f(cx + s * foot, 0.0);
              let ab = vec2f(cx + s * reach, hgt) - a0;
              let f = clamp(dot(pp - a0, ab) / dot(ab, ab), 0.0, 1.0);
              let w = mix(1.5, 0.55, f) * (0.8 + 0.3 * power);
              let a = smoothstep(w, w - 0.9, length(pp - a0 - ab * f)) * smoothstep(0.17, 0.08, tt) * 0.9;
              acc = over(acc, vec4f(water * a, a));
            }
          }
          // Spray: droplets thrown up and out from the crown's lip, streaked by their speed, that
          // arc back down.
          for (var j = 0; j < 6; j++) {
            let hj = hash42(vec2f(sk * 7.3 + f32(j), seed + 17.0));
            let side = select(-1.0, 1.0, hj.x > 0.5);
            let vx = side * (20.0 + 70.0 * hj.y) * power;
            let vy = min((90.0 + 110.0 * hj.z) * power, 230.0);
            let t0 = 0.03;
            if (tt < t0) { continue; }
            let st = tt - t0;
            let pos = vec2f(cx + side * 3.0 * power + vx * st, 3.0 * power + vy * st - 350.0 * st * st);
            if (pos.y < -0.5) { continue; }
            let vel = vec2f(vx, vy - 700.0 * st);
            let tail = vel * 0.014;
            let f = clamp(dot(pp - pos, -tail) / max(dot(tail, tail), 1e-4), 0.0, 1.0);
            let rr = (0.55 + 0.75 * hj.w) * (0.7 + 0.3 * power);
            let d = length(pp - pos + tail * f);
            let a = smoothstep(rr + 0.6, rr - 0.4, d) * mix(1.0, 0.35, f) * smoothstep(0.65, 0.4, tt);
            if (a > 0.0) { acc = over(acc, vec4f(water * 1.3 * a, a)); }
          }
        }
      }
    }
    // Snow piled along the top, sloping off at the corners, with glints.
    if (snowD > 0.01) {
      let taper = smoothstep(-2.0, rad + 8.0, lx) * smoothstep(-2.0, rad + 8.0, r.z - lx);
      let bumps = 0.7 + 0.3 * n2(vec2f(lx / 23.0 + seed, seed * 3.0)) + 0.15 * n2(vec2f(lx / 7.0, seed));
      let hgt = snowD * 14.0 * bumps * taper;
      if (n < hgt + 1.0 && hgt > 0.4) {
        let a = smoothstep(hgt + 0.8, hgt - 0.6, n) * smoothstep(-0.6, 0.2, n);
        let nn = clamp(n / max(hgt, 0.1), 0.0, 1.0);
        let lightOn = zen() * 7.0 + u.sunCol.rgb * 20.0 * u.sun.w * 0.012 + vec3f(u.wx2.x) * 0.02 / max(e, 1e-6);
        let field = lightOn * mix(vec3f(0.62, 0.7, 0.85), vec3f(1.0), nn) * (0.75 + 0.25 * nn);
        let gh = hash12(floor(vec2f(lx, n) / 1.5) + seed);
        let tw = select(0.5 + 0.5 * sin(t * 3.0 + gh * 50.0), 1.0, still);
        let sparkle = select(0.0, 1.0, gh > 0.985) * tw * (zen() * 25.0 + u.sunCol.rgb * 20.0 * u.sun.w * 0.05);
        let rimLine = smoothstep(1.2, 0.0, abs(n - hgt + 0.4)) * 0.6;
        let white = lightOn * (0.3 + 0.25 * nn);
        let c = shade(field, white + sparkle + lightOn * rimLine * 0.6, e);
        acc = over(acc, vec4f(c * a, a));
      }
    }
    return acc;
  }

  // The sides: drops that ran off the top slide down the edge in fits and starts, hang at the
  // bottom corner, and fall.
  if (wet < 0.12 || snowD > 0.4) { discard; }
  let left = fin.part == 1u;
  let sx = select(r.x + r.z, r.x, left);
  let outward = select(1.0, -1.0, left);
  let yTop = r.y + rad;
  let yBot = r.y + r.w - rad * 0.4;
  for (var k = 0; k < 2; k++) {
    let h = hash42(vec2f(f32(k) + select(5.0, 1.0, left), seed));
    if (h.x > wet * 1.1 - 0.05) { continue; }
    let period = mix(16.0, 6.0, u.wx.y) * (0.7 + 0.6 * h.y);
    let ph = select(fract(t / period + h.z), 0.3 + 0.4 * h.z, still);
    var rho = 2.8 + 1.6 * h.w;
    var c: vec2f;
    var k2 = 1.25;
    if (ph < 0.62) {
      // Stick and slip down the side.
      let s = ph / 0.62;
      let steps = 5.0;
      let f = (floor(s * steps) + smoothstep(0.55, 1.0, fract(s * steps))) / steps;
      c = vec2f(sx + outward * rho * 0.35, mix(yTop, yBot, f));
      // Its wet trail, fading upward.
      let tx = abs(p.x - (sx + outward * 0.7));
      if (p.y > yTop && p.y < c.y) {
        let a = smoothstep(1.1, 0.2, tx) * exp(-(c.y - p.y) / 60.0) * 0.35;
        let col = shade(sceneAt(p).rgb * 1.5 + zen() * 1.5, vec3f(0.0), e);
        acc = over(acc, vec4f(col * a, a));
      }
    } else if (ph < 0.8) {
      // Hanging at the corner, swelling.
      let s = (ph - 0.62) / 0.18;
      rho *= 1.0 + 0.45 * s;
      k2 = 1.25 + 0.35 * s;
      c = vec2f(sx + outward * rho * 0.1 - outward * rad * 0.15, r.y + r.w + rho * 0.6 * s);
    } else {
      // Falling.
      let tt = (ph - 0.8) * period;
      rho *= 1.3;
      let fall = 0.5 * 980.0 * tt * tt;
      k2 = 1.4 + min(fall / 60.0, 1.2);
      c = vec2f(sx - outward * rad * 0.15 + u.wx2.z * tt * 2.0, r.y + r.w + rho * 0.6 + fall);
      if (fall > 180.0) { continue; }
    }
    let dr = dropAt(p, c, rho, k2);
    if (dr.a > 0.0) { acc = over(acc, drawDrop(p, dr, e)); }
  }
  if (acc.a <= 0.0) { discard; }
  return acc;
}
`
