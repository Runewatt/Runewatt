import type { Theme } from './schema'

// More palettes for the existing styles. Each one keeps its style's geometry, typography and
// effects (and glass and backdrop pattern, where the style has them) and changes every color:
// surfaces, ink, controls, state colors, the notice color and the backdrop. Like every built-in,
// each passes the WCAG AA audit in themes.test.ts.

interface PaletteSpec {
  /** The palette whose style this one borrows. */
  base: string
  id: string
  name: string
  description: string
  /** Every color: the core tokens plus focus, shadow, notice and the state colors. */
  tokens: Theme['tokens']
  /** Backdrop colors, for styles that draw a backdrop. */
  backdrop?: string[]
}

const SPECS: PaletteSpec[] = [
  // ---- Classic, light ----
  {
    base: 'porcelain', id: 'classic-sherbet', name: 'Sherbet',
    description: 'Peach sherbet with raspberry and mint. Candy colors, still easy to read.',
    tokens: {
      bg: '#FFE3D6', surface: '#FFF6F0', 'surface-2': '#FFEDE3', 'surface-3': '#FFD2BF',
      ink: '#3A0F2A', 'ink-muted': '#6E3156', line: '#F5C9B6',
      accent: '#C81F68', 'accent-ink': '#FFFFFF', on: '#0F8566',
      warn: '#965400', danger: '#BE1E3A', glow: '#FF9E7A', focus: '#C81F68', shadow: '#5A1F3C', notice: '#6A3DB8',
      'state-light': '#FF8F6B', 'state-heat': '#CC4418', 'state-cool': '#1C78B0', 'state-open': '#965400',
      'state-locked': '#0F8566', 'state-alarm': '#BE1E3A', 'state-motion': '#7B3FD0',
    },
  },
  {
    base: 'porcelain', id: 'classic-citrus', name: 'Citrus',
    description: 'Lemon, lime and tangerine. Summer in a glass, with olive ink.',
    tokens: {
      bg: '#FFF2B0', surface: '#FFFDF0', 'surface-2': '#FFF7D2', 'surface-3': '#F7E48A',
      ink: '#1F2A0A', 'ink-muted': '#4D5A1C', line: '#EEDD94',
      accent: '#C2410C', 'accent-ink': '#FFFFFF', on: '#4A800C',
      warn: '#8A5A00', danger: '#C0182F', glow: '#FFB300', focus: '#C2410C', shadow: '#3A3A0A', notice: '#A4207A',
      'state-light': '#FFB300', 'state-heat': '#C2410C', 'state-cool': '#0E7490', 'state-open': '#8A5A00',
      'state-locked': '#3F7A0A', 'state-alarm': '#C0182F', 'state-motion': '#7A3CC8',
    },
  },
  {
    base: 'porcelain', id: 'classic-bloom', name: 'Bloom',
    description: 'Spring lilac, new leaves and tulip pink.',
    tokens: {
      bg: '#EDE3FA', surface: '#FBF8FF', 'surface-2': '#F4EEFC', 'surface-3': '#DCCDF3',
      ink: '#231436', 'ink-muted': '#594A70', line: '#DACDEE',
      accent: '#2F7D32', 'accent-ink': '#FFFFFF', on: '#C4307A',
      warn: '#8E5300', danger: '#B8233C', glow: '#F2B53A', focus: '#2F7D32', shadow: '#3A2756', notice: '#B5530F',
      'state-light': '#F2B53A', 'state-heat': '#C04A16', 'state-cool': '#2366B8', 'state-open': '#8E5300',
      'state-locked': '#2F7D32', 'state-alarm': '#B8233C', 'state-motion': '#8A3FD0',
    },
  },

  // ---- Classic, dark ----
  {
    base: 'dusk', id: 'classic-garnet', name: 'Garnet',
    description: 'Deep ruby surfaces set in gold, with rose for what’s on.',
    tokens: {
      bg: '#1F0A12', surface: '#2E1019', 'surface-2': '#3D1622', 'surface-3': '#511D2E',
      ink: '#FBEFF2', 'ink-muted': '#D9B3BF', line: '#5A2536',
      accent: '#F5C25B', 'accent-ink': '#2A0A14', on: '#FF7A9C',
      warn: '#FFAD5C', danger: '#FF6B6B', glow: '#FFC46B', focus: '#FFD98A', shadow: '#0A0205', notice: '#7FE8E0',
      'state-light': '#FFC46B', 'state-heat': '#FF8A5C', 'state-cool': '#8FC8FF', 'state-open': '#FFAD5C',
      'state-locked': '#7FE0B0', 'state-alarm': '#FF6B6B', 'state-motion': '#D9A6FF',
    },
  },
  {
    base: 'dusk', id: 'classic-abyss', name: 'Abyss',
    description: 'Blue-black depths and one hot vermilion light. Everything else stays cool.',
    tokens: {
      bg: '#05090F', surface: '#0D1520', 'surface-2': '#142030', 'surface-3': '#1C2B40',
      ink: '#E6EEF7', 'ink-muted': '#A3B4C8', line: '#26374D',
      accent: '#FF5A36', 'accent-ink': '#05090F', on: '#FF5A36',
      warn: '#E8B86A', danger: '#FF7A8A', glow: '#FFB07A', focus: '#FF8A6B', shadow: '#000000', notice: '#9BE7FF',
      'state-light': '#FFC38A', 'state-heat': '#FF7A4D', 'state-cool': '#7FB8E8', 'state-open': '#E8B86A',
      'state-locked': '#8FD4B4', 'state-alarm': '#FF6B7D', 'state-motion': '#B9A8F0',
    },
  },
  {
    base: 'dusk', id: 'classic-hearth', name: 'Hearth',
    description: 'Autumn embers: charred oak, glowing orange and harvest gold.',
    tokens: {
      bg: '#1C0C06', surface: '#2E150C', 'surface-2': '#3B1C10', 'surface-3': '#4D2515',
      ink: '#F8EADB', 'ink-muted': '#D4B89C', line: '#5A2E1A',
      accent: '#FF8C3B', 'accent-ink': '#1C0C06', on: '#E8C14A',
      warn: '#F2C26B', danger: '#FF6E5E', glow: '#FFA94D', focus: '#FFB27A', shadow: '#070302', notice: '#9FD6FF',
      'state-light': '#FFB347', 'state-heat': '#FF7A3D', 'state-cool': '#8EC5D6', 'state-open': '#F2C26B',
      'state-locked': '#A8D08A', 'state-alarm': '#FF6E5E', 'state-motion': '#D6A3E8',
    },
  },

  // ---- Signal (printed outlines, from Risograph) ----
  {
    base: 'risograph', id: 'signal-fluoro', name: 'Fluoro',
    description: 'Highlighter-yellow paper, violet ink and a hot pink second color.',
    tokens: {
      bg: '#F2F27A', surface: '#FAFAC2', 'surface-2': '#F6F69E', 'surface-3': '#E6E650',
      ink: '#3B1A8C', 'ink-muted': '#4A2E99', line: '#3B1A8C',
      accent: '#3B1A8C', 'accent-ink': '#FAFAC2', on: '#D6146F',
      warn: '#8A4A00', danger: '#B5002A', glow: '#FF5FA8', focus: '#3B1A8C', shadow: '#3B1A8C', notice: '#007A6A',
      'state-light': '#FF5FA8', 'state-heat': '#C2380C', 'state-cool': '#1747C8', 'state-open': '#8A4A00',
      'state-locked': '#0B6B4A', 'state-alarm': '#B5002A', 'state-motion': '#A3168F',
    },
  },
  {
    base: 'risograph', id: 'signal-spearmint', name: 'Spearmint',
    description: 'Mint paper printed in burgundy, with an orange second pass.',
    tokens: {
      bg: '#BDEBD8', surface: '#DDF6EA', 'surface-2': '#CDF0E1', 'surface-3': '#9EDDC4',
      ink: '#7A0F2E', 'ink-muted': '#8A1C3C', line: '#7A0F2E',
      accent: '#7A0F2E', 'accent-ink': '#DDF6EA', on: '#B8340A',
      warn: '#8A4A00', danger: '#B0001E', glow: '#FF8A3D', focus: '#7A0F2E', shadow: '#7A0F2E', notice: '#2B3FC9',
      'state-light': '#FF8A3D', 'state-heat': '#B8340A', 'state-cool': '#0A5CC4', 'state-open': '#8A4A00',
      'state-locked': '#0B6B4A', 'state-alarm': '#B0001E', 'state-motion': '#6A1FA3',
    },
  },
  {
    base: 'risograph', id: 'signal-apricot', name: 'Apricot',
    description: 'Sun-faded apricot paper with deep teal ink and a magenta stamp.',
    tokens: {
      bg: '#FFCFA8', surface: '#FFE6D1', 'surface-2': '#FFDAB9', 'surface-3': '#F5B27E',
      ink: '#0B4F5C', 'ink-muted': '#1A5662', line: '#0B4F5C',
      accent: '#0B4F5C', 'accent-ink': '#FFE6D1', on: '#B8155A',
      warn: '#844200', danger: '#A30F2A', glow: '#FF6F3C', focus: '#0B4F5C', shadow: '#0B4F5C', notice: '#5B2BA0',
      'state-light': '#FF6F3C', 'state-heat': '#AE330A', 'state-cool': '#1F5AA8', 'state-open': '#844200',
      'state-locked': '#1E6436', 'state-alarm': '#A30F2A', 'state-motion': '#6B2FA8',
    },
  },

  // ---- Meadow ----
  {
    base: 'meadow', id: 'meadow-harvest', name: 'Harvest',
    description: 'Wheat paper, russet and olive, with pumpkin-orange bulbs.',
    tokens: {
      bg: '#F1E3C8', surface: '#FBF5E9', 'surface-2': '#F6ECD8', 'surface-3': '#E6D2AE',
      ink: '#2E1A0E', 'ink-muted': '#6A4A33', line: '#DCC8A3',
      accent: '#9A3412', 'accent-ink': '#FBF5E9', on: '#4F7A28',
      warn: '#8A5A00', danger: '#B3261E', glow: '#F08A24', focus: '#9A3412', shadow: '#3A2410', notice: '#1F6F8B',
      'state-light': '#F08A24', 'state-heat': '#B8401A', 'state-cool': '#2F6E8E', 'state-open': '#8A5A00',
      'state-locked': '#4F7A28', 'state-alarm': '#B3261E', 'state-motion': '#7A3F9E',
    },
  },
  {
    base: 'meadow', id: 'meadow-blossom', name: 'Blossom',
    description: 'Cherry blossom paper, moss green and deep pink buds.',
    tokens: {
      bg: '#F8E1E7', surface: '#FFF7F9', 'surface-2': '#FCEDF1', 'surface-3': '#F0CCD6',
      ink: '#2B1A22', 'ink-muted': '#6A4A57', line: '#EBCBD5',
      accent: '#3F6B2A', 'accent-ink': '#FFF7F9', on: '#C2336B',
      warn: '#8E5300', danger: '#B3222E', glow: '#F2A93B', focus: '#3F6B2A', shadow: '#4A2433', notice: '#1F6496',
      'state-light': '#F2A93B', 'state-heat': '#C04A1A', 'state-cool': '#2F6AA8', 'state-open': '#8E5300',
      'state-locked': '#3F6B2A', 'state-alarm': '#B3222E', 'state-motion': '#7C3FB8',
    },
  },
  {
    base: 'meadow', id: 'meadow-lavender', name: 'Lavender',
    description: 'A midsummer lavender field: soft violet paper, deep plum and olive.',
    tokens: {
      bg: '#E6E0F2', surface: '#F8F6FC', 'surface-2': '#EFEBF7', 'surface-3': '#D5CCE8',
      ink: '#261A3A', 'ink-muted': '#5A4C73', line: '#CEC4E2',
      accent: '#5B2E91', 'accent-ink': '#F8F6FC', on: '#5F7012',
      warn: '#8A5600', danger: '#B0233A', glow: '#E8B23A', focus: '#5B2E91', shadow: '#2E2148', notice: '#B4500E',
      'state-light': '#E8B23A', 'state-heat': '#B8481A', 'state-cool': '#2A6BA0', 'state-open': '#8A5600',
      'state-locked': '#4E7A2E', 'state-alarm': '#B0233A', 'state-motion': '#A0307A',
    },
  },

  // ---- Nocturne ----
  {
    base: 'nocturne', id: 'nocturne-velvet', name: 'Velvet',
    description: 'Black velvet and oxblood, finished in rose gold.',
    tokens: {
      bg: '#000000', surface: '#240A14', 'surface-2': '#34101F', 'surface-3': '#3E1426',
      ink: '#F7EDEF', 'ink-muted': '#D4B8C0', line: '#5A2E3C',
      accent: '#E8A08A', 'accent-ink': '#240A14', on: '#E8A08A',
      warn: '#EBC27A', danger: '#FF7A7A', glow: '#F2B48A', focus: '#F5C8B8', shadow: '#000000', notice: '#8FD8D0',
      'state-light': '#F2C27E', 'state-heat': '#F59A6A', 'state-cool': '#9CC3E6', 'state-open': '#EBC27A',
      'state-locked': '#9FD0A6', 'state-alarm': '#FF7A7A', 'state-motion': '#D0A8F0',
    },
  },
  {
    base: 'nocturne', id: 'nocturne-jade', name: 'Jade',
    description: 'Black lacquer inlaid with carved jade.',
    tokens: {
      bg: '#000000', surface: '#061C13', 'surface-2': '#0B2A1C', 'surface-3': '#10331F',
      ink: '#EAF4EE', 'ink-muted': '#A8C8B6', line: '#2D4A3C',
      accent: '#5FD6A4', 'accent-ink': '#04140D', on: '#5FD6A4',
      warn: '#E9C27A', danger: '#FF8A7A', glow: '#F0D28A', focus: '#9BEBC8', shadow: '#000000', notice: '#F2A6C8',
      'state-light': '#F0D28A', 'state-heat': '#F5A070', 'state-cool': '#8CC8F0', 'state-open': '#E9C27A',
      'state-locked': '#5FD6A4', 'state-alarm': '#FF8A7A', 'state-motion': '#C8A8F0',
    },
  },
  {
    base: 'nocturne', id: 'nocturne-sapphire', name: 'Sapphire',
    description: 'Midnight black-blue, cut sapphire and a glint of gold.',
    tokens: {
      bg: '#000000', surface: '#08102A', 'surface-2': '#0E1A3C', 'surface-3': '#132246',
      ink: '#EEF2FA', 'ink-muted': '#B4BED6', line: '#2E3A5E',
      accent: '#6E9BFF', 'accent-ink': '#050A1A', on: '#6E9BFF',
      warn: '#F0C47A', danger: '#FF7E8E', glow: '#FFD28A', focus: '#A8C2FF', shadow: '#000000', notice: '#F5D37A',
      'state-light': '#FFD28A', 'state-heat': '#F5A070', 'state-cool': '#7CD4F0', 'state-open': '#F0C47A',
      'state-locked': '#8EDDB0', 'state-alarm': '#FF7E8E', 'state-motion': '#C8A0FF',
    },
  },

  // ---- Morning Glass ----
  {
    base: 'morning-glass', id: 'morning-glass-tangerine', name: 'Tangerine',
    description: 'Warm glass over tangerine, lemon, lime and pink grapefruit.',
    backdrop: ['#FFD2A8', '#FFF0A0', '#D9F2B0', '#FFC4B8'],
    tokens: {
      bg: '#FFF4E6', surface: '#FFFDF7', 'surface-2': '#FFF7EC', 'surface-3': '#F7E2C8',
      ink: '#2A1606', 'ink-muted': '#5E4026', line: '#EBCFAE',
      accent: '#B8420A', 'accent-ink': '#FFFFFF', on: '#3F7A12',
      warn: '#8A5200', danger: '#B4233F', glow: '#FFA94D', focus: '#B8420A', shadow: '#5A3010', notice: '#1F5FAD',
      'state-light': '#F59E2B', 'state-heat': '#B53A0A', 'state-cool': '#1E62C4', 'state-open': '#8A5200',
      'state-locked': '#2F6E1A', 'state-alarm': '#B4233F', 'state-motion': '#6A35D0',
    },
  },
  {
    base: 'morning-glass', id: 'morning-glass-reef', name: 'Reef',
    description: 'Sea glass over coral, aqua and warm sand.',
    backdrop: ['#FFC2B0', '#B8ECEA', '#C8F0D8', '#FFE6BF'],
    tokens: {
      bg: '#EEF8F7', surface: '#FBFFFE', 'surface-2': '#F1FAF9', 'surface-3': '#D5ECE9',
      ink: '#0E2A2E', 'ink-muted': '#3B5A5E', line: '#B9DCD8',
      accent: '#C2412D', 'accent-ink': '#FFFFFF', on: '#0B7372',
      warn: '#8A5400', danger: '#B4233F', glow: '#FFB070', focus: '#0B7372', shadow: '#173C40', notice: '#8A2E8A',
      'state-light': '#F7A23A', 'state-heat': '#C0400F', 'state-cool': '#1662B0', 'state-open': '#8A5400',
      'state-locked': '#0E6E4A', 'state-alarm': '#B4233F', 'state-motion': '#7A3CC8',
    },
  },
  {
    base: 'morning-glass', id: 'morning-glass-peony', name: 'Peony',
    description: 'Pink glass over hot peony, lilac and butter yellow.',
    backdrop: ['#FFB8D8', '#E8C8FF', '#FFE9B0', '#FFCFE0'],
    tokens: {
      bg: '#FCEEF5', surface: '#FFFAFD', 'surface-2': '#FDF2F8', 'surface-3': '#F5D6E6',
      ink: '#2E0F24', 'ink-muted': '#6A3A58', line: '#EBC3D8',
      accent: '#C2185B', 'accent-ink': '#FFFFFF', on: '#7A2EC0',
      warn: '#8A5000', danger: '#B0182E', glow: '#FFB060', focus: '#C2185B', shadow: '#5A1F45', notice: '#0B6E6A',
      'state-light': '#F5A030', 'state-heat': '#B83A0A', 'state-cool': '#1A5FC0', 'state-open': '#8A5000',
      'state-locked': '#1C6E46', 'state-alarm': '#B0182E', 'state-motion': '#7A2EC0',
    },
  },

  // ---- Webring (and Brutal, its plainer cousin) ----
  {
    base: 'webring', id: 'webring-bubblegum', name: 'Bubblegum',
    description: 'Hot pink tiles, pink-silver bevels and purple links. Sign the guestbook!',
    backdrop: ['#FF9FD0'],
    tokens: {
      bg: '#FF8FC8', surface: '#D6CCD4', 'surface-2': '#E4DCE2', 'surface-3': '#B8A8B4',
      ink: '#000000', 'ink-muted': '#202020', line: '#DCD0D8',
      accent: '#7A0099', 'accent-ink': '#FFFFFF', on: '#005A00',
      warn: '#7A4000', danger: '#A00000', glow: '#FFFF00', focus: '#000080', shadow: '#000000', notice: '#004E8A',
      'state-light': '#FFCC00', 'state-heat': '#A03000', 'state-cool': '#0038A8', 'state-open': '#7A4000',
      'state-locked': '#005A00', 'state-alarm': '#A00000', 'state-motion': '#6A0090',
    },
  },
  {
    base: 'webring', id: 'webring-limeade', name: 'Limeade',
    description: 'Lime green tiles, beige window chrome and magenta links. Best viewed at 800×600.',
    backdrop: ['#9EDC5E'],
    tokens: {
      bg: '#8FD14F', surface: '#D4D0C8', 'surface-2': '#E6E2DA', 'surface-3': '#B4B0A8',
      ink: '#000000', 'ink-muted': '#202020', line: '#DEDAD2',
      accent: '#A0005A', 'accent-ink': '#FFFFFF', on: '#0038A8',
      warn: '#7A4000', danger: '#A00000', glow: '#FFE000', focus: '#000080', shadow: '#000000', notice: '#7A3300',
      'state-light': '#FFCC00', 'state-heat': '#A03000', 'state-cool': '#0038A8', 'state-open': '#7A4000',
      'state-locked': '#005A00', 'state-alarm': '#A00000', 'state-motion': '#6A0090',
    },
  },
  {
    base: 'brutal', id: 'brutal-acid', name: 'Acid',
    description: 'Acid lime paper, hot pink and black. Loud, flat and proud of it.',
    backdrop: ['#C2DB3A'],
    tokens: {
      bg: '#E4FF5C', surface: '#FFFFFF', 'surface-2': '#F6FFD0', 'surface-3': '#C8F000',
      ink: '#000000', 'ink-muted': '#2E2E2E', line: '#000000',
      accent: '#FF2E88', 'accent-ink': '#000000', on: '#0040E0',
      warn: '#8A5000', danger: '#C4001A', glow: '#FFB000', focus: '#0040E0', shadow: '#000000', notice: '#7637A6',
      'state-light': '#FFB000', 'state-heat': '#C43A00', 'state-cool': '#0040E0', 'state-open': '#8A5000',
      'state-locked': '#00703A', 'state-alarm': '#C4001A', 'state-motion': '#7A00D6',
    },
  },
  {
    base: 'brutal', id: 'brutal-flamingo', name: 'Flamingo',
    description: 'Flamingo pink paper, electric cobalt and thick black lines.',
    backdrop: ['#E89AB8'],
    tokens: {
      bg: '#FFC2DA', surface: '#FFFFFF', 'surface-2': '#FFF0F6', 'surface-3': '#FF8FBF',
      ink: '#000000', 'ink-muted': '#2E2E2E', line: '#000000',
      accent: '#2440FF', 'accent-ink': '#FFFFFF', on: '#D4006A',
      warn: '#8A5000', danger: '#C4001A', glow: '#FFB000', focus: '#2440FF', shadow: '#000000', notice: '#00703A',
      'state-light': '#FFB000', 'state-heat': '#C43A00', 'state-cool': '#2440FF', 'state-open': '#8A5000',
      'state-locked': '#00703A', 'state-alarm': '#C4001A', 'state-motion': '#7A00D6',
    },
  },

  // ---- Frosted ----
  {
    base: 'frosted', id: 'frosted-aurora', name: 'Aurora',
    description: 'Winter night glass lit by green and violet northern lights.',
    backdrop: ['#0F4A3C', '#2A1F66', '#0E3F5C', '#1C5A48'],
    tokens: {
      bg: '#050B16', surface: '#111A2E', 'surface-2': '#1A2540', 'surface-3': '#243252',
      ink: '#EEF6FF', 'ink-muted': '#B6C8E0', line: '#34476A',
      accent: '#7DF5C4', 'accent-ink': '#05121A', on: '#7DF5C4',
      warn: '#FFD27A', danger: '#FF8FA3', glow: '#C9F2FF', focus: '#B0FFE0', shadow: '#000000', notice: '#FFB3E0',
      'state-light': '#DDF3FF', 'state-heat': '#FFAA80', 'state-cool': '#8CD6FF', 'state-open': '#FFD27A',
      'state-locked': '#7DF5C4', 'state-alarm': '#FF8FA3', 'state-motion': '#CDB0FF',
    },
  },
  {
    base: 'frosted', id: 'frosted-orchid', name: 'Orchid',
    description: 'Ultraviolet glass over magenta and plum, with a shock of lime.',
    backdrop: ['#5A1260', '#2A1470', '#7A1848', '#3A0F5A'],
    tokens: {
      bg: '#12061A', surface: '#221030', 'surface-2': '#2E1640', 'surface-3': '#3C1E52',
      ink: '#FBF0FF', 'ink-muted': '#D8BEE6', line: '#573070',
      accent: '#FF8AD8', 'accent-ink': '#1A0620', on: '#C8F56A',
      warn: '#FFD27A', danger: '#FF8C8C', glow: '#FFC97A', focus: '#FFB8E8', shadow: '#000000', notice: '#7FF0E6',
      'state-light': '#FFC97A', 'state-heat': '#FFA27A', 'state-cool': '#8CD0FF', 'state-open': '#FFD27A',
      'state-locked': '#C8F56A', 'state-alarm': '#FF8C8C', 'state-motion': '#C8A8FF',
    },
  },

  // ---- Phosphor ----
  {
    base: 'phosphor', id: 'phosphor-amber', name: 'Amber',
    description: 'Amber on black, like a 1980s office terminal. Warm, steady glow.',
    tokens: {
      bg: '#0A0600', surface: '#140C02', 'surface-2': '#1F1404', 'surface-3': '#302008',
      ink: '#FFB000', 'ink-muted': '#D08A00', line: '#5A3A06',
      accent: '#FFB000', 'accent-ink': '#0A0600', on: '#FFD866',
      warn: '#FFE08A', danger: '#FF6A4A', glow: '#FFC233', focus: '#FFD866', shadow: '#000000', notice: '#8FD4FF',
      'state-light': '#FFC233', 'state-heat': '#FF7A3D', 'state-cool': '#9AD8FF', 'state-open': '#FFE08A',
      'state-locked': '#FFB000', 'state-alarm': '#FF6A4A', 'state-motion': '#E0A8FF',
    },
  },
  {
    base: 'phosphor', id: 'phosphor-ice', name: 'Ice',
    description: 'Ice-blue phosphor on a frozen black screen.',
    tokens: {
      bg: '#000810', surface: '#021020', 'surface-2': '#04182E', 'surface-3': '#082642',
      ink: '#8FF0FF', 'ink-muted': '#4FBFD8', line: '#12506A',
      accent: '#8FF0FF', 'accent-ink': '#000810', on: '#E0FAFF',
      warn: '#FFE07A', danger: '#FF7A8A', glow: '#CFF8FF', focus: '#E0FAFF', shadow: '#000000', notice: '#FFB0D8',
      'state-light': '#CFF8FF', 'state-heat': '#FFA870', 'state-cool': '#8FF0FF', 'state-open': '#FFE07A',
      'state-locked': '#9CFFC8', 'state-alarm': '#FF7A8A', 'state-motion': '#D8A8FF',
    },
  },
  {
    base: 'phosphor', id: 'phosphor-plasma', name: 'Plasma',
    description: 'Hot pink plasma glow and scanlines, with lime for news.',
    tokens: {
      bg: '#0C020A', surface: '#180514', 'surface-2': '#240A1E', 'surface-3': '#36102C',
      ink: '#FF8FE0', 'ink-muted': '#D864B8', line: '#5A1A4A',
      accent: '#FF8FE0', 'accent-ink': '#0C020A', on: '#FFD0F4',
      warn: '#FFD27A', danger: '#FF7A5C', glow: '#FFB0EA', focus: '#FFD0F4', shadow: '#000000', notice: '#B8FF6A',
      'state-light': '#FFB0EA', 'state-heat': '#FFA060', 'state-cool': '#7FE0FF', 'state-open': '#FFD27A',
      'state-locked': '#9CFFB8', 'state-alarm': '#FF7A5C', 'state-motion': '#C8A8FF',
    },
  },

  // ---- Blueprint ----
  {
    base: 'blueprint', id: 'blueprint-chalkboard', name: 'Chalkboard',
    description: 'Slate-green chalkboard, white chalk lines and yellow chalk for what matters.',
    backdrop: ['#3E6352'],
    tokens: {
      bg: '#1E3A2E', surface: '#234334', 'surface-2': '#2A4D3C', 'surface-3': '#345A47',
      ink: '#F2F5EC', 'ink-muted': '#C4D3C2', line: '#7FA08C',
      accent: '#FFE27A', 'accent-ink': '#1A2E24', on: '#FFE27A',
      warn: '#FFC88A', danger: '#FFAAB4', glow: '#FFE27A', focus: '#FFE27A', shadow: '#0C1A13', notice: '#A8D8FF',
      'state-light': '#FFE27A', 'state-heat': '#FFB48A', 'state-cool': '#9CE0F0', 'state-open': '#FFC88A',
      'state-locked': '#B8F0C8', 'state-alarm': '#FFAAB4', 'state-motion': '#E2C8FF',
    },
  },
  {
    base: 'blueprint', id: 'blueprint-oxide', name: 'Oxide',
    description: 'Sun-faded red oxide drafting sheet with cream lines and mint marks.',
    backdrop: ['#B0503A'],
    tokens: {
      bg: '#7A2814', surface: '#88301A', 'surface-2': '#953A22', 'surface-3': '#A3462C',
      ink: '#FFF4E6', 'ink-muted': '#F2CDB8', line: '#C88A70',
      accent: '#FFD08A', 'accent-ink': '#3A140A', on: '#9CE8D8',
      warn: '#FFE08A', danger: '#FFB8C8', glow: '#FFD08A', focus: '#FFE6B8', shadow: '#2A0E06', notice: '#C8F09A',
      'state-light': '#FFD08A', 'state-heat': '#FFC09A', 'state-cool': '#B8E4FF', 'state-open': '#FFE08A',
      'state-locked': '#9CE8D8', 'state-alarm': '#FFB8C8', 'state-motion': '#E8CCFF',
    },
  },
  {
    base: 'blueprint', id: 'blueprint-ultraviolet', name: 'Ultraviolet',
    description: 'A deep violet drafting sheet ruled in lime.',
    backdrop: ['#4E3896'],
    tokens: {
      bg: '#2A1458', surface: '#321A66', 'surface-2': '#3C2276', 'surface-3': '#4A2C8A',
      ink: '#F4EEFF', 'ink-muted': '#CFC0F2', line: '#8A70D0',
      accent: '#C8FF5A', 'accent-ink': '#1E0E40', on: '#C8FF5A',
      warn: '#FFD27A', danger: '#FF9EB0', glow: '#E8FF8A', focus: '#C8FF5A', shadow: '#0E0524', notice: '#FFB86B',
      'state-light': '#E8FF8A', 'state-heat': '#FFB08A', 'state-cool': '#8CE0FF', 'state-open': '#FFD27A',
      'state-locked': '#9CF0C4', 'state-alarm': '#FF9EB0', 'state-motion': '#F0B8FF',
    },
  },
]

/**
 * The extra palettes, built from their base palettes in `builtins`. A function rather than a
 * constant, because the bases are defined in builtin.ts, which includes these.
 */
export function extraPalettes(builtins: Theme[]): Theme[] {
  return SPECS.map((spec) => {
    const base = builtins.find((theme) => theme.id === spec.base)!
    const theme: Theme = { ...base, id: spec.id, name: spec.name, description: spec.description, tokens: { ...base.tokens, ...spec.tokens } }
    if (spec.backdrop && base.backdrop) theme.backdrop = { ...base.backdrop, colors: spec.backdrop }
    return theme
  })
}
