//! The command queue. Service calls only queue a command and return; a timer carries them
//! out one at a time, a request or two per step: waking the car first when it sleeps, asking
//! Tesla once an hour whether the car wants signed commands, opening a signed session with
//! the car's part that runs the command, then sending it.
use super::*;
use crate::signer::{Answer, fault_text, retryable};
use runewatt_plugin_sdk::util::base64_decode;

/// A command gives up after this long, waking included.
const JOB_MS: u64 = 150_000;
/// How long a woken car gets to come online.
const WAKE_MS: u64 = 90_000;
const MAX_QUEUE: usize = 8;
/// How long "the key isn't on the car" is believed before a command asks Tesla again.
const UNPAIRED_MS: u64 = 60_000;

#[derive(Clone)]
pub(crate) struct Job {
    vin: String,
    /// `None`: only wake the car.
    cmd: Option<Command>,
    stage: Stage,
    since: u64,
    wakes: u8,
    /// Sent again once after the car asked for that (busy, or newer session state).
    retried: bool,
    /// Moved once between the signed and the plain REST form.
    switched: bool,
}

#[derive(Clone, Copy, PartialEq)]
enum Stage {
    Start,
    Waking(u64),
    Ready,
}

enum Next {
    Done,
    Again(u64),
}

enum Sent {
    Answer(Answer),
    Other(Next),
}

/// A waiting command of the same kind is replaced (a slider moved twice), except the ones
/// that do something each time.
fn same_kind(a: Option<Command>, b: Option<Command>) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(a), Some(b)) => !a.repeats() && std::mem::discriminant(&a) == std::mem::discriminant(&b),
        _ => false,
    }
}

fn label(cmd: Option<Command>) -> &'static str {
    cmd.map_or("wake up", Command::label)
}

impl Tesla {
    pub(crate) fn enqueue(&mut self, vin: &str, cmd: Option<Command>) -> Result<()> {
        if let Some(j) = self.queue.iter_mut().skip(1).find(|j| j.vin == vin && same_kind(j.cmd, cmd)) {
            j.cmd = cmd;
        } else {
            if self.queue.len() >= MAX_QUEUE {
                bail!("Too many commands are waiting for the car. Try again in a minute.");
            }
            self.queue.push_back(Job {
                vin: vin.to_owned(),
                cmd,
                stage: Stage::Start,
                since: now(),
                wakes: 0,
                retried: false,
                switched: false,
            });
        }
        if let Some(car) = self.cars.get_mut(vin) {
            match cmd {
                Some(Command::Lock) => car.opt.lock = Some(true),
                Some(Command::Unlock) => car.opt.lock = Some(false),
                _ => {}
            }
            car.last_command("queued", label(cmd), "")?;
        }
        if self.queue.len() == 1 {
            timers::after("cmd", Duration::from_secs(1))?;
        }
        Ok(())
    }

    pub(crate) fn run_queue(&mut self) -> Result<()> {
        let Some(mut job) = self.queue.pop_front() else { return Ok(()) };
        if self.tokens.is_none() {
            self.queue.clear();
            return Ok(());
        }
        let next = if now().saturating_sub(job.since) > JOB_MS {
            Err(Error::msg("the car didn't answer in time"))
        } else {
            self.step(&mut job)
        };
        match next {
            Ok(Next::Again(ms)) => {
                self.queue.push_front(job);
                return timers::after("cmd", Duration::from_millis(ms.max(1000)));
            }
            Ok(Next::Done) => self.finished(&job, None)?,
            Err(e) => self.finished(&job, Some(e.to_string()))?,
        }
        if !self.queue.is_empty() {
            timers::after("cmd", Duration::from_secs(1))?;
        }
        self.status()
    }

    fn finished(&mut self, job: &Job, error: Option<String>) -> Result<()> {
        let Some(car) = self.cars.get_mut(&job.vin) else { return Ok(()) };
        if matches!(job.cmd, Some(Command::Lock | Command::Unlock)) {
            car.opt.lock = None;
        }
        match error {
            None => {
                if let Some(cmd) = job.cmd {
                    vehicle::apply(&mut car.data, cmd);
                }
                car.last_command("done", label(job.cmd), "")?;
                info!("{}: {} done", car.name, label(job.cmd));
                // Read the car again once the command has had its effect.
                let vin = job.vin.clone();
                self.soon(&vin, if job.cmd.is_some() { 20_000 } else { 5_000 })
            }
            Some(e) => {
                warn!("{}: {} failed: {e}", car.name, label(job.cmd));
                car.last_command("failed", label(job.cmd), &e)
            }
        }
    }

