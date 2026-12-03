//! Bundled, offline Pocket TTS. Only packaged voice ids reach the helper; neither URLs nor
//! user-provided file paths do. One bounded child at a time, killed on timeout/cancellation.
use super::{Artifact, Attribution, Audio, Error, Info, Program, Voice, wav};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use tokio::io::AsyncWriteExt;

pub const ID: &str = "runewatt-pocket-tts";

#[derive(Clone, Deserialize, Serialize)]
pub struct BundledVoice {
    pub id: String,
    pub file: String,
    pub license: String,
    pub attribution: String,
    pub url: String,
    pub language: String,
}

pub struct Pocket {
    root: PathBuf,
    voices: Vec<BundledVoice>,
    gate: tokio::sync::Mutex<()>,
}

impl Pocket {
    pub fn discover() -> Option<Self> {
        let root = std::env::var_os("RUNEWATT_TTS_DIR")
            .map(PathBuf::from)
            .or_else(|| Some(std::env::current_exe().ok()?.parent()?.join("tts")))?;
        if !root.exists() {
            return None;
        }
        match Self::load(&root) {
            Ok(p) => Some(p),
            Err(e) => {
                tracing::error!("bundled Pocket TTS is unavailable: {e}");
                None
            }
        }
    }

    pub fn load(root: &Path) -> anyhow::Result<Self> {
        let root = root.canonicalize()?;
        let voices: Vec<BundledVoice> = serde_json::from_slice(&std::fs::read(root.join("voices.json"))?)?;
        anyhow::ensure!(!voices.is_empty(), "no bundled voices");
        for v in &voices {
            anyhow::ensure!(v.id.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'), "invalid voice id");
            anyhow::ensure!(root.join(&v.file).canonicalize()?.starts_with(&root), "voice outside bundle");
        }
        for file in ["model.yaml", "model.safetensors", "tokenizer.model", engine_name()] {
            anyhow::ensure!(root.join(file).is_file(), "missing {file}");
        }
        Ok(Self { root, voices, gate: tokio::sync::Mutex::new(()) })
    }

    pub fn info(&self) -> Info {
        Info {
            tts: vec![Program {
                about: Artifact {
                    name: "Pocket TTS".into(),
                    installed: true,
                    attribution: Attribution {
                        name: "Kyutai".into(),
                        url: "https://github.com/kyutai-labs/pocket-tts".into(),
                    },
                    description: Some("Bundled offline speech".into()),
                    ..Default::default()
                },
                voices: self
                    .voices
                    .iter()
                    .map(|v| Artifact {
                        name: v.id.clone(),
                        installed: true,
                        languages: vec![v.language.clone()],
                        description: Some(format!("{} · {}", v.attribution, v.license)),
                        attribution: Attribution { name: v.attribution.clone(), url: v.url.clone() },
                        ..Default::default()
                    })
                    .collect(),
                ..Default::default()
            }],
            ..Default::default()
        }
    }

    pub fn voices(&self) -> &[BundledVoice] {
        &self.voices
    }

    pub async fn synthesize(&self, text: &str, voice: &Voice) -> Result<Audio, Error> {
        if text.trim().is_empty() || text.len() > 4096 {
            return Err(Error::Service("speech must contain 1–4096 bytes of text".into()));
        }
        let selected = self
            .voices
            .iter()
            .find(|v| voice.name.as_deref().unwrap_or("alba") == v.id)
            .ok_or_else(|| Error::Service("unknown bundled voice".into()))?;
        if voice.language.as_deref().is_some_and(|l| l != "en" && !l.starts_with("en-")) {
            return Err(Error::Service("the bundled model speaks English".into()));
        }
        // Fail promptly instead of creating an unbounded queue of speech processes.
        let _guard =
            self.gate.try_lock().map_err(|_| Error::Service("Pocket TTS is busy; try again shortly".into()))?;
        let work = async {
            let output = tempfile::tempdir()?;
            let audio_file = output.path().join("speech.wav");
            let mut command = tokio::process::Command::new(self.root.join(engine_name()));
            command
                .current_dir(&self.root)
                .args(["generate", "--config", "model.yaml", "--voice", &selected.file, "--text", "-", "--quiet"])
                .arg("--output-path")
                .arg(&audio_file)
                .env("HF_HUB_OFFLINE", "1")
                .stdin(Stdio::piped())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .kill_on_drop(true);
            #[cfg(windows)]
            command.creation_flags(0x08000000); // CREATE_NO_WINDOW
            let mut child = command.spawn()?;
            let mut input = child.stdin.take().unwrap();
            input.write_all(text.as_bytes()).await?;
            drop(input);
            if !child.wait().await?.success() {
                return Err(Error::Service("Pocket TTS could not generate speech".into()));
            }
            // A seekable output gives a complete WAV header on every platform. Upstream's
            // stdout handling can misidentify Windows pipes as seekable.
            if tokio::fs::metadata(&audio_file).await?.len() > super::MAX_AUDIO as u64 {
                return Err(Error::Service("speech exceeded the audio limit".into()));
            }
            let bytes = tokio::fs::read(&audio_file).await?;
            let audio =
                wav::decode(&bytes).ok_or_else(|| Error::Service("Pocket TTS returned invalid audio".into()))?;
            if audio.width != 2 || audio.channels != 1 || audio.rate != 24000 || audio.samples.is_empty() {
                return Err(Error::Service("Pocket TTS returned an unsupported audio format".into()));
            }
            Ok(audio)
        };
        tokio::time::timeout(super::ANSWER_FOR, work).await.map_err(|_| Error::TimedOut)?
    }
}

fn engine_name() -> &'static str {
    if cfg!(windows) { "pocket-tts.exe" } else { "pocket-tts" }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(root: &Path) {
        for file in ["model.yaml", "model.safetensors", "tokenizer.model", "alba.safetensors", engine_name()] {
            std::fs::write(root.join(file), b"fixture").unwrap();
        }
        std::fs::write(
            root.join("voices.json"),
            serde_json::json!([{
                "id":"alba", "file":"alba.safetensors", "license":"CC-BY-4.0",
                "attribution":"Alba MacKenna", "url":"https://huggingface.co/kyutai/tts-voices", "language":"en"
            }])
            .to_string(),
        )
        .unwrap();
    }

