// Written by crates/runewatt-pkg/src/web_rules.rs from the server's own constants. Don't edit:
// change the constant in Rust and run `cargo test -p runewatt-pkg web_rules`.

// dashboard_theme.rs
export const CARD_TYPES = ['tile', 'toggle', 'slider', 'gauge', 'chart', 'list', 'button-row', 'value-text', 'image', 'glance', 'button', 'area', 'weather', 'markdown', 'logbook', 'statistic', 'alarm-panel', 'clock', 'map', 'calendar', 'coming-up', 'code', 'plugin', 'climate', 'mood', 'slideshow', 'todo', 'people', 'floorplan', 'device', 'power-flow'] as const

// dashboard.rs
export const MAX_DASHBOARD_BYTES = 262144
export const MAX_SECTIONS = 20
export const MAX_CARDS_PER_SECTION = 60
export const MAX_CARDS = 300
export const MAX_ACTIONS = 8
export const MAX_CARD_ENTITIES = 24
export const MAX_TEMPLATE_LEN = 500
export const MAX_TEMPLATE_PLACEHOLDERS = 20
export const MAX_MARKDOWN_LEN = 2000
export const MAX_CONDITIONS = 6
export const MAX_BADGES = 8
export const MAX_SUBTITLE_LEN = 80
export const IMAGE_LAYOUTS = ['photo', 'hero', 'poster'] as const
export const ACTION_LAYOUTS = ['chips', 'tiles'] as const
export const MAX_ACTION_SUBTITLE_LEN = 40
export const SENSITIVE_SERVICES = ['lock.unlock', 'lock.open', 'alarm_control_panel.alarm_disarm', 'alarm_control_panel.alarm_arm_away', 'alarm_control_panel.alarm_arm_home', 'alarm_control_panel.alarm_arm_night', 'alarm_control_panel.alarm_arm_vacation', 'alarm_control_panel.alarm_arm_custom_bypass', 'alarm_control_panel.alarm_trigger', 'cover.open_cover', 'cover.toggle', 'valve.open_valve', 'valve.toggle', 'siren.turn_on', 'siren.toggle'] as const
export const SENSITIVE_DOMAINS = ['lock', 'alarm_control_panel', 'cover', 'valve', 'siren', 'camera', 'button', 'homeassistant'] as const
export const SAFE_SERVICES = ['lock.lock', 'cover.close_cover', 'cover.stop_cover', 'valve.close_valve', 'siren.turn_off'] as const
export const TARGET_KEYS = ['entity_id', 'device_id', 'area_id', 'floor_id', 'label_id'] as const
export const TODO_SERVICES = ['todo.add_item', 'todo.update_item', 'todo.remove_item', 'todo.remove_completed_items', 'todo.move_item'] as const
export const TOGGLE_DOMAINS = ['light', 'switch', 'fan', 'input_boolean', 'humidifier'] as const
export const SLIDER_ATTRS = ['brightness', 'position', 'temperature', 'volume', 'value'] as const
export const IMAGE_DOMAINS = ['camera', 'media_player', 'image', 'person'] as const
export const GAUGE_DOMAINS = ['sensor', 'number', 'input_number'] as const
export const TAP_TOGGLE_DOMAINS = ['light', 'switch', 'fan', 'input_boolean', 'humidifier', 'scene', 'script'] as const
export const TAP_TYPES = ['button', 'area', 'statistic', 'gauge', 'image', 'weather', 'value-text', 'markdown', 'clock'] as const
export const ALARM_MODES = ['home', 'away', 'night', 'vacation', 'custom_bypass'] as const
export const NEEDS_ENTITY = ['tile', 'toggle', 'slider', 'gauge', 'image', 'weather', 'statistic', 'alarm-panel', 'todo', 'device'] as const
export const NEEDS_ENTITIES = ['chart', 'list', 'glance', 'logbook', 'map', 'calendar', 'coming-up', 'people'] as const
export const ART_KINDS = ['vacuum', 'mower', 'speaker', 'tv', 'thermostat', 'camera', 'lock', 'garage', 'blinds', 'fan', 'lamp', 'washer', 'car', 'bin', 'battery', 'charger', 'plug', 'sensor'] as const
export const POWER_FLOW_SPOTS = ['solar', 'grid', 'battery', 'home', 'hub'] as const
export const MIN_SLIDE_SECONDS = 5
export const MAX_SLIDE_SECONDS = 3600
export const SLIDE_ORDERS = ['shuffle', 'name', 'newest'] as const

