import type { Theme } from './schema'

// Five light and five dark themes. Every pair the UI draws text or controls on is checked for
// WCAG AA contrast in schema.test.ts (`auditTheme`).
export const BUILTIN_THEMES: Theme[] = [
  {
    "id": "porcelain",
    "name": "Porcelain",
    "scheme": "light",
    "description": "Cool white and cobalt. Crisp, quiet, easy on a sunny day.",
    "tokens": {
      "bg": "#E9ECF2",
      "surface": "#FFFFFF",
      "surface-2": "#F1F3F8",
      "surface-3": "#DCE1EB",
      "ink": "#162036",
      "ink-muted": "#4E5873",
      "line": "#D2D8E4",
      "accent": "#2747D6",
      "accent-ink": "#FFFFFF",
      "on": "#2747D6",
      "warn": "#A35F00",
      "danger": "#C4314B",
      "glow": "#FFAE3D",
      "focus": "#2747D6",
      "shadow": "#1B2440",
      "state-light": "#F5A524",
      "state-heat": "#C2410C",
      "state-cool": "#1D6FD8",
      "state-open": "#A35F00",
      "state-locked": "#1F7A4D",
      "state-alarm": "#C4314B",
      "state-motion": "#7C3AED"
    },
    "radius": {
      "s": 8,
      "m": 16,
      "l": 26
    },
    "font": {
      "display": "bricolage",
      "body": "hyperlegible"
    },
    "effects": {
      "glow": 0.8,
      "elevation": 1
    }
  },
  {
    "id": "risograph",
    "name": "Risograph",
    "scheme": "light",
    "description": "Pink paper and blue ink, with printed outlines.",
    "tokens": {
      "bg": "#F6C6D2",
      "surface": "#FBE2E8",
      "surface-2": "#F8D3DD",
      "surface-3": "#EEA9BA",
      "ink": "#1D2A8F",
      "ink-muted": "#323C92",
      "line": "#1D2A8F",
      "accent": "#1D2A8F",
      "accent-ink": "#FBE2E8",
      "on": "#D2400F",
      "warn": "#9A3D00",
      "danger": "#B00D28",
      "glow": "#FF7A2E",
      "focus": "#1D2A8F",
      "shadow": "#1D2A8F",
      "state-light": "#FF7A2E",
      "state-heat": "#C2380C",
      "state-cool": "#1D2A8F",
      "state-open": "#9A3D00",
      "state-locked": "#1D2A8F",
      "state-alarm": "#B00D28",
      "state-motion": "#6A1FA3"
    },
    "radius": {
      "s": 3,
      "m": 6,
      "l": 12
    },
    "font": {
      "display": "bricolage",
      "body": "hyperlegible"
    },
    "effects": {
      "glow": 0.6,
      "outline": true,
      "elevation": 0
    }
  },
  {
    "id": "meadow",
    "name": "Meadow",
    "scheme": "light",
    "description": "Sage paper, forest green and marigold bulbs.",
    "tokens": {
      "bg": "#E3EADB",
      "surface": "#F7FAF2",
      "surface-2": "#EDF2E5",
      "surface-3": "#D4DEC8",
      "ink": "#1B2A1E",
      "ink-muted": "#4A5B4C",
      "line": "#C9D5BC",
      "accent": "#2E6A3A",
      "accent-ink": "#F7FAF2",
      "on": "#2E6A3A",
      "warn": "#8A5A00",
      "danger": "#B23A2E",
      "glow": "#E8A317",
      "focus": "#2E6A3A",
      "shadow": "#24351F",
      "state-light": "#E8A317",
      "state-heat": "#B8501A",
      "state-cool": "#2F6E9E",
      "state-open": "#8A5A00",
      "state-locked": "#2E6A3A",
      "state-alarm": "#B23A2E",
      "state-motion": "#7A4FB0"
    },
    "radius": {
      "s": 10,
      "m": 18,
      "l": 28
    },
    "font": {
      "display": "serif",
      "body": "hyperlegible"
    },
    "effects": {
      "glow": 0.9,
      "elevation": 1
    }
  },
  {
    "id": "lido",
    "name": "Lido",
    "scheme": "light",
    "description": "Pool tiles and tomato red, straight from a 1960s swim club.",
    "tokens": {
      "bg": "#D7EEF0",
      "surface": "#F5FCFC",
      "surface-2": "#E6F5F6",
      "surface-3": "#BFE2E5",
      "ink": "#0D2C36",
      "ink-muted": "#3C5A63",
      "line": "#B4D8DC",
      "accent": "#C43D27",
      "accent-ink": "#FFFFFF",
      "on": "#0B6E85",
      "warn": "#8E5600",
      "danger": "#B8263F",
      "glow": "#FFB238",
      "focus": "#0B6E85",
      "shadow": "#0D2C36",
      "state-light": "#F29A12",
      "state-heat": "#C43D27",
      "state-cool": "#0B6E85",
      "state-open": "#8E5600",
      "state-locked": "#1F7451",
      "state-alarm": "#B8263F",
      "state-motion": "#6B46C1"
    },
    "radius": {
      "s": 14,
      "m": 22,
      "l": 32
    },
    "font": {
      "display": "bricolage",
      "body": "hyperlegible"
    },
    "effects": {
      "glow": 0.9,
      "elevation": 2
    }
  },
  {
    "id": "signal",
    "name": "Signal",
    "scheme": "light",
    "description": "Maximum contrast: black on white with strong outlines.",
    "tokens": {
      "bg": "#FFFFFF",
      "surface": "#FFFFFF",
      "surface-2": "#F2F2F2",
      "surface-3": "#DDDDDD",
      "ink": "#000000",
      "ink-muted": "#333333",
      "line": "#000000",
      "accent": "#0033CC",
      "accent-ink": "#FFFFFF",
      "on": "#0033CC",
      "warn": "#7A4100",
      "danger": "#A0001C",
      "glow": "#FFB000",
      "focus": "#0033CC",
      "shadow": "#000000",
      "state-light": "#B36B00",
      "state-heat": "#A82A00",
      "state-cool": "#0033CC",
      "state-open": "#7A4100",
      "state-locked": "#00602B",
      "state-alarm": "#A0001C",
      "state-motion": "#5B00B5"
    },
    "radius": {
      "s": 4,
      "m": 8,
      "l": 12
    },
    "font": {
      "display": "hyperlegible",
      "body": "hyperlegible"
    },
    "effects": {
      "glow": 0.5,
      "outline": true,
      "elevation": 0
    }
  },
  {
    "id": "dusk",
    "name": "Dusk",
    "scheme": "dark",
    "description": "Indigo evening light. The default at night.",
    "tokens": {
      "bg": "#1C1F33",
      "surface": "#252944",
      "surface-2": "#2E3353",
      "surface-3": "#3A4066",
      "ink": "#ECEAF6",
      "ink-muted": "#B0B2CD",
      "line": "#383D5E",
      "accent": "#8EA2FF",
      "accent-ink": "#12142A",
      "on": "#8EA2FF",
      "warn": "#F2B45A",
      "danger": "#FF7A8A",
      "glow": "#FFC874",
      "focus": "#AFBDFF",
      "shadow": "#07081A",
      "state-light": "#FFC874",
      "state-heat": "#FF9F6B",
      "state-cool": "#7CC4FF",
      "state-open": "#F2B45A",
      "state-locked": "#7FD8A8",
      "state-alarm": "#FF7A8A",
      "state-motion": "#C5A3FF"
    },
    "radius": {
      "s": 8,
      "m": 16,
      "l": 26
    },
    "font": {
      "display": "bricolage",
      "body": "hyperlegible"
    },
    "effects": {
      "glow": 1,
      "elevation": 1
    }
  },
  {
    "id": "sodium",
    "name": "Sodium",
    "scheme": "dark",
    "description": "Streetlight amber, one colour all the way down. Kind to sleepy eyes.",
    "tokens": {
      "bg": "#1E1104",
      "surface": "#2A1806",
      "surface-2": "#382009",
      "surface-3": "#4A2B0D",
      "ink": "#FFB547",
      "ink-muted": "#DE9840",
      "line": "#4D2E10",
      "accent": "#FF9A1F",
      "accent-ink": "#1E1104",
      "on": "#FF9A1F",
      "warn": "#FFD27A",
      "danger": "#FF6A3D",
      "glow": "#FF9A1F",
      "focus": "#FFD27A",
      "shadow": "#000000",
      "state-light": "#FFB547",
      "state-heat": "#FF6A3D",
      "state-cool": "#FFD9A0",
      "state-open": "#FFD27A",
      "state-locked": "#E8A33A",
      "state-alarm": "#FF6A3D",
      "state-motion": "#FFC266"
    },
    "radius": {
      "s": 6,
      "m": 12,
      "l": 20
    },
    "font": {
      "display": "bricolage",
      "body": "hyperlegible"
    },
    "effects": {
      "glow": 1.3,
      "elevation": 0
    }
  },
  {
    "id": "terrarium",
    "name": "Terrarium",
    "scheme": "dark",
    "description": "Deep green glass with peach and lime.",
    "tokens": {
      "bg": "#16251E",
      "surface": "#1E3228",
      "surface-2": "#273F33",
      "surface-3": "#33503F",
      "ink": "#E9F0E4",
      "ink-muted": "#AFC3B2",
      "line": "#2E4A3A",
      "accent": "#FFB199",
      "accent-ink": "#2A1610",
      "on": "#B8E07A",
      "warn": "#F5C66B",
      "danger": "#FF8C7A",
      "glow": "#FFD9A0",
      "focus": "#FFC9B8",
      "shadow": "#050C08",
      "state-light": "#FFD9A0",
      "state-heat": "#FFA474",
      "state-cool": "#8FD3E8",
      "state-open": "#F5C66B",
      "state-locked": "#B8E07A",
      "state-alarm": "#FF8C7A",
      "state-motion": "#D4B3FF"
    },
    "radius": {
      "s": 12,
      "m": 22,
      "l": 34
    },
    "font": {
      "display": "bricolage",
      "body": "hyperlegible"
    },
    "effects": {
      "glow": 1,
      "elevation": 1
    }
  },
  {
    "id": "nocturne",
    "name": "Nocturne",
    "scheme": "dark",
    "description": "True black for OLED screens, finished in brass.",
    "tokens": {
      "bg": "#000000",
      "surface": "#121113",
      "surface-2": "#1C1A1E",
      "surface-3": "#2A272D",
      "ink": "#F4EFE6",
      "ink-muted": "#B5AEA4",
      "line": "#2A272D",
      "accent": "#D9B26F",
      "accent-ink": "#1A1408",
      "on": "#D9B26F",
      "warn": "#E9C27A",
      "danger": "#F0786E",
      "glow": "#F2C77E",
      "focus": "#EBD3A5",
      "shadow": "#000000",
      "state-light": "#F2C77E",
      "state-heat": "#F09A62",
      "state-cool": "#9CC3E6",
      "state-open": "#E9C27A",
      "state-locked": "#9FD0A6",
      "state-alarm": "#F0786E",
      "state-motion": "#C6A8E8"
    },
    "radius": {
      "s": 4,
      "m": 10,
      "l": 16
    },
    "font": {
      "display": "serif",
      "body": "hyperlegible"
    },
    "effects": {
      "glow": 0.9,
      "elevation": 0
    }
  },
  {
    "id": "arcade",
    "name": "Arcade",
    "scheme": "dark",
    "description": "Purple night, pink and cyan neon. Loud on purpose.",
    "tokens": {
      "bg": "#170B2E",
      "surface": "#22113F",
      "surface-2": "#2D1752",
      "surface-3": "#3C2068",
      "ink": "#F6EEFF",
      "ink-muted": "#C2B0E0",
      "line": "#3A2163",
      "accent": "#FF4FA3",
      "accent-ink": "#22041A",
      "on": "#3BE8FF",
      "warn": "#FFD23F",
      "danger": "#FF5C7A",
      "glow": "#FFE066",
      "focus": "#3BE8FF",
      "shadow": "#05010D",
      "state-light": "#FFE066",
      "state-heat": "#FF8A4C",
      "state-cool": "#3BE8FF",
      "state-open": "#FFD23F",
      "state-locked": "#5CFFB0",
      "state-alarm": "#FF5C7A",
      "state-motion": "#B98CFF"
    },
    "radius": {
      "s": 6,
      "m": 14,
      "l": 22
    },
    "font": {
      "display": "bricolage",
      "body": "hyperlegible"
    },
    "effects": {
      "glow": 1.6,
      "elevation": 2
    }
  },
]

export const DEFAULT_LIGHT = 'porcelain'
export const DEFAULT_DARK = 'dusk'
