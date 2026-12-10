//! The built-in code catalog: remotes from Flipper-IRDB (CC0), one per line of
//! `catalog/flipper-irdb.txt` as `category/brand|model|name=code;...`, made by
//! `scripts/ir-catalog.py`. A code is a protocol letter and `address.command` in hex.

use crate::codes::same;

const DATA: &str = include_str!("../catalog/flipper-irdb.txt");

/// Protocol letters the catalog uses.
const PROTOCOLS: &[(char, &str)] = &[
    ('N', "NEC"),
    ('X', "NECext"),
    ('4', "NEC42"),
    ('E', "NEC42ext"),
    ('S', "Samsung32"),
    ('Y', "SIRC"),
    ('F', "SIRC15"),
    ('T', "SIRC20"),
    ('5', "RC5"),
    ('Z', "RC5X"),
    ('6', "RC6"),
    ('R', "RCA"),
    ('K', "Kaseikyo"),
    ('P', "Pioneer"),
];

/// One remote in the catalog.
#[derive(Debug, Clone, PartialEq)]
pub struct Remote {
    /// `category/brand/model`, as in Flipper-IRDB.
    pub id: String,
    pub category: String,
    pub brand: String,
    pub model: String,
    body: &'static str,
}

impl Remote {
    fn from_line(line: &'static str) -> Option<Remote> {
        let mut parts = line.splitn(3, '|');
        let (place, model, body) = (parts.next()?, parts.next()?, parts.next()?);
        let mut segments = place.split('/');
        let category = segments.next()?.to_string();
        let brand = segments.next().unwrap_or_default().to_string();
        Some(Remote { id: format!("{place}/{model}"), category, brand, model: model.to_string(), body })
    }

    /// What people would call it: the model file's name with spaces.
    pub fn title(&self) -> String {
        words(&self.model)
    }

    /// The kind of device, in the singular ("TV", "Soundbar").
    pub fn kind(&self) -> String {
        match self.category.as_str() {
            "TVs" => "TV".into(),
            "ACs" => "Air conditioner".into(),
            "Audio_and_Video_Receivers" => "Receiver".into(),
            "SoundBars" => "Soundbar".into(),
            "Blu-Ray" => "Blu-ray player".into(),
            "LED_Lighting" => "Lights".into(),
            "DVB-T" => "TV receiver".into(),
            "Miscellaneous" => "Other".into(),
            c => {
                let w = words(c);
                w.strip_suffix('s').map(str::to_string).unwrap_or(w)
            }
        }
    }

    /// Command names and their codes, written the way [`runewatt_ir::Signal::parse`] reads them.
    pub fn commands(&self) -> Vec<(String, String)> {
        self.body
            .split(';')
            .filter_map(|c| {
                let (name, code) = c.split_once('=')?;
                Some((name.to_string(), code_text(code)?))
            })
            .collect()
    }

    /// The command most likely to be its power button.
    pub fn power(&self) -> Option<(String, String)> {
        let all = self.commands();
        let norm = |s: &str| s.to_ascii_lowercase().replace([' ', '-', '_'], "");
        let rank = |name: &str| match norm(name).as_str() {
            "power" | "powertoggle" | "onoff" | "pwr" => 0,
            "poweron" | "on" => 1,
            n if n.contains("power") => 2,
            "standby" => 3,
            _ => 9,
        };
        all.into_iter().filter(|(n, _)| rank(n) < 9).min_by_key(|(n, _)| rank(n))
    }

    fn haystack(&self) -> String {
        format!("{} {} {} {}", self.category, self.kind(), self.brand, self.model)
            .to_ascii_lowercase()
            .replace(['_', '-', '/'], " ")
    }
}

fn words(s: &str) -> String {
    s.replace('_', " ")
}

/// `N20.2` as `NEC:0x20:0x2`.
fn code_text(code: &str) -> Option<String> {
    let mut chars = code.chars();
    let letter = chars.next()?;
    let (_, protocol) = PROTOCOLS.iter().find(|(l, _)| *l == letter)?;
    let (address, command) = chars.as_str().split_once('.')?;
    Some(format!("{protocol}:0x{address}:0x{command}"))
}

