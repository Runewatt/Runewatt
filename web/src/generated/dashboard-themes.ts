// Written by crates/runewatt-pkg/src/web_rules.rs from the server's own constants. Don't edit:
// change the constant in Rust and run `cargo test -p runewatt-pkg web_rules`.

// dashboard_theme.rs
export const PALETTE_KEYS = ['bg', 'surface', 'surface-2', 'surface-3', 'ink', 'ink-muted', 'line', 'accent', 'accent-ink', 'on', 'warn', 'danger', 'glow'] as const
export const PALETTE_EXTRA_KEYS = ['focus', 'shadow', 'state-light', 'state-heat', 'state-cool', 'state-open', 'state-locked', 'state-alarm', 'state-motion'] as const
export const STATE_KEYS = ['light', 'heat', 'cool', 'open', 'locked', 'alarm', 'motion'] as const
export const FONT_CHOICES = ['bricolage', 'hyperlegible', 'system', 'serif', 'mono'] as const
export const ICON_STYLES = ['outline', 'filled', 'duotone'] as const
export const MOTION = ['none', 'subtle', 'lively'] as const
export const DENSITY = ['compact', 'comfortable', 'spacious'] as const
export const IMAGE_FITS = ['cover', 'contain', 'tile'] as const
export const MAX_SHADOWS = 3
export const MAX_STOPS = 6
export const MIN_TYPE_SCALE = 0.875
export const MAX_TYPE_SCALE = 1.35
export const MIN_IMAGE_DIM = 0.35
export const MAX_THEME_BYTES = 32768
