//! Sentence templates: words, `[optional words]`, `(one|or another)` and `{slots}`. A template
//! matches a whole sentence, word by word; a slot matches what the [`Lexicon`] says it can at
//! that point (a name of several words, a number). The conversation agent (docs/voice.md) fills
//! slots from the registries; a `conversation` trigger's slots are wildcards ([`wildcards`]).

use serde_json::{Map, Value};

/// A sentence, ready to match: lowercase words. `%` and `°` become words of their own.
pub fn words(text: &str) -> Vec<String> {
    let mut s = String::with_capacity(text.len());
    let chars: Vec<char> = text.chars().collect();
    for (i, &c) in chars.iter().enumerate() {
        match c {
            '%' => s.push_str(" percent "),
            '°' => s.push_str(" degrees "),
            // A decimal point between digits stays: "21.5".
            '.' | ','
                if i > 0 && chars[i - 1].is_ascii_digit() && chars.get(i + 1).is_some_and(char::is_ascii_digit) =>
            {
                s.push('.');
            }
            '\'' | '’' => s.push('\''),
            c if c.is_alphanumeric() => s.extend(c.to_lowercase()),
            _ => s.push(' '),
        }
    }
    s.split_whitespace().map(str::to_owned).collect()
}

#[derive(Debug, Clone, PartialEq)]
pub enum Node {
    Word(String),
    /// One of the alternatives; with `optional`, also none of them.
    Alt {
        options: Vec<Vec<Node>>,
        optional: bool,
    },
    Slot(String),
}

/// Parse a template. Errors name what's wrong, for the test that checks every sentence file.
pub fn parse(t: &str) -> Result<Vec<Node>, String> {
    let chars: Vec<char> = t.chars().collect();
    let mut i = 0;
    let nodes = seq(&chars, &mut i, None)?;
    if i < chars.len() {
        return Err(format!("unexpected {:?} in {t:?}", chars[i]));
    }
    Ok(nodes)
}

fn seq(c: &[char], i: &mut usize, close: Option<char>) -> Result<Vec<Node>, String> {
    let mut out = Vec::new();
    let mut word = String::new();
    let flush = |word: &mut String, out: &mut Vec<Node>| {
        if !word.is_empty() {
            out.extend(words(word).into_iter().map(Node::Word));
            word.clear();
        }
    };
    while *i < c.len() {
        match c[*i] {
            ch @ ('[' | '(') => {
                flush(&mut word, &mut out);
                *i += 1;
                let end = if ch == '[' { ']' } else { ')' };
                let mut options = vec![seq(c, i, Some(end))?];
                while c.get(*i) == Some(&'|') {
                    *i += 1;
                    options.push(seq(c, i, Some(end))?);
                }
                if c.get(*i) != Some(&end) {
                    return Err(format!("{ch} without {end}"));
                }
                *i += 1;
                out.push(Node::Alt { options, optional: ch == '[' });
            }
            '{' => {
                flush(&mut word, &mut out);
                let rest: String = c[*i + 1..].iter().collect();
                let n = rest.find('}').ok_or("{ without }")?;
                out.push(Node::Slot(rest[..n].trim().to_owned()));
                *i += n + 2;
            }
            ch @ (']' | ')' | '|') => {
                if close.is_none() {
                    return Err(format!("unexpected {ch:?}"));
                }
                break;
            }
            ch => {
                word.push(ch);
                *i += 1;
            }
        }
    }
    flush(&mut word, &mut out);
    Ok(out)
}

/// What fills the slots: for slot `slot` at word `at`, each way it can match, as the number of
/// words it takes and what it means.
pub trait Lexicon {
    type Value: Clone;
    fn at(&self, slot: &str, words: &[String], at: usize) -> Vec<(usize, Self::Value)>;
}

/// The most matches one sentence yields; the rest aren't looked for.
const MAX_MATCHES: usize = 64;
/// The most steps one match takes, so a template of many slots can't take long.
const MAX_STEPS: usize = 20_000;

/// Every way `template` matches all of `words`, as the slots it filled, in order.
pub fn matches<L: Lexicon>(template: &[Node], words: &[String], lex: &L) -> Vec<Vec<(String, L::Value)>> {
    let mut out = Vec::new();
    let mut steps = 0;
    walk(template.to_vec(), words, 0, lex, &mut Vec::new(), &mut out, &mut steps);
    out
}

/// Slots that take any words (one or more), as a `conversation` trigger's do.
pub struct Wildcards;

impl Lexicon for Wildcards {
    type Value = String;
    fn at(&self, _slot: &str, words: &[String], at: usize) -> Vec<(usize, String)> {
        (1..=words.len().saturating_sub(at)).map(|n| (n, words[at..at + n].join(" "))).collect()
    }
}

