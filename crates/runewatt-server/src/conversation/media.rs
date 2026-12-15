//! Media by voice: "pause the music", "next song", "turn it up", "set the volume to 30",
//! "what's playing". And three facts: the time, the date and the weather.
//!
//! Which player: the one named, else those in the area said or the one the request comes from.
//! Without a name, it's the players that are playing ("pause" pauses what plays, "resume" what's
//! paused). A request from a room where nothing plays reaches the rest of the house, so "pause"
//! said in the kitchen stops the music in the den. Pausing everything is fine; skipping or
//! changing the volume on several players, with no room to go by, asks which room.

use super::*;
use chrono::Utc;

/// How much "turn it up" changes the volume, of 1.
const VOLUME_STEP: f64 = 0.1;

impl Intent {
    pub(super) fn is_media(self) -> bool {
        matches!(
            self,
            Intent::MediaPause
                | Intent::MediaResume
                | Intent::MediaNext
                | Intent::MediaPrevious
                | Intent::VolumeSet
                | Intent::VolumeUp
                | Intent::VolumeDown
                | Intent::NowPlaying
        )
    }

    pub(super) fn is_fact(self) -> bool {
        matches!(self, Intent::GetTime | Intent::GetDate | Intent::GetWeather)
    }

    fn is_volume(self) -> bool {
        matches!(self, Intent::VolumeSet | Intent::VolumeUp | Intent::VolumeDown)
    }
}