    #[tokio::test]
    async fn rejects_unlisted_voices_languages_and_overlapping_work_before_spawning() {
        let dir = tempfile::tempdir().unwrap();
        fixture(dir.path());
        let pocket = Pocket::load(dir.path()).unwrap();
        for name in ["https://example.com/voice", "../secret", "missing"] {
            assert!(
                pocket.synthesize("hello", &Voice { name: Some(name.into()), ..Default::default() }).await.is_err()
            );
        }
        assert!(
            pocket.synthesize("hello", &Voice { language: Some("fr".into()), ..Default::default() }).await.is_err()
        );
        assert!(pocket.synthesize(&"a".repeat(4097), &Voice::default()).await.is_err());
        let _guard = pocket.gate.lock().await;
        assert!(pocket.synthesize("hello", &Voice::default()).await.unwrap_err().to_string().contains("busy"));
    }

    #[test]
    fn requires_complete_bundle_and_preserves_voice_credits() {
        let dir = tempfile::tempdir().unwrap();
        assert!(Pocket::load(dir.path()).is_err());
        fixture(dir.path());
        let pocket = Pocket::load(dir.path()).unwrap();
        assert_eq!(pocket.info().tts[0].voices[0].attribution.name, "Alba MacKenna");
        std::fs::remove_file(dir.path().join("model.safetensors")).unwrap();
        assert!(Pocket::load(dir.path()).is_err());
    }

    #[tokio::test]
    #[ignore = "requires the packaged Pocket TTS engine and assets in RUNEWATT_TTS_DIR"]
    async fn packaged_engine_produces_real_audio() {
        let pocket = Pocket::discover().expect("complete bundle");
        let audio = pocket.synthesize("The kitchen lights are off.", &Voice::default()).await.unwrap();
        assert_eq!((audio.rate, audio.width, audio.channels), (24000, 2, 1));
        assert!(audio.samples.len() > 24000);
        assert!(audio.samples.iter().any(|&b| b != 0));
    }
}
