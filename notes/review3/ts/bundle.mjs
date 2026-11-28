// ../../runewatt/web/src/dashboards/types.ts
var CARD_TYPES = ["tile", "toggle", "slider", "gauge", "chart", "list", "button-row", "value-text", "image"];

// ../../runewatt/web/src/dashboards/theme.ts
var PALETTE_KEYS = ["bg", "surface", "surface-2", "surface-3", "ink", "ink-muted", "line", "accent", "accent-ink", "on", "warn", "danger", "glow"];
var PALETTE_EXTRA_KEYS = ["focus", "shadow", "state-light", "state-heat", "state-cool", "state-open", "state-locked", "state-alarm", "state-motion"];
var STATE_KEYS = ["light", "heat", "cool", "open", "locked", "alarm", "motion"];
var FONT_CHOICES = ["bricolage", "hyperlegible", "system", "serif"];
var ICON_STYLES = ["outline", "filled", "duotone"];
var MOTION = ["none", "subtle", "lively"];
var DENSITY = ["compact", "comfortable", "spacious"];
var IMAGE_FITS = ["cover", "contain", "tile"];
var MAX_SHADOWS = 3;
var MAX_STOPS = 6;
var MIN_TYPE_SCALE = 0.875;
var MAX_TYPE_SCALE = 1.35;
var MIN_IMAGE_DIM = 0.35;
var MAX_THEME_BYTES = 32 * 1024;
var isObj = (v) => typeof v === "object" && v !== null && !Array.isArray(v);
function normalizeHex(s, alpha) {
  if (typeof s !== "string") return null;
  const t = s.trim();
  if (!t.startsWith("#")) return null;
  const h = t.slice(1).toLowerCase();
  if (!/^[0-9a-f]+$/.test(h)) return null;
  if (h.length === 3) return "#" + [...h].map((c) => c + c).join("");
  if (h.length === 6) return "#" + h;
  if (h.length === 8 && alpha) return "#" + h;
  return null;
}
function rgb(hex) {
  const n = parseInt(hex.slice(1, 7), 16);
  return [n >> 16 & 255, n >> 8 & 255, n & 255];
}
function lum([r, g, b]) {
  const ch = (v) => {
    const s = v / 255;
    return s <= 0.03928 ? s / 12.92 : ((s + 0.055) / 1.055) ** 2.4;
  };
  return 0.2126 * ch(r) + 0.7152 * ch(g) + 0.0722 * ch(b);
}
function contrast(a, b) {
  const la = lum(rgb(a));
  const lb = lum(rgb(b));
  return (Math.max(la, lb) + 0.05) / (Math.min(la, lb) + 0.05);
}
function validThemeId(s) {
  return typeof s === "string" && /^[a-z0-9][a-z0-9-]{1,40}$/.test(s);
}
function validAssetRef(s) {
  if (typeof s !== "string") return false;
  if (s.startsWith("asset:")) return /^asset:[0-9a-f]{64}$/.test(s);
  if (!s.startsWith("assets/")) return false;
  const rest = s.slice(7);
  return rest.length <= 120 && !rest.includes("..") && rest.split("/").every((seg) => seg.length > 0 && /^[A-Za-z0-9._-]+$/.test(seg)) && /\.(png|webp|jpe?g)$/i.test(rest);
}
var V = class {
  errors = [];
  err(path, msg) {
    if (this.errors.length < 64) this.errors.push(`${path}: ${msg}`);
  }
  only(path, o, allowed) {
    for (const k of Object.keys(o)) if (!allowed.includes(k)) this.err(path, `unknown key ${JSON.stringify(k.slice(0, 40))}`);
  }
  obj(path, v) {
    if (isObj(v)) return v;
    this.err(path, "must be an object");
    return null;
  }
  num(path, v, min, max) {
    if (typeof v === "number" && Number.isFinite(v) && v >= min && v <= max) return v;
    this.err(path, `must be a number from ${min} to ${max}`);
    return null;
  }
  int(path, v, min, max) {
    if (typeof v === "number" && Number.isInteger(v) && v >= min && v <= max) return v;
    this.err(path, `must be a whole number from ${min} to ${max}`);
    return null;
  }
  bool(path, v) {
    if (typeof v === "boolean") return v;
    this.err(path, "must be true or false");
    return null;
  }
  choice(path, v, options) {
    if (typeof v === "string" && options.includes(v)) return v;
    this.err(path, `must be one of ${options.join(", ")}`);
    return null;
  }
  text(path, v, min, max) {
    if (typeof v === "string" && [...v.trim()].length >= min && [...v].length <= max && !/[\u0000-\u001f\u007f-\u009f]/.test(v)) return v.trim();
    this.err(path, `must be text of ${min} to ${max} characters, without control characters`);
    return null;
  }
  color(path, v, alpha) {
    const c = normalizeHex(v, alpha);
    if (c) return c;
    this.err(path, alpha ? "must be a hex colour like #1a2b3c or #1a2b3c80" : "must be a hex colour like #1a2b3c (no alpha)");
    return null;
  }
};
function shadows(v, path, val) {
  if (!Array.isArray(val)) {
    v.err(path, "must be a list of shadows");
    return null;
  }
  if (val.length > MAX_SHADOWS) {
    v.err(path, `at most ${MAX_SHADOWS} shadows`);
    return null;
  }
  const out = [];
  val.forEach((s, i) => {
    const p = `${path}[${i}]`;
    const o = v.obj(p, s);
    if (!o) return;
    v.only(p, o, ["x", "y", "blur", "spread", "color", "inset"]);
    const m = {};
    for (const [k, lo, hi] of [["x", -32, 32], ["y", -32, 32], ["blur", 0, 64], ["spread", -16, 16]]) {
      const n = o[k] === void 0 ? 0 : v.int(`${p}.${k}`, o[k], lo, hi);
      if (n !== null) m[k] = n;
    }
    if (o.color === void 0) v.err(p, "color is required");
    else {
      const c = v.color(`${p}.color`, o.color, true);
      if (c) m.color = c;
    }
    if (o.inset !== void 0) {
      const b = v.bool(`${p}.inset`, o.inset);
      if (b !== null) m.inset = b;
    }
    out.push(m);
  });
  return out;
}
function cardStyle(v, path, val) {
  const o = v.obj(path, val);
  if (!o) return null;
  v.only(path, o, ["surface", "ink", "ink_muted", "border", "border_width", "radius", "shadow", "blur"]);
  const m = {};
  for (const k of ["surface", "ink", "ink_muted"]) {
    if (o[k] !== void 0) {
      const c = v.color(`${path}.${k}`, o[k], false);
      if (c) m[k] = c;
    }
  }
  if (o.border !== void 0) {
    const c = v.color(`${path}.border`, o.border, true);
    if (c) m.border = c;
  }
  if (o.border_width !== void 0) {
    const n = v.int(`${path}.border_width`, o.border_width, 0, 4);
    if (n !== null) m.border_width = n;
  }
  if (o.radius !== void 0) {
    const n = v.int(`${path}.radius`, o.radius, 0, 40);
    if (n !== null) m.radius = n;
  }
  if (o.blur !== void 0) {
    const n = v.int(`${path}.blur`, o.blur, 0, 24);
    if (n !== null) m.blur = n;
  }
  if (o.shadow !== void 0) {
    const s = shadows(v, `${path}.shadow`, o.shadow);
    if (s) m.shadow = s;
  }
  return m;
}
function background(v, path, val, allowImage) {
  const o = v.obj(path, val);
  if (!o) return null;
  const kind = typeof o.kind === "string" ? o.kind : "";
  if (kind === "solid") {
    v.only(path, o, ["kind", "color"]);
    const c = v.color(`${path}.color`, o.color, false);
    return c ? { kind: "solid", color: c } : null;
  }
  if (kind === "gradient") {
    v.only(path, o, ["kind", "angle", "stops"]);
    const angle = o.angle === void 0 ? 180 : v.int(`${path}.angle`, o.angle, 0, 360);
    if (angle === null) return null;
    if (!Array.isArray(o.stops)) {
      v.err(path, "stops must be a list");
      return null;
    }
    if (o.stops.length < 2 || o.stops.length > MAX_STOPS) {
      v.err(`${path}.stops`, `needs 2 to ${MAX_STOPS} stops`);
      return null;
    }
    const stops = [];
    let last = -1;
    for (const [i, s] of o.stops.entries()) {
      const p = `${path}.stops[${i}]`;
      const so = v.obj(p, s);
      if (!so) return null;
      v.only(p, so, ["color", "at"]);
      const c = v.color(`${p}.color`, so.color, false);
      const at = v.int(`${p}.at`, so.at, 0, 100);
      if (c && at !== null) {
        if (at < last) v.err(p, "stops must be in ascending order of `at`");
        last = at;
        stops.push({ color: c, at });
      }
    }
    return { kind: "gradient", angle, stops };
  }
  if (kind === "image" && allowImage) {
    v.only(path, o, ["kind", "asset", "fit", "dim"]);
    if (!validAssetRef(o.asset)) {
      v.err(`${path}.asset`, "must be a PNG, WebP or JPEG inside the pack (assets/\u2026) or an installed asset id; URLs are never allowed");
      return null;
    }
    const fit = o.fit === void 0 ? "cover" : v.choice(`${path}.fit`, o.fit, IMAGE_FITS);
    const dim = o.dim === void 0 ? 0.5 : v.num(`${path}.dim`, o.dim, MIN_IMAGE_DIM, 0.9);
    if (fit === null || dim === null) return null;
    return { kind: "image", asset: o.asset, fit, dim };
  }
  if (kind === "image") {
    v.err(path, "image backgrounds are only allowed at the theme level");
    return null;
  }
  v.err(path, allowImage ? "kind must be solid, gradient or image" : "kind must be solid or gradient");
  return null;
}
function floors(v, palette, cards, bg) {
  const { ink, bg: bgc, surface } = palette;
  if (!ink || !bgc || !surface) return;
  const muted = palette["ink-muted"] ?? ink;
  const need = (label, fg, b, min) => {
    const r = contrast(fg, b);
    if (r + 1e-9 < min) v.err(label, `contrast ${r.toFixed(2)}:1 is below the ${min}:1 floor`);
  };
  need("palette.ink on palette.bg", ink, bgc, 4.5);
  need("palette.ink on palette.surface", ink, surface, 4.5);
  need("palette.ink-muted on palette.surface", muted, surface, 3);
  if (palette.accent && palette["accent-ink"]) need("palette.accent-ink on palette.accent", palette["accent-ink"], palette.accent, 4.5);
  for (const [ty, s] of Object.entries(cards)) {
    if (!s) continue;
    need(`cards.${ty} ink on surface`, s.ink ?? ink, s.surface ?? surface, 4.5);
    need(`cards.${ty} muted ink on surface`, s.ink_muted ?? muted, s.surface ?? surface, 3);
  }
  if (bg?.kind === "solid") need("background.color behind palette.ink", ink, bg.color, 4.5);
  if (bg?.kind === "gradient") bg.stops.forEach((s, i) => need(`background.stops[${i}] behind palette.ink`, ink, s.color, 4.5));
}
function validateDashboardTheme(input, packFiles = null) {
  const v = new V();
  let size = Infinity;
  try {
    size = new TextEncoder().encode(JSON.stringify(input)).length;
  } catch {
  }
  if (size > MAX_THEME_BYTES) return { ok: false, errors: [`theme: larger than ${MAX_THEME_BYTES} bytes`] };
  const o = v.obj("theme", input);
  if (!o) return { ok: false, errors: v.errors };
  v.only("theme", o, ["format", "id", "name", "description", "scheme", "palette", "radius", "type", "spacing", "effects", "cards", "states", "background", "icons", "motion"]);
  const out = {};
  if (o.format === 1) out.format = 1;
  else v.err("format", "must be 1");
  if (validThemeId(o.id)) out.id = o.id;
  else v.err("id", "must be 2\u201341 lowercase letters, numbers or dashes");
  const name = v.text("name", o.name, 1, 48);
  if (name !== null) out.name = name;
  if (o.description !== void 0) {
    const d = v.text("description", o.description, 0, 120);
    if (d !== null) out.description = d;
  }
  const scheme = v.choice("scheme", o.scheme, ["light", "dark"]);
  if (scheme) out.scheme = scheme;
  const palette = {};
  if (o.palette === void 0) v.err("palette", "is required");
  else {
    const po = v.obj("palette", o.palette);
    if (po) {
      v.only("palette", po, [...PALETTE_KEYS, ...PALETTE_EXTRA_KEYS]);
      for (const k of PALETTE_KEYS) {
        if (po[k] === void 0) v.err(`palette.${k}`, "is required");
        else {
          const c = v.color(`palette.${k}`, po[k], false);
          if (c) palette[k] = c;
        }
      }
      for (const k of PALETTE_EXTRA_KEYS) {
        if (po[k] !== void 0) {
          const c = v.color(`palette.${k}`, po[k], false);
          if (c) palette[k] = c;
        }
      }
    }
  }
  if (o.radius !== void 0) {
    const ro = v.obj("radius", o.radius);
    if (ro) {
      v.only("radius", ro, ["s", "m", "l"]);
      const m = {};
      for (const k of ["s", "m", "l"]) {
        if (ro[k] !== void 0) {
          const n = v.int(`radius.${k}`, ro[k], 0, 48);
          if (n !== null) m[k] = n;
        }
      }
      out.radius = m;
    }
  }
  if (o.type !== void 0) {
    const to = v.obj("type", o.type);
    if (to) {
      v.only("type", to, ["display", "body", "scale", "display_weight", "body_weight", "tracking", "title_case"]);
      const m = {};
      for (const k of ["display", "body"]) {
        if (to[k] !== void 0) {
          const f = v.choice(`type.${k}`, to[k], FONT_CHOICES);
          if (f) m[k] = f;
        }
      }
      if (to.scale !== void 0) {
        const s = v.num("type.scale", to.scale, MIN_TYPE_SCALE, MAX_TYPE_SCALE);
        if (s !== null) m.scale = s;
      }
      if (to.display_weight !== void 0) {
        const w = v.int("type.display_weight", to.display_weight, 300, 900);
        if (w !== null) m.display_weight = w;
      }
      if (to.body_weight !== void 0) {
        const w = v.int("type.body_weight", to.body_weight, 300, 700);
        if (w !== null) m.body_weight = w;
      }
      if (to.tracking !== void 0) {
        const t = v.num("type.tracking", to.tracking, -0.05, 0.1);
        if (t !== null) m.tracking = t;
      }
      if (to.title_case !== void 0) {
        const c = v.choice("type.title_case", to.title_case, ["none", "upper"]);
        if (c) m.title_case = c;
      }
      out.type = m;
    }
  }
  if (o.spacing !== void 0) {
    const so = v.obj("spacing", o.spacing);
    if (so) {
      v.only("spacing", so, ["density", "gap", "padding"]);
      const m = {};
      if (so.density !== void 0) {
        const d = v.choice("spacing.density", so.density, DENSITY);
        if (d) m.density = d;
      }
      if (so.gap !== void 0) {
        const g = v.int("spacing.gap", so.gap, 4, 32);
        if (g !== null) m.gap = g;
      }
      if (so.padding !== void 0) {
        const p = v.int("spacing.padding", so.padding, 8, 32);
        if (p !== null) m.padding = p;
      }
      out.spacing = m;
    }
  }
  if (o.effects !== void 0) {
    const eo = v.obj("effects", o.effects);
    if (eo) {
      v.only("effects", eo, ["glow", "outline", "elevation"]);
      const m = {};
      if (eo.glow !== void 0) {
        const g = v.num("effects.glow", eo.glow, 0, 2);
        if (g !== null) m.glow = g;
      }
      if (eo.outline !== void 0) {
        const b = v.bool("effects.outline", eo.outline);
        if (b !== null) m.outline = b;
      }
      if (eo.elevation !== void 0) {
        const l = v.int("effects.elevation", eo.elevation, 0, 2);
        if (l !== null) m.elevation = l;
      }
      out.effects = m;
    }
  }
  const cards = {};
  if (o.cards !== void 0) {
    const co = v.obj("cards", o.cards);
    if (co) {
      const allowed = ["default", ...CARD_TYPES];
      v.only("cards", co, allowed);
      for (const [k, s] of Object.entries(co)) {
        if (!allowed.includes(k)) continue;
        const m = cardStyle(v, `cards.${k}`, s);
        if (m) cards[k] = m;
      }
    }
  }
  if (o.states !== void 0) {
    const so = v.obj("states", o.states);
    if (so) {
      v.only("states", so, STATE_KEYS);
      const m = {};
      for (const k of STATE_KEYS) {
        if (so[k] !== void 0) {
          const c = v.color(`states.${k}`, so[k], false);
          if (c) m[k] = c;
        }
      }
      out.states = m;
    }
  }
  let bg = null;
  if (o.background !== void 0) {
    bg = background(v, "background", o.background, true);
    if (bg?.kind === "image") {
      if (packFiles && bg.asset.startsWith("assets/") && !packFiles.includes(bg.asset)) v.err("background.asset", `${bg.asset} is not in the theme pack`);
      if (!packFiles && bg.asset.startsWith("assets/")) v.err("background.asset", "user themes may only use images from installed theme packs (asset:<id>)");
    }
  }
  if (o.icons !== void 0) {
    const i = v.choice("icons", o.icons, ICON_STYLES);
    if (i) out.icons = i;
  }
  if (o.motion !== void 0) {
    const m = v.choice("motion", o.motion, MOTION);
    if (m) out.motion = m;
  }
  if (!v.errors.length) floors(v, palette, cards, bg);
  if (v.errors.length) return { ok: false, errors: v.errors };
  out.palette = palette;
  if (Object.keys(cards).length) out.cards = cards;
  if (bg) out.background = bg;
  return { ok: true, value: out };
}
function validateOverride(input, path = "theme_overrides") {
  const v = new V();
  const o = v.obj(path, input);
  if (!o) return { ok: false, errors: v.errors };
  v.only(path, o, ["palette", "card", "background", "scale"]);
  const out = {};
  if (o.palette !== void 0) {
    const po = v.obj(`${path}.palette`, o.palette);
    if (po) {
      const allowed = [...PALETTE_KEYS, ...PALETTE_EXTRA_KEYS];
      v.only(`${path}.palette`, po, allowed);
      const m = {};
      for (const [k, c] of Object.entries(po)) {
        if (!allowed.includes(k)) continue;
        const n = v.color(`${path}.palette.${k}`, c, false);
        if (n) m[k] = n;
      }
      if (m.ink && m.surface && contrast(m.ink, m.surface) < 4.5) v.err(`${path}.palette`, "ink on surface is below the 4.5:1 floor");
      out.palette = m;
    }
  }
  if (o.card !== void 0) {
    const m = cardStyle(v, `${path}.card`, o.card);
    if (m) {
      if (m.ink && m.surface && contrast(m.ink, m.surface) < 4.5) v.err(`${path}.card`, "ink on surface is below the 4.5:1 floor");
      out.card = m;
    }
  }
  if (o.background !== void 0) {
    const b = background(v, `${path}.background`, o.background, false);
    if (b && b.kind !== "image") out.background = b;
  }
  if (o.scale !== void 0) {
    const s = v.num(`${path}.scale`, o.scale, MIN_TYPE_SCALE, MAX_TYPE_SCALE);
    if (s !== null) out.scale = s;
  }
  return v.errors.length ? { ok: false, errors: v.errors } : { ok: true, value: out };
}