impl Agent {
    /// Pause, resume, skip, change the volume or say what plays. `Err` when a name was said that
    /// isn't a media player, so another sentence may match.
    pub(super) async fn media(
        &self,
        lang: &Language,
        intent: Intent,
        fills: &[(String, Fill)],
        req: &Request,
        names: &Names,
    ) -> Result<Reply, Box<Reply>> {
        let (mut named, mut said_area, mut number) = (None, None, None);
        for (_, f) in fills {
            match f {
                Fill::Entities(ids, said) => named = Some((ids, said.as_str())),
                Fill::Area(id, name) => said_area = Some((id.clone(), name.clone())),
                Fill::Number(n) => number = Some(*n),
                _ => {}
            }
        }
        let readable = |id: &str| req.scopes.as_ref().is_none_or(|s| s.can_read_entity(id));
        let player = |i: usize| names.ents[i].domain == "media_player" && readable(&names.ents[i].id);
        let state_of = |i: usize| self.runewatt.states.get_str(&names.ents[i].id).map(|s| s.state.clone());
        let in_area =
            |i: usize, a: Option<&(String, String)>| a.is_none_or(|(a, _)| names.ents[i].area.as_ref() == Some(a));
        // What it acts on when no player is named: what plays, or for "resume" what's paused.
        let wanted = |i: usize| {
            let s = state_of(i).unwrap_or_default();
            match intent {
                Intent::MediaResume => s == "paused",
                _ => s == "playing",
            }
        };
        // The volume of a player that's on but not playing can change too.
        let on =
            |i: usize| !matches!(state_of(i).as_deref(), None | Some("off" | "unavailable" | "unknown" | "standby"));
        let (targets, area) = if let Some((ids, said)) = named {
            let targets: Vec<usize> =
                ids.iter().copied().filter(|&i| player(i) && in_area(i, said_area.as_ref())).collect();
            if targets.is_empty() {
                return Err(Box::new(Reply::error(
                    lang,
                    "no_valid_targets",
                    lang.say("no_targets", &[("what", said)]),
                )));
            }
            (targets, said_area)
        } else {
            let from = req
                .area
                .as_ref()
                .and_then(|id| self.runewatt.registries.areas.get(id).map(|a| (a.area_id.clone(), a.name.clone())));
            let pick = |a: Option<&(String, String)>| {
                let mut t: Vec<usize> = (0..names.ents.len()).filter(|&i| player(i) && in_area(i, a)).collect();
                let playing: Vec<usize> = t.iter().copied().filter(|&i| wanted(i)).collect();
                if !playing.is_empty() || !intent.is_volume() {
                    return playing;
                }
                t.retain(|&i| on(i));
                t
            };
            let mut area = said_area.clone().or(from.clone());
            let mut targets = pick(area.as_ref());
            if targets.is_empty() && said_area.is_none() && from.is_some() {
                area = None;
                targets = pick(None);
            }
            if targets.is_empty() {
                let any = (0..names.ents.len()).any(|i| player(i) && in_area(i, said_area.as_ref()));
                let speech = match (&said_area, any) {
                    (Some((_, name)), false) => lang.say("no_players_in", &[("area", name)]),
                    (None, false) => lang.say("no_players", &[]),
                    _ if intent == Intent::MediaResume => lang.say("nothing_paused", &[]),
                    _ => lang.say("nothing_playing", &[]),
                };
                return Ok(Reply::error(lang, "no_valid_targets", speech));
            }
            if targets.len() > 1 && area.is_none() && intent != Intent::MediaPause {
                return Ok(Reply::error(lang, "no_valid_targets", lang.say("need_area", &[])));
            }
            (targets, area)
        };
        let done = |speech: String, outcome: Outcome, success, failed| Reply {
            speech,
            outcome,
            language: lang.code.clone(),
            success,
            failed,
            conversation_id: None,
        };
        let pair = |i: usize| (names.ents[i].id.clone(), names.ents[i].name.clone());
        if intent == Intent::NowPlaying {
            let i = targets[0];
            let attrs =
                self.runewatt.states.get_str(&names.ents[i].id).map(|s| s.attributes.clone()).unwrap_or_default();
            let text = |k: &str| attrs.get(k).and_then(Value::as_str).filter(|s| !s.trim().is_empty()).map(str::trim);
            let name = names.ents[i].name.as_str();
            let title = text("media_title");
            let artist = text("media_artist").or_else(|| text("media_series_title"));
            let speech = match (title, artist) {
                (Some(title), Some(artist)) => {
                    lang.say("now_playing", &[("name", name), ("title", title), ("artist", artist)])
                }
                (Some(title), None) => lang.say("now_playing_title", &[("name", name), ("title", title)]),
                _ => lang.say("now_playing_unknown", &[("name", name)]),
            };
            return Ok(done(speech, Outcome::QueryAnswer, vec![pair(i)], vec![]));
        }
        let what = match (&targets[..], &area) {
            ([one], _) => names.ents[*one].name.clone(),
            (_, Some((_, name))) => lang.fill("what_music_area", &[("area", name)]),
            _ => lang.fill("what_music", &[]),
        };
        let mut calls = Vec::with_capacity(targets.len());
        let mut level = None;
        for &i in &targets {
            let mut data = Map::from_iter([("entity_id".to_string(), json!(names.ents[i].id))]);
            let service = match intent {
                Intent::MediaPause => "media_pause",
                Intent::MediaResume => "media_play",
                Intent::MediaNext => "media_next_track",
                Intent::MediaPrevious => "media_previous_track",
                _ => {
                    let now = self
                        .runewatt
                        .states
                        .get_str(&names.ents[i].id)
                        .and_then(|s| s.attributes.get("volume_level").and_then(Value::as_f64));
                    let to = match (intent, now) {
                        (Intent::VolumeSet, _) => number.unwrap_or_default() / 100.0,
                        (Intent::VolumeUp, Some(v)) => v + VOLUME_STEP,
                        (Intent::VolumeDown, Some(v)) => v - VOLUME_STEP,
                        _ => {
                            let speech = lang.say("volume_unknown", &[("what", &names.ents[i].name)]);
                            return Ok(Reply::error(lang, "failed_to_handle", speech));
                        }
                    };
                    let to = (to.clamp(0.0, 1.0) * 100.0).round() / 100.0;
                    level.get_or_insert(to);
                    data.insert("volume_level".into(), json!(to));
                    "volume_set"
                }
            };
            calls.push((i, service, data));
        }
        if let Some(scopes) = &req.scopes {
            let refused = calls.iter().any(|(_, s, data)| {
                runewatt_api::rest::check_service_call(&self.runewatt, scopes, "media_player", s, data, None).is_err()
            });
            if refused {
                return Ok(Reply::error(lang, "failed_to_handle", lang.say("not_allowed", &[("what", &what)])));
            }
        }
        let runs = calls.into_iter().map(|(i, s, data)| async move {
            let r = self.runewatt.services.call("media_player", s, data, None, req.context.clone(), false).await;
            if let Err(e) = &r {
                tracing::info!(entity = %names.ents[i].id, "voice: media_player.{s} failed: {e}");
            }
            (i, r.is_ok())
        });
        let (mut success, mut failed) = (vec![], vec![]);
        for (i, ok) in join_all(runs).await {
            if ok { success.push(pair(i)) } else { failed.push(pair(i)) }
        }
        if success.is_empty() {
            return Ok(Reply::error(lang, "failed_to_handle", lang.say("failed", &[("what", &what)])));
        }
        let percent = level.map(|l| number_text((l * 100.0).round())).unwrap_or_default();
        let key =
            if targets.len() == 1 { intent.answer_key().to_owned() } else { format!("{}_many", intent.answer_key()) };
        let speech = lang.say(&key, &[("what", &what), ("number", &percent)]);
        Ok(done(speech, Outcome::ActionDone, success, failed))
    }