    fn step(&mut self, job: &mut Job) -> Result<Next> {
        if let Some(s) = self.wait_left() {
            return Ok(Next::Again(s * 1000));
        }
        let vin = job.vin.clone();
        let Some(car) = self.cars.get(&vin) else { bail!("the car is no longer on this account") };
        match job.stage {
            Stage::Start if car.state == "online" => {
                job.stage = Stage::Ready;
                self.ready(job)
            }
            Stage::Start => {
                // The car list may be a minute old: ask (free) before paying for a wake.
                if self.vehicle_state(&vin)? == "online" {
                    job.stage = Stage::Ready;
                    return Ok(Next::Again(1000));
                }
                if job.wakes >= 2 {
                    bail!("the car didn't stay awake");
                }
                self.wake(&vin)?;
                job.wakes += 1;
                job.stage = Stage::Waking(now());
                if let Some(car) = self.cars.get_mut(&vin) {
                    car.last_command("waking", label(job.cmd), "")?;
                }
                Ok(Next::Again(5000))
            }
            Stage::Waking(at) => {
                if self.vehicle_state(&vin)? == "online" {
                    job.stage = Stage::Ready;
                    return Ok(if job.cmd.is_none() { Next::Done } else { Next::Again(1000) });
                }
                if now().saturating_sub(at) > WAKE_MS {
                    bail!("the car didn't wake up within 90 seconds (is it out of coverage?)");
                }
                Ok(Next::Again(5000))
            }
            Stage::Ready => self.ready(job),
        }
    }

    /// The car's state from Tesla (free, doesn't wake it).
    fn vehicle_state(&mut self, vin: &str) -> Result<String> {
        let r = self.api("GET", &format!("/api/1/vehicles/{vin}"), &[], None)?;
        if !r.ok() {
            bail!("Tesla didn't say whether the car is awake (HTTP {}): {}", r.status, r.error());
        }
        let state = r.body["response"]["state"].as_str().unwrap_or("unknown").to_owned();
        if let Some(car) = self.cars.get_mut(vin)
            && car.state != state
        {
            car.state = state.clone();
            car.show()?;
        }
        Ok(state)
    }

    /// Wake the car: billed, and only ever for a command or the Wake up button.
    fn wake(&mut self, vin: &str) -> Result<()> {
        let r = self.api("POST", &format!("/api/1/vehicles/{vin}/wake_up"), &[], None)?;
        if !r.ok() {
            bail!("Tesla didn't wake the car (HTTP {}): {}", r.status, r.error());
        }
        self.bill(Bill::Wake)
    }

    fn asleep(&mut self, job: &mut Job) -> Result<Next> {
        if let Some(car) = self.cars.get_mut(&job.vin) {
            car.state = "asleep".into();
            car.sessions.clear();
            car.show()?;
        }
        job.stage = Stage::Start;
        Ok(Next::Again(1000))
    }

    fn ready(&mut self, job: &mut Job) -> Result<Next> {
        let Some(cmd) = job.cmd else { return Ok(Next::Done) };
        let vin = job.vin.clone();
        let car = &self.cars[&vin];
        // A car without the key is asked again after a minute: the owner may have just added it.
        let keep = if car.paired == Some(false) { UNPAIRED_MS } else { STATUS_MS };
        if car.signing.is_none() || now().saturating_sub(car.status_at) >= keep {
            self.fleet_status(std::slice::from_ref(&vin))?;
            return Ok(Next::Again(1000));
        }
        let signing = car.signing == Some(true);
        if let Some(car) = self.cars.get_mut(&vin) {
            car.last_command("sending", cmd.label(), "")?;
        }
        if signing { self.signed(job, cmd) } else { self.rest(job, cmd) }
    }

    fn pairing_error(&self) -> Error {
        match self.pairing_url() {
            Some(url) => Error::msg(format!(
                "the car doesn't have Runewatt's key yet: open {url} on the phone with the Tesla app, approve it, then tap the key card on the car's center console"
            )),
            None => Error::msg(
                "the car doesn't have Runewatt's key yet: enter the public domain in Settings, then add the key",
            ),
        }
    }

    fn send_signed(&mut self, job: &mut Job, message: &[u8]) -> Result<Sent> {
        let vin = job.vin.clone();
        let body = json!({ "routable_message": base64_encode(message) });
        let r = self.api("POST", &format!("/api/1/vehicles/{vin}/signed_command"), &[], Some(&body))?;
        match r.status {
            200..300 => {
                self.bill(Bill::Command)?;
                let raw = r.body["response"]
                    .as_str()
                    .and_then(base64_decode)
                    .ok_or("Tesla returned no answer from the car")?;
                Ok(Sent::Answer(signer::parse_answer(&raw).ok_or("the car's answer didn't parse")?))
            }
            408 => self.asleep(job).map(Sent::Other),
            // The car doesn't take the vehicle command protocol: the plain command instead.
            422 if !job.switched => {
                job.switched = true;
                if let Some(car) = self.cars.get_mut(&vin) {
                    car.signing = Some(false);
                    car.status_at = now();
                }
                Ok(Sent::Other(Next::Again(1000)))
            }
            s => bail!("Tesla refused the command (HTTP {s}): {}", r.error()),
        }
    }

