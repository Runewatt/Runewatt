//! When a spoken command starts and ends, from its sound alone. A satellite streams its
//! microphone after the wake word until it's told the command was heard, so Runewatt decides
//! when speech has stopped. The timings are HA's voice command segmenter's: 0.3 s of speech
//! starts a command, 0.7 s of silence ends it once it's a second long, and 15 s is the most.
//!
//! Speech is told from silence by loudness: a 10 ms frame is speech when it's well above the
//! room's own noise. The noise starts low (audio comes right after the wake word, while someone
//! speaks), follows quiet frames quickly and loud ones slowly, so a noisy room stops counting as
//! speech within a second or so. That's enough for a microphone near the speaker; it isn't a
//! speech model.

/// 16 kHz, 16-bit mono: 10 ms frames.
const RATE: usize = 16_000;
const FRAME: usize = RATE / 100;
const SPEECH_FRAMES: usize = 30;
const SILENCE_FRAMES: usize = 70;
const COMMAND_FRAMES: usize = 100;
/// Silence before a command starts that forgets the speech heard so far.
const RESET_FRAMES: usize = 100;
const MAX_FRAMES: usize = 1500;
/// The quietest a frame can be and be speech (RMS of 16-bit samples), and how far above the
/// noise it must be.
const MIN_LOUD: f32 = 300.0;
const ABOVE_NOISE: f32 = 3.0;

/// What a chunk of audio changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Heard {
    /// Nothing new.
    Nothing,
    /// The command started, this far in (ms).
    Started(u64),
    /// The command ended, this far in (ms).
    Ended(u64),
    /// It went on too long, or no command came: stop listening.
    TimedOut(u64),
}

pub struct Segmenter {
    /// Bytes not yet a whole frame.
    rest: Vec<u8>,
    frames: usize,
    noise: f32,
    speech: usize,
    silence: usize,
    started_at: Option<usize>,
    done: bool,
}

impl Default for Segmenter {
    fn default() -> Self {
        Segmenter {
            rest: Vec::new(),
            frames: 0,
            noise: MIN_LOUD / ABOVE_NOISE,
            speech: 0,
            silence: 0,
            started_at: None,
            done: false,
        }
    }
}

impl Segmenter {
    /// Whether a command has started.
    pub fn started(&self) -> bool {
        self.started_at.is_some()
    }

    /// Take a chunk of 16 kHz, 16-bit mono audio: the changes it makes, in order (a long chunk
    /// can both start and end a command). After `Ended` or `TimedOut` it hears nothing more.
    pub fn feed(&mut self, chunk: &[u8]) -> Vec<Heard> {
        self.rest.extend_from_slice(chunk);
        let whole = self.rest.len() / (FRAME * 2) * (FRAME * 2);
        let frames: Vec<u8> = self.rest.drain(..whole).collect();
        frames.as_chunks::<{ FRAME * 2 }>().0.iter().map(|f| self.frame(f)).filter(|h| *h != Heard::Nothing).collect()
    }

    fn ms(&self) -> u64 {
        (self.frames * 10) as u64
    }