    /// The time, the date, or the weather outside.
    pub(super) fn fact(&self, lang: &Language, intent: Intent, req: &Request, names: &Names) -> Reply {
        let answer = |speech: String, success| Reply {
            speech,
            outcome: Outcome::QueryAnswer,
            language: lang.code.clone(),
            success,
            failed: vec![],
            conversation_id: None,
        };
        if intent != Intent::GetWeather {
            let (tz, us) = {
                let c = self.runewatt.config.read();
                (c.time_zone.parse().unwrap_or(chrono_tz::UTC), c.unit_system == "us_customary")
            };
            let now = Utc::now().with_timezone::<chrono_tz::Tz>(&tz);
            // English month and day names: the only sentence file so far.
            let (key, arg, said) = match (intent, us) {
                (Intent::GetTime, true) => ("get_time", "time", now.format("%-I:%M %p")),
                (Intent::GetTime, false) => ("get_time", "time", now.format("%H:%M")),
                (_, true) => ("get_date", "date", now.format("%A, %B %-d")),
                (_, false) => ("get_date", "date", now.format("%A %-d %B")),
            };
            return answer(lang.say(key, &[(arg, &said.to_string())]), vec![]);
        }
        let readable = |id: &str| req.scopes.as_ref().is_none_or(|s| s.can_read_entity(id));
        let weather = names
            .ents
            .iter()
            .filter(|e| e.domain == "weather" && readable(&e.id))
            .filter_map(|e| Some((e, self.runewatt.states.get_str(&e.id)?)))
            .filter(|(_, s)| !matches!(s.state.as_str(), "unavailable" | "unknown"))
            .min_by(|a, b| a.0.id.cmp(&b.0.id));
        let Some((e, s)) = weather else {
            return Reply::error(lang, "no_valid_targets", lang.say("no_weather", &[]));
        };
        let key = format!("condition_{}", s.state.replace('-', "_"));
        let condition =
            if lang.answers.contains_key(&key) { lang.fill(&key, &[]) } else { s.state.replace(['-', '_'], " ") };
        let temperature = s.attributes.get("temperature").and_then(Value::as_f64);
        let speech = match temperature {
            Some(t) => lang.say("get_weather", &[("condition", &condition), ("temperature", &number_text(t.round()))]),
            None => lang.say("weather_condition", &[("condition", &condition)]),
        };
        answer(speech, vec![(e.id.clone(), e.name.clone())])
    }
}
