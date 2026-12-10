//! A simulated Daikin BRP069 Wi-Fi adapter's local HTTP API: `/common/basic_info`,
//! `/aircon/get_model_info`, `get_control_info`, `get_sensor_info`, `get_day_power_ex` and
//! `set_control_info`, which (like the real adapter) refuses a change unless every field is
//! given; and its answer to the discovery broadcast with [`Daikin::discovery`].

use runewatt_lan::{FakeHttp, Req, Resp};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

pub struct State {
    pub name: String,
    pub mac: String,
    pub pow: String,
    pub mode: String,
    pub stemp: String,
    pub f_rate: String,
    pub f_dir: String,
    /// The target each mode remembers (`dt1`..`dt7`).
    pub remembered: BTreeMap<String, String>,
    pub inside: f64,
    pub outside: f64,
    pub compressor: u32,
    /// Today's heating energy per hour, in tenths of a kWh.
    pub heat_hours: Vec<u32>,
    pub offline: bool,
    pub requests: Vec<String>,
    pub sets: Vec<String>,
}

#[derive(Clone)]
pub struct Daikin(pub Arc<Mutex<State>>);

fn enc(s: &str) -> String {
    s.bytes().map(|b| format!("%{b:02x}")).collect()
}

impl Daikin {
    pub fn new() -> Self {
        let remembered = [("1", "25.0"), ("2", "M"), ("3", "24.0"), ("4", "21.0"), ("7", "25.0")]
            .into_iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        Daikin(Arc::new(Mutex::new(State {
            name: "Living room".into(),
            mac: "A0B1C2D3E4F5".into(),
            pow: "1".into(),
            mode: "4".into(),
            stemp: "21.0".into(),
            f_rate: "A".into(),
            f_dir: "0".into(),
            remembered,
            inside: 20.5,
            outside: 6.0,
            compressor: 34,
            heat_hours: vec![0, 0, 0, 0, 0, 0, 3, 4, 2, 1],
            offline: false,
            requests: vec![],
            sets: vec![],
        })))
    }

    pub fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.0.lock().unwrap()
    }

    fn basic_info(s: &State) -> String {
        format!(
            "ret=OK,type=aircon,reg=eu,dst=1,ver=1_14_68,rev=C3FF8A6,pow={},err=0,location=0,name={},icon=0,method=home only,port=30050,id=,pw=,lpw_flag=0,adp_kind=3,pv=3.40,cpv=3,cpv_minor=40,led=1,en_setzone=1,mac={},adp_mode=run,en_hol=0,grp_name=,en_grp=0",
            s.pow,
            enc(&s.name),
            s.mac
        )
    }

    /// Answers `DAIKIN_UDP/common/basic_info` with the adapter's `basic_info`.
    pub fn discovery(&self) -> impl FnMut(&[u8]) -> Vec<Vec<u8>> + Send + 'static {
        let me = self.clone();
        move |d: &[u8]| {
            let s = me.state();
            if s.offline || d != b"DAIKIN_UDP/common/basic_info" {
                return vec![];
            }
            vec![Self::basic_info(&s).into_bytes()]
        }
    }
}

impl Default for Daikin {
    fn default() -> Self {
        Self::new()
    }
}

impl FakeHttp for Daikin {
    fn handle(&mut self, r: &Req) -> Resp {
        let mut s = self.0.lock().unwrap();
        s.requests.push(r.path.clone());
        if s.offline {
            return Resp::text(503, "offline");
        }
        let body = match r.path.as_str() {
            "/common/basic_info" => Self::basic_info(&s),
            "/aircon/get_model_info" => {
                "ret=OK,model=0000,type=N,pv=3.40,cpv=3,cpv_minor=40,mid=NA,humd=0,s_humd=0,acled=0,land=0,elec=1,temp=1,temp_rng=0,m_dtct=1,ac_dst=--,disp_dry=0,dmnd=1,en_scdltmr=1,en_frate=1,en_fdir=1,s_fdir=3,en_rtemp_a=0,en_spmode=7,en_ipw_sep=1,en_mompow=0".into()
            }
            "/aircon/get_control_info" => {
                let dt = |m: &str| s.remembered.get(m).cloned().unwrap_or_else(|| "--".into());
                format!(
                    "ret=OK,pow={},mode={},adv=,stemp={},shum=0,dt1={},dt2={},dt3={},dt4={},dt5={},dt7={},dh1=AUTO,dh2=50,dh3=0,dh4=0,dh5=0,dh7=AUTO,dhh=50,b_mode={},b_stemp={},b_shum=0,alert=255,f_rate={},b_f_rate={},dfr1=5,dfr2=5,dfr3=5,dfr4=5,dfr5=5,dfr6=5,dfr7=5,dfrh=5,f_dir={},b_f_dir={},dfd1=0,dfd2=0,dfd3=0,dfd4=0,dfd5=0,dfd6=0,dfd7=0,dfdh=0",
                    s.pow, s.mode, s.stemp, dt("1"), dt("2"), dt("3"), dt("4"), dt("4"), dt("7"), s.mode, s.stemp, s.f_rate, s.f_rate, s.f_dir, s.f_dir
                )
            }
            "/aircon/get_sensor_info" => format!(
                "ret=OK,htemp={:.1},hhum=-,otemp={:.1},err=0,cmpfreq={}",
                s.inside,
                s.outside,
                if s.pow == "1" { s.compressor } else { 0 }
            ),
            "/aircon/get_day_power_ex" => {
                let mut hours = s.heat_hours.clone();
                hours.resize(24, 0);
                let join = |v: &[u32]| v.iter().map(u32::to_string).collect::<Vec<_>>().join("/");
                format!("ret=OK,curr_day_heat={},prev_1day_heat={},curr_day_cool={},prev_1day_cool={}", join(&hours), join(&[0; 24]), join(&[0; 24]), join(&[0; 24]))
            }
            "/aircon/set_control_info" => {
                let fields = ["pow", "mode", "stemp", "shum", "f_rate", "f_dir"];
                if fields.iter().any(|f| r.q(f).is_none()) {
                    return Resp::text(200, "ret=PARAM NG,adv=");
                }
                let q = |f: &str| r.q(f).unwrap_or_default().to_string();
                s.sets.push(fields.iter().map(|f| format!("{f}={}", q(f))).collect::<Vec<_>>().join("&"));
                (s.pow, s.mode, s.stemp, s.f_rate, s.f_dir) = (q("pow"), q("mode"), q("stemp"), q("f_rate"), q("f_dir"));
                let (m, t) = (s.mode.clone(), s.stemp.clone());
                s.remembered.insert(m, t);
                "ret=OK,adv=".into()
            }
            _ => return Resp::not_found(),
        };
        Resp::text(200, &body)
    }
}