    fn frame(&mut self, frame: &[u8]) -> Heard {
        if self.done {
            return Heard::Nothing;
        }
        self.frames += 1;
        let (samples, _) = frame.as_chunks::<2>();
        let rms = (samples.iter().map(|s| (i16::from_le_bytes(*s) as f32).powi(2)).sum::<f32>() / FRAME as f32).sqrt();
        let loud = rms > MIN_LOUD.max(self.noise * ABOVE_NOISE);
        let follow = if loud { 0.0005 } else { 0.1 };
        self.noise += (rms - self.noise) * follow;
        if self.frames >= MAX_FRAMES {
            self.done = true;
            return Heard::TimedOut(self.ms());
        }
        match self.started_at {
            None => {
                if loud {
                    self.speech += 1;
                    self.silence = 0;
                    if self.speech >= SPEECH_FRAMES {
                        self.started_at = Some(self.frames - self.speech);
                        return Heard::Started(self.ms());
                    }
                } else {
                    self.silence += 1;
                    if self.silence >= RESET_FRAMES {
                        self.speech = 0;
                    }
                }
            }
            Some(at) => {
                if loud {
                    self.silence = 0;
                } else {
                    self.silence += 1;
                    if self.silence >= SILENCE_FRAMES && self.frames - at >= COMMAND_FRAMES {
                        self.done = true;
                        return Heard::Ended(self.ms());
                    }
                }
            }
        }
        Heard::Nothing
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `ms` of a tone (loud) or of quiet room noise.
    fn sound(ms: usize, loud: bool) -> Vec<u8> {
        (0..ms * RATE / 1000)
            .flat_map(|i| {
                let v = if loud { ((i as f32 * 0.07).sin() * 6000.0) as i16 } else { ((i * 7919 % 61) as i16) - 30 };
                v.to_le_bytes()
            })
            .collect()
    }

    fn heard(s: &mut Segmenter, chunks: &[u8]) -> Vec<Heard> {
        chunks.chunks(2048).flat_map(|c| s.feed(c)).collect()
    }

    #[test]
    fn a_command_starts_with_speech_and_ends_with_silence() {
        let mut s = Segmenter::default();
        let mut audio = sound(500, false);
        audio.extend(sound(1500, true));
        audio.extend(sound(1000, false));
        let h = heard(&mut s, &audio);
        assert_eq!(h.len(), 2, "{h:?}");
        let Heard::Started(at) = h[0] else { panic!("{h:?}") };
        assert!((780..=860).contains(&at), "starts 0.3 s into speech: {at}");
        let Heard::Ended(at) = h[1] else { panic!("{h:?}") };
        assert!((2650..=2750).contains(&at), "ends 0.7 s into silence: {at}");
        assert!(s.feed(&sound(100, true)).is_empty(), "nothing after the end");

        // All in one chunk, as a client sending big frames would: both are heard.
        let mut s = Segmenter::default();
        let h = s.feed(&audio);
        assert!(matches!(h[..], [Heard::Started(_), Heard::Ended(_)]), "{h:?}");
    }

    #[test]
    fn short_pauses_and_clicks_dont_end_or_start_a_command() {
        let mut s = Segmenter::default();
        // A click is too short to start one.
        let mut audio = sound(300, false);
        audio.extend(sound(100, true));
        audio.extend(sound(1200, false));
        assert!(heard(&mut s, &audio).is_empty());
        assert!(!s.started());
        // A pause mid-command doesn't end it.
        let mut audio = sound(600, true);
        audio.extend(sound(400, false));
        audio.extend(sound(600, true));
        let h = heard(&mut s, &audio);
        assert!(matches!(h[..], [Heard::Started(_)]), "{h:?}");
    }

    #[test]
    fn a_steady_hum_stops_counting_as_speech() {
        let mut s = Segmenter::default();
        let hum: Vec<u8> =
            (0..10 * RATE).flat_map(|i| (((i as f32 * 0.02).sin() * 700.0) as i16).to_le_bytes()).collect();
        let h = heard(&mut s, &hum);
        assert!(matches!(h[..], [Heard::Started(_), Heard::Ended(at)] if at < 5000), "{h:?}");
    }

    #[test]
    fn it_gives_up_after_fifteen_seconds() {
        let mut s = Segmenter::default();
        let talk: Vec<u8> = (0..32).flat_map(|_| [sound(400, true), sound(100, false)].concat()).collect();
        let h = heard(&mut s, &talk);
        assert!(matches!(h[..], [Heard::Started(_), Heard::TimedOut(15_000)]), "{h:?}");
        let mut quiet = Segmenter::default();
        assert_eq!(heard(&mut quiet, &sound(16_000, false)), [Heard::TimedOut(15_000)]);
    }
}
