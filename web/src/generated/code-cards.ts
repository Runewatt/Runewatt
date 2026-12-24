// Written by crates/runewatt-pkg/src/web_rules.rs from the server's own constants. Don't edit:
// change the constant in Rust and run `cargo test -p runewatt-pkg web_rules`.

// code_card.rs
export const MAX_SOURCE = 65536
export const MAX_GRANTS = 32
export const DEFAULT_HEIGHT = 2
export const MAX_CONFIG = 4096
export const KEYS = ['id', 'name', 'source', 'reads', 'calls', 'height'] as const
export const INDIRECT_DOMAINS = ['automation', 'script', 'scene', 'input_button', 'notify', 'tts', 'conversation', 'assist_satellite', 'mqtt', 'rest_command', 'shell_command', 'downloader', 'python_script', 'pyscript', 'webhook'] as const
export const INDIRECT_SERVICES = ['media_player.play_media', 'media_player.join', 'remote.send_command', 'remote.learn_command', 'calendar.create_event', 'todo.add_item', 'todo.update_item', 'update.install'] as const