/// Whether a trigger's command matches a sentence, and what its slots took: `{"room": "kitchen"}`.
pub fn wildcards(template: &[Node], words: &[String]) -> Option<Map<String, Value>> {
    let m = matches(template, words, &Wildcards).into_iter().next()?;
    Some(m.into_iter().map(|(k, v)| (k, Value::String(v))).collect())
}

fn walk<L: Lexicon>(
    nodes: Vec<Node>,
    words: &[String],
    at: usize,
    lex: &L,
    filled: &mut Vec<(String, L::Value)>,
    out: &mut Vec<Vec<(String, L::Value)>>,
    steps: &mut usize,
) {
    *steps += 1;
    if out.len() >= MAX_MATCHES || *steps > MAX_STEPS {
        return;
    }
    let Some((first, rest)) = nodes.split_first() else {
        if at == words.len() {
            out.push(filled.clone());
        }
        return;
    };
    match first {
        Node::Word(w) => {
            if words.get(at) == Some(w) {
                walk(rest.to_vec(), words, at + 1, lex, filled, out, steps);
            }
        }
        Node::Alt { options, optional } => {
            for o in options {
                let mut next = o.clone();
                next.extend_from_slice(rest);
                walk(next, words, at, lex, filled, out, steps);
            }
            if *optional {
                walk(rest.to_vec(), words, at, lex, filled, out, steps);
            }
        }
        Node::Slot(name) => {
            for (n, v) in lex.at(name, words, at) {
                filled.push((name.clone(), v));
                walk(rest.to_vec(), words, at + n, lex, filled, out, steps);
                filled.pop();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Lex;
    impl Lexicon for Lex {
        type Value = String;
        fn at(&self, slot: &str, words: &[String], at: usize) -> Vec<(usize, String)> {
            let names: &[&[&str]] = match slot {
                "name" => &[&["kitchen"], &["kitchen", "light"], &["lamp"]],
                "number" => {
                    return words
                        .get(at)
                        .filter(|w| w.parse::<f64>().is_ok())
                        .map(|w| (1, w.clone()))
                        .into_iter()
                        .collect();
                }
                _ => &[],
            };
            names
                .iter()
                .filter(|n| words.get(at..at + n.len()).is_some_and(|w| w.iter().zip(n.iter()).all(|(a, b)| a == b)))
                .map(|n| (n.len(), n.join(" ")))
                .collect()
        }
    }

    #[test]
    fn sentences_become_words() {
        assert_eq!(words("Turn on the Kitchen-Light!"), ["turn", "on", "the", "kitchen", "light"]);
        assert_eq!(words("Set it to 21.5°"), ["set", "it", "to", "21.5", "degrees"]);
        assert_eq!(words("dim to 40%, please."), ["dim", "to", "40", "percent", "please"]);
        assert_eq!(words("What’s on?"), ["what's", "on"]);
    }

    #[test]
    fn templates_match_whole_sentences_with_their_slots() {
        let t = parse("(turn|switch) on [the] {name}").unwrap();
        let m = matches(&t, &words("turn on the kitchen light"), &Lex);
        assert_eq!(m, vec![vec![("name".to_string(), "kitchen light".to_string())]]);
        assert!(matches(&t, &words("switch on lamp"), &Lex).len() == 1);
        assert!(matches(&t, &words("turn on the kitchen light now"), &Lex).is_empty());
        let t = parse("set [the] {name} [brightness] to {number} [percent]").unwrap();
        let m = matches(&t, &words("set kitchen brightness to 40%"), &Lex);
        assert_eq!(m.len(), 1);
        assert_eq!(m[0][1].1, "40");
        let t = parse("[(the|all [the])] {name}").unwrap();
        assert_eq!(matches(&t, &words("all the lamp"), &Lex).len(), 1);
    }

    #[test]
    fn wildcard_slots_take_any_words() {
        let t = parse("[it's] party time [in [the] {room}]").unwrap();
        assert_eq!(wildcards(&t, &words("Party time!")), Some(Map::new()));
        let m = wildcards(&t, &words("it's party time in the living room")).unwrap();
        assert_eq!(m["room"], "living room");
        assert_eq!(wildcards(&t, &words("party time now")), None);
        // Many slots don't take long.
        let t = parse("{a} {b} {c} {d} {e} {f} x").unwrap();
        let long = words(&"word ".repeat(80));
        assert_eq!(wildcards(&t, &long), None);
    }

    #[test]
    fn bad_templates_are_refused() {
        for bad in ["turn on [the {name}", "turn on (a|b", "turn on {name", "a ] b", "a | b"] {
            assert!(parse(bad).is_err(), "{bad}");
        }
    }
}
