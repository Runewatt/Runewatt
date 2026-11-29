import type { Theme } from './schema'

// Eight light and nine dark themes. Every pair the UI draws text or controls on is checked for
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
    "description": "Streetlight amber, one color all the way down. Kind to sleepy eyes.",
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
  // EXPRESSIVE: backdrops, glass, bevels and scanlines. Checked the same way, glass included.
  {
    "id": "morning-glass",
    "name": "Morning Glass",
    "scheme": "light",
    "description": "Frosted panels over a pastel sunrise. Soft, bright and see-through.",
    "tokens": {
      "bg": "#EEF0F8",
      "surface": "#FFFFFF",
      "surface-2": "#F4F5FB",
      "surface-3": "#DEE2F0",
      "ink": "#181D3A",
      "ink-muted": "#454C6E",
      "line": "#CBD0E3",
      "accent": "#3A45C8",
      "accent-ink": "#FFFFFF",
      "on": "#3A45C8",
      "warn": "#965400",
      "danger": "#B4233F",
      "glow": "#FFA94D",
      "focus": "#3A45C8",
      "shadow": "#2A2F5C",
      "state-light": "#F59E2B",
      "state-heat": "#B53A0A",
      "state-cool": "#1E62C4",
      "state-open": "#965400",
      "state-locked": "#1C6E46",
      "state-alarm": "#B4233F",
      "state-motion": "#6A35D0"
    },
    "radius": {
      "s": 10,
      "m": 20,
      "l": 30
    },
    "font": {
      "display": "rounded",
      "body": "hyperlegible"
    },
    "effects": {
      "glow": 0.9,
      "elevation": 1
    },
    "backdrop": {
      "pattern": "mesh",
      "colors": [
        "#FFD3E4",
        "#CFE0FF",
        "#CFF3E2",
        "#FFEDC2"
      ]
    },
    "glass": {
      "opacity": 0.55,
      "blur": 22
    }
  },
  {
    "id": "webring",
    "name": "Webring",
    "scheme": "light",
    "description": "Tiled wallpaper, silver bevels and Comic Sans. Under construction since 1998.",
    "tokens": {
      "bg": "#3FB8B8",
      "surface": "#C0C0C0",
      "surface-2": "#D4D0C8",
      "surface-3": "#A8A8A8",
      "ink": "#000000",
      "ink-muted": "#202020",
      "line": "#C8C8C8",
      "accent": "#0000CC",
      "accent-ink": "#FFFFFF",
      "on": "#005A00",
      "warn": "#7A4000",
      "danger": "#A00000",
      "glow": "#FFE000",
      "focus": "#000080",
      "shadow": "#000000",
      "state-light": "#FFCC00",
      "state-heat": "#A03000",
      "state-cool": "#0038A8",
      "state-open": "#7A4000",
      "state-locked": "#005A00",
      "state-alarm": "#A00000",
      "state-motion": "#6A0090"
    },
    "radius": {
      "s": 0,
      "m": 0,
      "l": 0
    },
    "font": {
      "display": "comic",
      "body": "serif"
    },
    "effects": {
      "glow": 0.4,
      "elevation": 0,
      "border": "bevel"
    },
    "backdrop": {
      "pattern": "checker",
      "colors": [
        "#4CC4C4"
      ],
      "size": 28
    }
  },
  {
    "id": "brutal",
    "name": "Brutal",
    "scheme": "light",
    "description": "Thick black lines, hard shadows, safety orange. Nothing hidden.",
    "tokens": {
      "bg": "#FFF1CC",
      "surface": "#FFFFFF",
      "surface-2": "#FFF8E5",
      "surface-3": "#FFD866",
      "ink": "#000000",
      "ink-muted": "#2E2E2E",
      "line": "#000000",
      "accent": "#E03E00",
      "accent-ink": "#000000",
      "on": "#0040E0",
      "warn": "#8A5000",
      "danger": "#C4001A",
      "glow": "#FFB000",
      "focus": "#0040E0",
      "shadow": "#000000",
      "state-light": "#FFB000",
      "state-heat": "#C43A00",
      "state-cool": "#0040E0",
      "state-open": "#8A5000",
      "state-locked": "#00703A",
      "state-alarm": "#C4001A",
      "state-motion": "#7A00D6"
    },
    "radius": {
      "s": 0,
      "m": 0,
      "l": 0
    },
    "font": {
      "display": "mono",
      "body": "system"
    },
    "effects": {
      "glow": 0.5,
      "border": "brutal"
    },
    "backdrop": {
      "pattern": "dots",
      "colors": [
        "#E5CF94"
      ],
      "size": 20
    }
  },
  {
    "id": "frosted",
    "name": "Frosted",
    "scheme": "dark",
    "description": "Smoked glass over slow blooms of violet, teal and plum.",
    "tokens": {
      "bg": "#0C0F1F",
      "surface": "#1A1F38",
      "surface-2": "#252B4A",
      "surface-3": "#323A60",
      "ink": "#F2F3FF",
      "ink-muted": "#BEC3E3",
      "line": "#3A4170",
      "accent": "#9DB6FF",
      "accent-ink": "#0C0F1F",
      "on": "#9DB6FF",
      "warn": "#FFC46B",
      "danger": "#FF8C9C",
      "glow": "#FFD08A",
      "focus": "#B8CAFF",
      "shadow": "#000000",
      "state-light": "#FFD08A",
      "state-heat": "#FFAA7A",
      "state-cool": "#8CD0FF",
      "state-open": "#FFC46B",
      "state-locked": "#8EE6B6",
      "state-alarm": "#FF8C9C",
      "state-motion": "#D3B3FF"
    },
    "radius": {
      "s": 10,
      "m": 20,
      "l": 30
    },
    "font": {
      "display": "bricolage",
      "body": "hyperlegible"
    },
    "effects": {
      "glow": 1,
      "elevation": 2
    },
    "backdrop": {
      "pattern": "mesh",
      "colors": [
        "#3B1A70",
        "#0E4A6E",
        "#6A1A55",
        "#174A3A"
      ]
    },
    "glass": {
      "opacity": 0.5,
      "blur": 24
    }
  },
  {
    "id": "phosphor",
    "name": "Phosphor",
    "scheme": "dark",
    "description": "Green on black, like an old terminal. Scanlines and all.",
    "tokens": {
      "bg": "#030803",
      "surface": "#081208",
      "surface-2": "#0E1E0E",
      "surface-3": "#173017",
      "ink": "#86FF93",
      "ink-muted": "#4FC75C",
      "line": "#1E5A26",
      "accent": "#86FF93",
      "accent-ink": "#030803",
      "on": "#C2FF4D",
      "warn": "#FFD84D",
      "danger": "#FF6A5E",
      "glow": "#C2FF4D",
      "focus": "#C2FF4D",
      "shadow": "#000000",
      "state-light": "#C2FF4D",
      "state-heat": "#FFA85C",
      "state-cool": "#5CD8FF",
      "state-open": "#FFD84D",
      "state-locked": "#86FF93",
      "state-alarm": "#FF6A5E",
      "state-motion": "#D79BFF"
    },
    "radius": {
      "s": 2,
      "m": 4,
      "l": 6
    },
    "font": {
      "display": "mono",
      "body": "mono"
    },
    "effects": {
      "glow": 0.8,
      "elevation": 0,
      "border": "line",
      "textGlow": 0.6,
      "scanlines": true
    }
  },
  {
    "id": "synthwave",
    "name": "Synthwave",
    "scheme": "dark",
    "description": "A magenta sunset over a neon grid, through tinted glass.",
    "tokens": {
      "bg": "#10052A",
      "surface": "#1E0C40",
      "surface-2": "#2A1456",
      "surface-3": "#3A1E70",
      "ink": "#FFF0FF",
      "ink-muted": "#E3BDF0",
      "line": "#4E2A86",
      "accent": "#3FF2FF",
      "accent-ink": "#10052A",
      "on": "#FF4FB0",
      "warn": "#FFC24D",
      "danger": "#FF7A8E",
      "glow": "#FF9F4D",
      "focus": "#3FF2FF",
      "shadow": "#05000F",
      "state-light": "#FFB84D",
      "state-heat": "#FF9F4D",
      "state-cool": "#3FF2FF",
      "state-open": "#FFC24D",
      "state-locked": "#7DFFB6",
      "state-alarm": "#FF7A8E",
      "state-motion": "#C69CFF"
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
      "elevation": 1,
      "textGlow": 0.3
    },
    "backdrop": {
      "pattern": "sunset",
      "colors": [
        "#10052A",
        "#3A0B5C",
        "#7A1A66",
        "#FF3FA4"
      ],
      "size": 44
    },
    "glass": {
      "opacity": 0.72,
      "blur": 12
    }
  },
  {
    "id": "blueprint",
    "name": "Blueprint",
    "scheme": "dark",
    "description": "White lines on drafting blue, measured to the millimeter.",
    "tokens": {
      "bg": "#0B3A6E",
      "surface": "#0E447F",
      "surface-2": "#124F8F",
      "surface-3": "#1B5EA3",
      "ink": "#EEF6FF",
      "ink-muted": "#B9D5F4",
      "line": "#6A98CF",
      "accent": "#FFD447",
      "accent-ink": "#0B2340",
      "on": "#FFD447",
      "warn": "#FFC46B",
      "danger": "#FFA3AE",
      "glow": "#FFD447",
      "focus": "#FFD447",
      "shadow": "#041A33",
      "state-light": "#FFD447",
      "state-heat": "#FFB48A",
      "state-cool": "#A8E2FF",
      "state-open": "#FFC46B",
      "state-locked": "#9CF0C4",
      "state-alarm": "#FFA3AE",
      "state-motion": "#E2C8FF"
    },
    "radius": {
      "s": 2,
      "m": 3,
      "l": 4
    },
    "font": {
      "display": "mono",
      "body": "system"
    },
    "effects": {
      "glow": 0.6,
      "elevation": 0,
      "border": "line"
    },
    "backdrop": {
      "pattern": "grid",
      "colors": [
        "#2C64A3"
      ],
      "size": 24
    }
  },
  // /EXPRESSIVE
]

export const DEFAULT_LIGHT = 'porcelain'
export const DEFAULT_DARK = 'dusk'