    fn signed(&mut self, job: &mut Job, cmd: Command) -> Result<Next> {
        let vin = job.vin.clone();
        if self.cars[&vin].paired == Some(false) {
            return Err(self.pairing_error());
        }
        let domain = cmd.domain();
        if !self.cars[&vin].sessions.contains_key(&domain) {
            let (uuid, routing) = (random::<16>()?, random::<16>()?);
            let request = signer::session_request(domain, &self.key.public(), &uuid, &routing);
            let a = match self.send_signed(job, &request)? {
                Sent::Answer(a) => a,
                Sent::Other(next) => return Ok(next),
            };
            if a.fault == 3 {
                return self.unpaired(&vin);
            }
            if a.fault != 0 {
                if retryable(a.fault) && !job.retried {
                    job.retried = true;
                    return Ok(Next::Again(2000));
                }
                bail!("{}", fault_text(a.fault));
            }
            match Session::establish(&self.key, &vin, domain, &uuid, &a, now()) {
                Ok(s) => {
                    if let Some(car) = self.cars.get_mut(&vin) {
                        car.paired = Some(true);
                        car.sessions.insert(domain, s);
                    }
                    return Ok(Next::Again(1000));
                }
                Err(e) if e.contains("virtual key") => return self.unpaired(&vin),
                Err(e) => bail!("{e}"),
            }
        }
        let (uuid, routing, nonce) = (random::<16>()?, random::<16>()?, random::<12>()?);
        let signed = {
            let session =
                self.cars.get_mut(&vin).and_then(|c| c.sessions.get_mut(&domain)).ok_or("the car's session ended")?;
            session.sign(&cmd.payload(), &uuid, &routing, &nonce, now())
        };
        let a = match self.send_signed(job, &signed.message)? {
            Sent::Answer(a) => a,
            Sent::Other(next) => return Ok(next),
        };
        if !a.request_uuid.is_empty() && a.request_uuid != uuid {
            bail!("the car's answer was for another request");
        }
        if a.fault == 3 {
            return self.unpaired(&vin);
        }
        let car = self.cars.get_mut(&vin).ok_or("the car is no longer on this account")?;
        if a.fault != 0 {
            // A repeating command (honk) that may have run isn't sent twice.
            let maybe_ran = cmd.repeats() && matches!(a.fault, 2 | 11);
            if retryable(a.fault) && !job.retried && !maybe_ran {
                job.retried = true;
                let synced = car.sessions.get_mut(&domain).is_some_and(|s| s.resync(&uuid, &a, now()));
                if !synced {
                    car.sessions.remove(&domain);
                }
                return Ok(Next::Again(1000));
            }
            car.sessions.remove(&domain);
            bail!("{}", fault_text(a.fault));
        }
        if a.operation_status == 1 && !job.retried && !cmd.repeats() {
            job.retried = true;
            return Ok(Next::Again(2000));
        }
        let session = car.sessions.get(&domain).ok_or("the car's session ended")?;
        let plain = if a.response.is_some() {
            session.open(&a, &signed.request_hash).map_err(Error::msg)?
        } else {
            a.payload.clone().unwrap_or_default()
        };
        command::outcome(domain, &plain).map_err(Error::msg)?;
        Ok(Next::Done)
    }

    fn unpaired(&mut self, vin: &str) -> Result<Next> {
        if let Some(car) = self.cars.get_mut(vin) {
            car.paired = Some(false);
            car.sessions.clear();
            car.status_at = now();
        }
        self.status()?;
        Err(self.pairing_error())
    }

    fn rest(&mut self, job: &mut Job, cmd: Command) -> Result<Next> {
        let vin = job.vin.clone();
        let (name, body) = cmd.rest();
        let r = self.api("POST", &format!("/api/1/vehicles/{vin}/command/{name}"), &[], Some(&body))?;
        match r.status {
            200..300 => {
                self.bill(Bill::Command)?;
                let resp = &r.body["response"];
                if resp["result"] == true {
                    return Ok(Next::Done);
                }
                let reason = resp["reason"].as_str().unwrap_or("");
                if reason.is_empty() {
                    bail!("the car refused it");
                }
                bail!("the car said: {}", clip(reason, 120));
            }
            408 => self.asleep(job),
            // "Tesla Vehicle Command Protocol required": the signed form instead.
            403 if !job.switched && r.text.to_ascii_lowercase().contains("protocol") => {
                job.switched = true;
                if let Some(car) = self.cars.get_mut(&vin) {
                    car.signing = Some(true);
                    car.status_at = now();
                    // "No key" was read while the car took plain commands: the handshake tells now.
                    if car.paired == Some(false) {
                        car.paired = None;
                    }
                }
                Ok(Next::Again(1000))
            }
            s => bail!("Tesla refused the command (HTTP {s}): {}", r.error()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_newer_value_replaces_a_waiting_one() {
        assert!(same_kind(Some(Command::ChargeLimit(80)), Some(Command::ChargeLimit(90))));
        assert!(same_kind(Some(Command::Lock), Some(Command::Lock)));
        assert!(!same_kind(Some(Command::Lock), Some(Command::Unlock)));
        assert!(!same_kind(Some(Command::Honk), Some(Command::Honk)));
        assert!(same_kind(None, None));
        assert!(!same_kind(None, Some(Command::Flash)));
    }
}
