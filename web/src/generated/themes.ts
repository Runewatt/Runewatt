// Written by crates/runewatt-pkg/src/web_rules.rs from the server's own constants. Don't edit:
// change the constant in Rust and run `cargo test -p runewatt-pkg web_rules`.

// dashboard_theme.rs
export const PALETTE_KEYS = ['bg', 'surface', 'surface-2', 'surface-3', 'ink', 'ink-muted', 'line', 'accent', 'accent-ink', 'on', 'warn', 'danger', 'glow'] as const

// app_theme.rs
export const EXTRA_TOKEN_KEYS = ['selection', 'selection-ink', 'link', 'notice', 'notice-ink', 'focus', 'shadow', 'state-light', 'state-heat', 'state-cool', 'state-open', 'state-locked', 'state-alarm', 'state-motion'] as const
export const CONTROL_TOKEN_KEYS = ['control-on', 'control-on-ink', 'control-off', 'control-knob', 'control-edge', 'gauge-track', 'gauge-fill', 'gauge-needle', 'gauge-tick', 'scrollbar'] as const
export const CONTROL_FILLS = ['solid', 'tint'] as const
export const CAP_STYLES = ['round', 'square'] as const
export const MAX_CONTROL_EDGE = 3
export const FONT_CHOICES = ['bricolage', 'hyperlegible', 'system', 'serif', 'mono', 'rounded', 'comic', 'deco', 'slab', 'pixel', 'typewriter', 'condensed', 'geometric', 'oldstyle', 'wide', 'grotesk', 'script', 'humanist'] as const
export const BACKDROP_PATTERNS = ['mesh', 'stars', 'grid', 'dots', 'stripes', 'checker', 'sunset', 'grain', 'halftone', 'shapes', 'terrazzo', 'sunburst', 'waves', 'columns', 'cells', 'bands', 'skyscape'] as const
export const BORDER_STYLES = ['line', 'bevel', 'brutal', 'double', 'dashed', 'engraved', 'rule'] as const
export const CORNER_SHAPES = ['round', 'bevel', 'notch', 'scoop', 'squircle', 'leaf', 'chamfer', 'staggered'] as const
export const PILL_SHAPES = ['round', 'corners'] as const
export const DOT_SHAPES = ['round', 'square'] as const
export const SHADOW_STYLES = ['soft', 'hard', 'long', 'pressed', 'gloss'] as const
export const FOCUS_RINGS = ['solid', 'double', 'dashed', 'dotted'] as const
export const HEADING_CASES = ['normal', 'upper', 'small-caps'] as const
export const SELECTED_FILLS = ['ink', 'selection'] as const
export const LIT_STYLES = ['fill', 'tint'] as const
export const EDGE_COLORS = ['line', 'accent', 'glow', 'on', 'selection'] as const
export const MAX_EDGE_CYCLE = 4
export const GAUGE_STYLES = ['arc', 'ticks'] as const
export const METER_STYLES = ['arc', 'ticks', 'segments', 'bar'] as const
export const PICTURE_FRAMES = ['plain', 'hud'] as const
export const KEY_STYLES = ['separate', 'bank', 'rounded'] as const
export const SLIDER_STYLES = ['round', 'bar'] as const
export const CHART_STYLES = ['line', 'steps', 'bars'] as const
export const TILE_TAGS = ['none', 'code'] as const
export const ACTION_STYLES = ['chips', 'tiles'] as const
export const PHOTO_LAYOUTS = ['cover', 'top', 'hidden'] as const
export const PHOTO_FRAMES = ['flush', 'inset', 'arch'] as const
export const PHOTO_OVERLAYS = ['shade', 'tint'] as const
export const PHOTO_FALLBACKS = ['none', 'tint', 'texture'] as const
export const PHOTO_READINGS = ['line', 'badge'] as const
export const DEFAULT_PHOTO_SHADE = 0.62
export const MIN_PHOTO_SHADE = 0.55
export const TEXTURE_FITS = ['tile', 'cover'] as const
export const MAX_TEXTURE_VEIL = 0.95
export const NAV_MUTED = 0.74
export const NAV_SELECTION = 0.14
export const NAV_FRAMES = ['none', 'elbow'] as const
export const MAX_NAV_BLOCKS = 6

// pack_fonts.rs
export const FACE_SLOTS = ['display', 'body', 'numbers', 'mono'] as const

// theme_text.rs
export const MARK_TOKENS = ['accent', 'on', 'warn', 'danger', 'glow'] as const
export const MAX_BRAND_LEN = 24
export const MAX_SUBTITLE_LEN = 80
export const MAX_TITLE_MARK_LEN = 60
export const MIN_MARK_CONTRAST = 3
