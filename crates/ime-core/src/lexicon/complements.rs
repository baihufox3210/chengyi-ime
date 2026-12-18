use super::{Rows, Syllable, Tone};
use rustc_hash::{FxHashMap, FxHashSet};

const RULES: &str = include_str!("../../../../data/zh/complements.tsv");
const ENDINGS: &[(char, &str)] = &[
    ('了', "ㄌㄧㄠˇ"),
    ('上', "ㄕㄤˋ"),
    ('到', "ㄉㄠˋ"),
    ('著', "ㄓㄠˊ"),
    ('完', "ㄨㄢˊ"),
    ('懂', "ㄉㄨㄥˇ"),
    ('走', "ㄗㄡˇ"),
    ('出', "ㄔㄨ"),
    ('起', "ㄑㄧˇ"),
    ('住', "ㄓㄨˋ"),
    ('開', "ㄎㄞ"),
    ('通', "ㄊㄨㄥ"),
    ('見', "ㄐㄧㄢˋ"),
];

struct Form {
    text: String,
    complement: [Syllable; 2],
    frequency: f64,
}

struct Pattern {
    source: String,
    verb: &'static str,
    object: &'static str,
    forms: Vec<Form>,
}

fn patterns() -> Vec<Pattern> {
    let endings: FxHashMap<_, _> = ENDINGS
        .iter()
        .map(|&(text, reading)| (text, syllable(reading)))
        .collect();
    let bu = syllable("ㄅㄨˋ");
    let de = syllable("ㄉㄜ˙");
    RULES
        .lines()
        .filter(|line| !line.trim().is_empty() && !line.starts_with('#'))
        .map(|line| {
            let (verb, rest) = line
                .split_once('\t')
                .expect("complement rule needs an object");
            let (object, allowed) = rest
                .split_once('\t')
                .expect("complement rule needs endings");
            assert!(!verb.is_empty() && !object.is_empty() && !allowed.is_empty());
            let mut forms = Vec::new();
            for ending in allowed.chars() {
                let reading = endings[&ending];
                let negative = format!("{verb}不{ending}{object}");
                if reading.tone == Some(Tone::T4) {
                    forms.push(Form {
                        text: negative.clone(),
                        complement: [bu.with_tone(Tone::T2), reading],
                        frequency: 35.0,
                    });
                }
                forms.push(Form {
                    text: negative,
                    complement: [bu, reading],
                    frequency: 35.0,
                });
                forms.push(Form {
                    text: format!("{verb}得{ending}{object}"),
                    complement: [de, reading],
                    frequency: 18.0,
                });
            }
            Pattern {
                source: format!("{verb}{object}"),
                verb,
                object,
                forms,
            }
        })
        .collect()
}

fn syllable(reading: &str) -> Syllable {
    let parsed = Syllable::parse(reading).expect("valid complement reading");
    parsed.with_tone(parsed.tone.unwrap_or(Tone::T1))
}

type Reading<'a> = (&'a [u32], f64);

fn strongest<'a>(entries: &[Reading<'a>], require_dominant: bool) -> Option<Reading<'a>> {
    let &(key, frequency) = entries.iter().max_by(|(a_key, a_freq), (b_key, b_freq)| {
        a_freq.total_cmp(b_freq).then_with(|| b_key.cmp(a_key))
    })?;
    // Without a reading for the whole phrase, avoid guessing a polyphonic component.
    if require_dominant
        && entries
            .iter()
            .any(|&(other, count)| other != key && count * 4.0 > frequency)
    {
        return None;
    }
    Some((key, frequency))
}

pub(super) fn expand(merged_rows: &Rows) -> Rows {
    let patterns = patterns();
    let mut readings: FxHashMap<_, _> = patterns
        .iter()
        .flat_map(|pattern| [pattern.source.as_str(), pattern.verb, pattern.object])
        .map(|word| (word, (word.chars().count(), Vec::new())))
        .collect();
    let targets: FxHashSet<_> = patterns
        .iter()
        .flat_map(|pattern| pattern.forms.iter().map(|form| form.text.as_str()))
        .collect();
    let mut explicit = FxHashSet::default();
    for (text, key, frequency) in merged_rows.packed_entries() {
        if let Some((len, entries)) = readings.get_mut(text)
            && key.len() == *len
        {
            entries.push((key, frequency));
        }
        if targets.contains(text) {
            explicit.insert((text, key));
        }
    }

    let mut additions = Rows::default();
    for pattern in &patterns {
        let split = readings[pattern.verb].0;
        let (verb, object, source_freq, weight) =
            match strongest(&readings[pattern.source.as_str()].1, false) {
                Some((key, frequency)) => (&key[..split], &key[split..], frequency, 1.0),
                None => {
                    let (Some((verb, verb_freq)), Some((object, object_freq))) = (
                        strongest(&readings[pattern.verb].1, true),
                        strongest(&readings[pattern.object].1, true),
                    ) else {
                        continue;
                    };
                    (verb, object, verb_freq.min(object_freq), 0.5)
                }
            };
        for form in &pattern.forms {
            let reading: Vec<_> = verb
                .iter()
                .copied()
                .map(Syllable::unpack)
                .chain(form.complement)
                .chain(object.iter().copied().map(Syllable::unpack))
                .collect();
            let packed = super::index::pack(&reading);
            if !explicit.contains(&(form.text.as_str(), packed.as_slice())) {
                additions.push(
                    &reading,
                    &form.text,
                    (form.frequency * weight).min(source_freq),
                );
            }
        }
    }
    additions.merge(f64::max);
    additions
}