// dashboard_home.rs
export const MAX_EYEBROW_LEN = 40
export const MAX_TAGLINE_LEN = 120
export const MAX_CHIP_LEN = 40
export const MAX_CLIMATE_SENSORS = 6
export const MAX_MOOD_OPTIONS = 12
export const MAX_MOOD_LABEL_LEN = 40
export const MAX_OPTION_LEN = 64
export const MOOD_SELECT_DOMAINS = ['select', 'input_select'] as const
export const MOOD_ENTITY_DOMAINS = ['scene', 'script'] as const
export const SUMMARY_PARTS = ['lights', 'temperature', 'openings', 'locks', 'scenes'] as const
export const MAX_SUMMARY_IGNORE = 32

// dashboard_gauge.rs
export const SEVERITY_ENDS = ['low', 'high', 'none'] as const
export const ENTITY_COLOR = 'entity'

// dashboard_floorplan.rs
export const MAX_PLAN_ITEMS = 48
export const MAX_PLAN_ROOMS = 16
export const MAX_ROOM_POINTS = 24
export const MAX_ITEM_LABEL_LEN = 40
export const ITEM_SHOWS = ['icon', 'name', 'state'] as const
export const ROOM_TINTS = ['lights', 'motion', 'temperature', 'none'] as const
export const IMAGE_KINDS = ['photo', 'drawing'] as const
export const PLAN_WIDTH_M = [3, 100] as const
export const MAX_OPENINGS = 48
export const MAX_FURNITURE = 96
export const MAX_CURVE = 1
export const ROOM_FLOORS = ['wood', 'tile', 'carpet', 'stone', 'grass'] as const

/** The option keys each card type accepts. */
export const OPTION_KEYS = {
  'tile': [] as const,
  'toggle': [] as const,
  'slider': ['attribute', 'min', 'max', 'step'] as const,
  'gauge': ['min', 'max', 'unit', 'bands', 'style', 'color', 'severity', 'warn', 'danger'] as const,
  'chart': ['hours', 'style'] as const,
  'list': ['filter', 'empty', 'recent'] as const,
  'button-row': ['layout'] as const,
  'value-text': ['template', 'size'] as const,
  'image': ['fit', 'camera_view', 'asset', 'layout', 'subtitle', 'chip', 'chip_icon'] as const,
  'glance': ['columns', 'show_name', 'show_state'] as const,
  'button': ['icon', 'show_state'] as const,
  'area': ['area'] as const,
  'weather': ['forecast', 'days'] as const,
  'markdown': ['text'] as const,
  'logbook': ['hours', 'limit'] as const,
  'statistic': ['stat', 'hours', 'unit', 'graph'] as const,
  'alarm-panel': ['modes'] as const,
  'clock': ['style', 'seconds', 'date', 'time_zone'] as const,
  'map': [] as const,
  'calendar': ['view', 'week_start', 'day_start', 'day_end', 'colors'] as const,
  'coming-up': ['days', 'months', 'long_hours', 'colors'] as const,
  'code': ['card', 'config'] as const,
  'plugin': ['plugin_id', 'page_id'] as const,
  'climate': ['combine', 'comfort_low', 'comfort_high'] as const,
  'mood': ['labels', 'icons', 'show'] as const,
  'slideshow': ['source', 'interval', 'order', 'fit', 'crossfade', 'caption', 'clock'] as const,
  'todo': [] as const,
  'people': [] as const,
  'floorplan': ['asset', 'floor', 'image', 'items', 'rooms', 'in_3d', 'width_m', 'openings', 'furniture'] as const,
  'device': ['art', 'asset', 'fit'] as const,
  'power-flow': ['solar', 'grid', 'battery', 'battery_level', 'home', 'invert_grid', 'invert_battery', 'asset', 'spots'] as const,
} as const
/** Domains a card's `entity` may be in (types not listed take any). */
export const ENTITY_DOMAINS = {
  'toggle': ['light', 'switch', 'fan', 'input_boolean', 'humidifier'] as const,
  'gauge': ['sensor', 'number', 'input_number'] as const,
  'image': ['camera', 'media_player', 'image', 'person'] as const,
  'weather': ['weather'] as const,
  'statistic': ['sensor', 'number', 'input_number'] as const,
  'alarm-panel': ['alarm_control_panel'] as const,
  'climate': ['climate'] as const,
  'mood': ['select', 'input_select'] as const,
  'todo': ['todo'] as const,
} as const
/** Domains a card's `entities` may be in (types not listed take any). */
export const LIST_DOMAINS = {
  'map': ['person', 'device_tracker', 'zone'] as const,
  'calendar': ['calendar'] as const,
  'coming-up': ['calendar'] as const,
  'people': ['person'] as const,
} as const
/** The most `entities` a card shows, where that's fewer than MAX_CARD_ENTITIES. */
export const MAX_ENTITIES = {
  'chart': 6,
  'image': 6,
  'climate': 6,
  'mood': 12,
} as const