/// Every remote, in catalog order.
pub fn all() -> impl Iterator<Item = Remote> {
    DATA.lines().filter(|l| !l.starts_with('#') && !l.trim().is_empty()).filter_map(Remote::from_line)
}

/// Remotes matching every word of `query` (brand, model, kind of device), best first:
/// those whose brand is one of the words, then by brand and model. Returns the total too.
pub fn search(query: &str, limit: usize) -> (Vec<Remote>, usize) {
    let words: Vec<String> = query
        .to_ascii_lowercase()
        .split(|c: char| c.is_whitespace() || c == ',')
        .filter(|w| !w.is_empty())
        .map(|w| w.trim_end_matches('s').to_string())
        .filter(|w| !w.is_empty())
        .collect();
    let mut found: Vec<(bool, Remote)> = all()
        .filter_map(|r| {
            let hay = r.haystack();
            words.iter().all(|w| hay.contains(w.as_str())).then(|| {
                let brand = r.brand.to_ascii_lowercase();
                (!words.iter().any(|w| brand.trim_end_matches('s') == w), r)
            })
        })
        .collect();
    found.sort_by(|(a, x), (b, y)| a.cmp(b).then_with(|| x.brand.cmp(&y.brand)).then_with(|| x.model.cmp(&y.model)));
    let total = found.len();
    (found.into_iter().take(limit).map(|(_, r)| r).collect(), total)
}

/// A remote by id (or by its title, if only one has it).
pub fn get(id: &str) -> Option<Remote> {
    let id = id.trim();
    all().find(|r| r.id == id).or_else(|| {
        let mut titled = all().filter(|r| same(&r.title(), id));
        let first = titled.next()?;
        titled.next().is_none().then_some(first)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use runewatt_ir::Signal;

    #[test]
    fn every_code_in_the_catalog_encodes() {
        let mut n = 0;
        for r in all() {
            let commands = r.commands();
            assert!(!commands.is_empty(), "{}", r.id);
            for (name, code) in commands {
                Signal::parse(&code).unwrap_or_else(|e| panic!("{} {name} {code}: {e}", r.id));
                n += 1;
            }
        }
        assert!(n > 20_000, "{n}");
        assert!(all().count() > 1000);
    }

    #[test]
    fn finds_remotes_by_brand_kind_and_model() {
        let (tvs, total) = search("samsung tv", 10);
        assert_eq!(tvs.len(), 10);
        assert!(total > 30, "{total}");
        assert!(tvs.iter().all(|r| r.brand == "Samsung" && r.kind() == "TV"));
        // Plurals and the category's own words both match.
        assert_eq!(search("samsung tvs", 1000).1, total);
        let (receivers, _) = search("denon receiver", 50);
        assert!(!receivers.is_empty() && receivers.iter().all(|r| r.brand == "Denon"));
        assert_eq!(search("nothing-like-this", 10).1, 0);

        let first = &tvs[0];
        assert_eq!(get(&first.id).as_ref(), Some(first));
        assert!(first.power().is_some(), "{}", first.id);
    }

    #[test]
    fn reads_codes_and_names() {
        assert_eq!(code_text("N20.2").unwrap(), "NEC:0x20:0x2");
        assert_eq!(code_text("Xff01.ed12").unwrap(), "NECext:0xff01:0xed12");
        assert!(code_text("Q1.2").is_none());
        let r = Remote::from_line("TVs/Samsung|Samsung_BN59|Power=S7.2;Vol_up=S7.7").unwrap();
        assert_eq!(
            (r.id.as_str(), r.title().as_str(), r.kind().as_str()),
            ("TVs/Samsung/Samsung_BN59", "Samsung BN59", "TV")
        );
        assert_eq!(r.power().unwrap(), ("Power".into(), "Samsung32:0x7:0x2".into()));
        let fan = Remote::from_line("Fans/Dyson|Dyson_AM09|On_off=N1.2;Power_up=N1.3").unwrap();
        assert_eq!(fan.kind(), "Fan");
        assert_eq!(fan.power().unwrap().0, "On_off");
    }
}