// ../../runewatt/web/src/utils/entity.ts
var domainOf = (entityId) => entityId.slice(0, entityId.indexOf("."));

// ../../runewatt/web/src/dashboards/model.ts
var MAX_SECTIONS = 20;
var MAX_CARDS_PER_SECTION = 60;
var MAX_CARDS = 300;
var MAX_ACTIONS = 8;
var MAX_CARD_ENTITIES = 24;
var MAX_TEMPLATE_LEN = 500;
var MAX_TEMPLATE_PLACEHOLDERS = 20;
var MAX_DASHBOARD_BYTES = 256 * 1024;
var SENSITIVE_SERVICES = /* @__PURE__ */ new Set([
  "lock.unlock",
  "lock.open",
  "alarm_control_panel.alarm_disarm",
  "alarm_control_panel.alarm_arm_away",
  "alarm_control_panel.alarm_arm_home",
  "alarm_control_panel.alarm_arm_night",
  "alarm_control_panel.alarm_arm_vacation",
  "alarm_control_panel.alarm_arm_custom_bypass",
  "alarm_control_panel.alarm_trigger",
  "cover.open_cover",
  "cover.toggle",
  "valve.open_valve",
  "valve.toggle",
  "siren.turn_on",
  "siren.toggle"
]);
var TOGGLE_DOMAINS = ["light", "switch", "fan", "input_boolean", "humidifier"];
var IMAGE_DOMAINS = ["camera", "media_player", "image", "person"];
var GAUGE_DOMAINS = ["sensor", "number", "input_number"];
var isSensitiveService = (s) => SENSITIVE_SERVICES.has(s);
function validEntityId(s) {
  return typeof s === "string" && s.length <= 255 && /^(?!_)[a-z0-9_]{1,64}(?<!_)\.(?!_)[a-z0-9_]{1,190}(?<!_)$/.test(s);
}
var validService = (s) => typeof s === "string" && /^[a-z0-9_]{1,64}\.[a-z0-9_]{1,64}$/.test(s);
var slug = (s, max) => typeof s === "string" && s.length >= 1 && s.length <= max && /^[a-z0-9][a-z0-9_-]*$/.test(s);
function validThemeRef(s) {
  if (typeof s !== "string") return false;
  if (s.startsWith("user:")) return /^user:[a-z0-9][a-z0-9-]{1,40}$/.test(s);
  const m = /^pack:([a-z0-9._-]{3,128})\/([a-z0-9][a-z0-9-]{1,40})$/.exec(s);
  return !!m && m[1].split(".").length >= 2;
}
function parseSource(s) {
  const call = (name) => {
    const m = new RegExp(`^${name}\\((.*)\\)$`).exec(s);
    return m ? m[1].trim() : null;
  };
  const st = call("state");
  if (st !== null) {
    if (validEntityId(st)) return { kind: "state", entity: st };
    throw new Error(`state(): bad entity id ${JSON.stringify(String(st).slice(0, 60))}`);
  }
  const nm = call("name");
  if (nm !== null) {
    if (validEntityId(nm)) return { kind: "name", entity: nm };
    throw new Error(`name(): bad entity id ${JSON.stringify(String(nm).slice(0, 60))}`);
  }
  const at = call("attr");
  if (at !== null) {
    const i = at.indexOf(",");
    if (i < 0) throw new Error("attr() needs (entity_id, attribute)");
    const e = at.slice(0, i).trim();
    const a = at.slice(i + 1).trim();
    if (validEntityId(e) && /^[a-z0-9_]{1,64}$/.test(a)) return { kind: "attr", entity: e, attr: a };
    throw new Error("attr(): bad entity id or attribute name");
  }
  throw new Error(`unknown source ${JSON.stringify(s.slice(0, 40))} (use state(), attr() or name())`);
}
function parseTemplate(t) {
  if ([...t].length > MAX_TEMPLATE_LEN) throw new Error(`longer than ${MAX_TEMPLATE_LEN} characters`);
  if (/[\u0000-\u0009\u000b-\u001f\u007f-\u009f]/.test(t)) throw new Error("control characters are not allowed");
  if (["{%", "%}", "{#", "#}"].some((m) => t.includes(m))) throw new Error("only {{ \u2026 }} placeholders are supported (no {% %} statements or {# #} comments)");
  const parts = [];
  let rest = t;
  let count = 0;
  for (; ; ) {
    const start = rest.indexOf("{{");
    if (start < 0) break;
    if (rest.slice(0, start).includes("}}")) throw new Error("unbalanced }}");
    if (start > 0) parts.push({ text: rest.slice(0, start) });
    const after = rest.slice(start + 2);
    const end = after.indexOf("}}");
    if (end < 0) throw new Error("unclosed {{");
    const inner = after.slice(0, end).trim();
    if (inner.includes("{{")) throw new Error("nested {{");
    if (++count > MAX_TEMPLATE_PLACEHOLDERS) throw new Error(`at most ${MAX_TEMPLATE_PLACEHOLDERS} placeholders`);
    const [src, ...filters] = inner.split("|").map((x) => x.trim());
    const source = parseSource(src ?? "");
    for (const f of filters) {
      if (["upper", "lower", "title"].includes(f)) continue;
      if (/^round\(\s*[0-4]\s*\)$/.test(f)) continue;
      throw new Error(`unknown filter ${JSON.stringify(f.slice(0, 30))} (use round(0-4), upper, lower or title)`);
    }
    parts.push({ ph: { source, filters } });
    rest = after.slice(end + 2);
  }
  if (rest.includes("}}")) throw new Error("unbalanced }}");
  if (rest) parts.push({ text: rest });
  return parts;
}
var V2 = class {
  errors = [];
  err(path, msg) {
    if (this.errors.length < 64) this.errors.push(`${path}: ${msg}`);
  }
};
function checkAction(v, path, a) {
  if (typeof a !== "object" || !a || Array.isArray(a)) return v.err(path, "must be an object");
  const o = a;
  for (const k of Object.keys(o)) if (!["label", "icon", "service", "target", "data", "confirm"].includes(k)) v.err(path, `unknown key ${JSON.stringify(k)}`);
  if (typeof o.label !== "string" || !o.label.trim() || o.label.length > 40) v.err(`${path}.label`, "must be text of 1 to 40 characters");
  if (!validService(o.service)) v.err(`${path}.service`, "must be domain.service, e.g. light.turn_on");
  const t = o.target;
  const ids = t && Array.isArray(t.entity_id) ? t.entity_id : t?.entity_id !== void 0 ? [t.entity_id] : [];
  if (!t || !ids.length || ids.length > MAX_CARD_ENTITIES) v.err(`${path}.target`, `needs 1 to ${MAX_CARD_ENTITIES} entity ids (no 'all', areas or devices)`);
  ids.forEach((id, i) => validEntityId(id) || v.err(`${path}.target.entity_id[${i}]`, "must be an entity id like light.kitchen"));
  if (o.data !== void 0) {
    if (typeof o.data !== "object" || !o.data || Array.isArray(o.data)) v.err(`${path}.data`, "must be an object");
    else for (const [k, x] of Object.entries(o.data)) {
      const ok = typeof x === "string" ? x.length <= 200 : typeof x === "number" ? Number.isFinite(x) : typeof x === "boolean" || Array.isArray(x) && x.length <= 4 && x.every((n) => typeof n === "number");
      if (!/^[a-z0-9_]{1,64}$/.test(k) || !ok) v.err(`${path}.data.${k}`, "must be text, a number, true/false or up to 4 numbers");
    }
  }
  if (typeof o.service === "string" && isSensitiveService(o.service) && o.confirm !== true) v.err(`${path}.confirm`, `${o.service} is a sensitive action and must set confirm: true`);
}
function checkCard(v, path, c, ids) {
  if (typeof c !== "object" || !c || Array.isArray(c)) return v.err(path, "must be an object");
  const o = c;
  for (const k of Object.keys(o)) if (!["id", "type", "w", "h", "title", "entity", "entities", "options", "actions", "theme_overrides"].includes(k)) v.err(path, `unknown key ${JSON.stringify(k)}`);
  if (!slug(o.id, 40)) v.err(`${path}.id`, "must be 1\u201340 lowercase letters, numbers, - or _");
  else if (ids.has(o.id)) v.err(`${path}.id`, "duplicate card id");
  else ids.add(o.id);
  if (!CARD_TYPES.includes(o.type)) return v.err(`${path}.type`, `must be one of ${CARD_TYPES.join(", ")}`);
  if (o.w !== void 0 && !(Number.isInteger(o.w) && o.w >= 1 && o.w <= 12)) v.err(`${path}.w`, "must be a whole number from 1 to 12");
  if (o.h !== void 0 && !(Number.isInteger(o.h) && o.h >= 1 && o.h <= 6)) v.err(`${path}.h`, "must be a whole number from 1 to 6");
  if (o.title !== void 0 && (typeof o.title !== "string" || o.title.length > 60)) v.err(`${path}.title`, "must be text of 0 to 60 characters");
  const needsEntity = ["tile", "toggle", "slider", "gauge", "image"].includes(o.type);
  if (o.entity === void 0) {
    if (needsEntity) v.err(`${path}.entity`, "is required");
  } else if (!validEntityId(o.entity)) v.err(`${path}.entity`, "must be an entity id like light.kitchen");
  else {
    const d = domainOf(o.entity);
    if (o.type === "toggle" && !TOGGLE_DOMAINS.includes(d) || o.type === "image" && !IMAGE_DOMAINS.includes(d) || o.type === "gauge" && !GAUGE_DOMAINS.includes(d))
      v.err(`${path}.entity`, `a ${o.type} card can't show a ${d} entity`);
  }
  const ents = o.entities ?? [];
  if (o.entities !== void 0 && (!Array.isArray(o.entities) || o.entities.length > MAX_CARD_ENTITIES)) v.err(`${path}.entities`, `must be a list of at most ${MAX_CARD_ENTITIES} entity ids`);
  else ents.forEach((e, i) => validEntityId(e) || v.err(`${path}.entities[${i}]`, "must be an entity id like light.kitchen"));
  if ((o.type === "chart" || o.type === "list") && !ents.length) v.err(`${path}.entities`, `a ${o.type} card needs at least one entity`);
  if (o.type === "chart" && ents.length > 6) v.err(`${path}.entities`, "a chart shows at most 6 entities");
  if (o.type === "value-text") {
    if (typeof o.options?.template !== "string") v.err(`${path}.options.template`, "is required");
    else {
      try {
        parseTemplate(o.options.template);
      } catch (e) {
        v.err(`${path}.options.template`, e.message);
      }
    }
  }
  const acts = o.actions ?? [];
  if (o.actions !== void 0 && (!Array.isArray(o.actions) || o.actions.length > MAX_ACTIONS)) v.err(`${path}.actions`, `must be a list of at most ${MAX_ACTIONS} actions`);
  else acts.forEach((a, i) => checkAction(v, `${path}.actions[${i}]`, a));
  if (o.type === "button-row" && !acts.length) v.err(`${path}.actions`, "a button-row card needs at least one action");
  if (o.theme_overrides !== void 0) {
    const r = validateOverride(o.theme_overrides, `${path}.theme_overrides`);
    if (!r.ok) v.errors.push(...r.errors);
  }
}
function validateDashboard(d) {
  const v = new V2();
  let size = Infinity;
  try {
    size = new TextEncoder().encode(JSON.stringify(d)).length;
  } catch {
  }
  if (size > MAX_DASHBOARD_BYTES) return { ok: false, errors: [`dashboard: larger than ${MAX_DASHBOARD_BYTES} bytes`] };
  if (typeof d !== "object" || !d || Array.isArray(d)) return { ok: false, errors: ["dashboard: must be an object"] };
  const o = d;
  for (const k of Object.keys(o)) if (!["format", "id", "title", "icon", "theme", "theme_overrides", "sections", "generated"].includes(k)) v.err("dashboard", `unknown key ${JSON.stringify(k)}`);
  if (o.format !== 1) v.err("format", "must be 1");
  if (!slug(o.id, 40)) v.err("id", "must be 1\u201340 lowercase letters, numbers, - or _");
  if (typeof o.title !== "string" || !o.title.trim() || o.title.length > 60) v.err("title", "must be text of 1 to 60 characters");
  if (o.theme !== void 0 && o.theme !== null && !validThemeRef(o.theme)) v.err("theme", "must be pack:<package id>/<theme id>, user:<theme id> or null");
  if (o.theme_overrides !== void 0) {
    const r = validateOverride(o.theme_overrides);
    if (!r.ok) v.errors.push(...r.errors);
  }
  if (!Array.isArray(o.sections) || o.sections.length > MAX_SECTIONS) v.err("sections", `must be a list of at most ${MAX_SECTIONS} sections`);
  else {
    const secIds = /* @__PURE__ */ new Set();
    const cardIds = /* @__PURE__ */ new Set();
    let total = 0;
    o.sections.forEach((s, i) => {
      const p = `sections[${i}]`;
      if (!slug(s.id, 40)) v.err(`${p}.id`, "must be 1\u201340 lowercase letters, numbers, - or _");
      else if (secIds.has(s.id)) v.err(`${p}.id`, "duplicate section id");
      else secIds.add(s.id);
      if (s.columns !== void 0 && !(Number.isInteger(s.columns) && s.columns >= 2 && s.columns <= 12)) v.err(`${p}.columns`, "must be a whole number from 2 to 12");
      if (s.theme_overrides !== void 0) {
        const r = validateOverride(s.theme_overrides, `${p}.theme_overrides`);
        if (!r.ok) v.errors.push(...r.errors);
      }
      if (!Array.isArray(s.cards) || s.cards.length > MAX_CARDS_PER_SECTION) return v.err(`${p}.cards`, `must be a list of at most ${MAX_CARDS_PER_SECTION} cards`);
      total += s.cards.length;
      s.cards.forEach((c, ci) => checkCard(v, `${p}.cards[${ci}]`, c, cardIds));
    });
    if (total > MAX_CARDS) v.err("sections", `at most ${MAX_CARDS} cards in a dashboard`);
  }
  return v.errors.length ? { ok: false, errors: v.errors } : { ok: true, value: o };
}
export {
  normalizeHex,
  validateDashboard,
  validateDashboardTheme
};
