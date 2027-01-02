//! Compile the embedded rule language and index rules by their first word.
use super::{Grammar, Part, Rule, WordSet};
use rustc_hash::FxHashMap;

const ENDING_WORD_LEN: usize = 4;
const REPEATS: usize = 3;
const BREAKS: &str = "@斷";
const VERBS: &str = "@動";

fn tokens(text: &str) -> impl Iterator<Item = &str> {
    text.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
}

impl Grammar {
    pub fn parse(text: &str) -> Result<Self, String> {
        let mut grammar = Grammar::default();
        let mut classes: FxHashMap<&str, WordSet> = FxHashMap::default();
        let mut templates: Vec<(&str, &str)> = Vec::new();
        let mut verbs = WordSet::default();
        for line in tokens(text) {
            if let Some((name, words)) = line.split_once(" = ") {
                let mut set = WordSet::default();
                for word in words.split_whitespace() {
                    grammar.collect(word, &classes, &mut set)?;
                }
                classes.entry(name.trim()).or_default().extend(set);
                continue;
            }
            if let Some(pattern) = line.strip_prefix("跨界 ") {
                let fields: Vec<_> = pattern.split_whitespace().collect();
                let [weight, left, target, right] = fields.as_slice() else {
                    return Err(format!("跨界規則需要加分、前文、選字、後文：{line}"));
                };
                for (prefix, suffix) in [("^", ""), ("", "$"), ("^", "$")] {
                    grammar.add(
                        &format!("{weight} {prefix}{left} {target} {suffix}{right}"),
                        &classes,
                    )?;
                }
                continue;
            }
            if let Some(template) = line.strip_prefix("樣板 ") {
                templates.push(
                    template
                        .split_once(' ')
                        .ok_or(format!("樣板缺規則：{line}"))?,
                );
                continue;
            }
            if let Some(verb) = line.strip_prefix("動詞 ") {
                let mut columns = verb.splitn(3, ' ');
                let (Some(group), Some(verb), Some(objects)) =
                    (columns.next(), columns.next(), columns.next())
                else {
                    return Err(format!("動詞缺受詞：{line}"));
                };
                let objects = objects.split_whitespace().collect::<Vec<_>>().join("|");
                for (_, template) in templates.iter().filter(|(name, _)| group.contains(name)) {
                    let expanded = template.replace("$V", verb).replace("$O", &objects);
                    grammar.add(&expanded, &classes)?;
                }
                verbs.extend(grammar.words(verb, &classes)?);
                continue;
            }
            if !classes.contains_key(VERBS)
                && line
                    .split(|c: char| !c.is_alphanumeric() && c != '@')
                    .any(|word| word == VERBS)
            {
                classes.insert(VERBS, std::mem::take(&mut verbs));
            }
            grammar.add(line, &classes)?;
        }
        grammar.compounds = classes.remove("@不可拆").unwrap_or_default();
        grammar.breaks = classes.remove(BREAKS).unwrap_or_default();
        grammar.index_extensions();
        Ok(grammar)
    }

    // A standalone phrase may also start a longer pattern. Only link
    // contiguous required words. Gaps, exclusions and editor constraints
    // need information that an unfinished composition cannot provide.
    fn index_extensions(&mut self) {
        let fixed = |r: &Rule| {
            r.left.is_empty()
                && r.right.is_empty()
                && r.not_after.is_empty()
                && r.parts.iter().all(|p| p.fixed_set().is_some())
        };
        let mut tails = WordSet::default();
        for i in 0..self.rules.len() {
            let rule = &self.rules[i];
            if !rule.alone || !rule.to_end || rule.parts.len() < 2 || !fixed(rule) {
                continue;
            }
            let mut extensions = Vec::new();
            for (j, other) in self.rules.iter().enumerate() {
                if other.parts.len() <= rule.parts.len() || !fixed(other) {
                    continue;
                }
                if !rule.parts.iter().zip(&other.parts).all(|(a, b)| {
                    a.fixed_set()
                        .zip(b.fixed_set())
                        .is_some_and(|(x, y)| !x.is_disjoint(y))
                }) {
                    continue;
                }
                tails.extend(
                    other.parts[rule.parts.len()..]
                        .iter()
                        .filter_map(Part::fixed_set)
                        .flatten()
                        .copied(),
                );
                extensions.push(j);
            }
            self.rules[i].extensions = extensions;
        }
        let words: Vec<_> = self
            .ids
            .iter()
            .filter(|(_, id)| tails.contains(*id))
            .map(|(s, id)| (s.clone(), *id))
            .collect();
        for (word, id) in words {
            for (end, _) in word.char_indices().skip(1) {
                let next = (self.ids.len() + self.endings.len()) as u32;
                let prefix = *self.ids.entry(word[..end].to_owned()).or_insert(next);
                self.prefixes.entry(prefix).or_default().insert(id);
            }
        }
    }

    fn collect(
        &mut self,
        word: &str,
        classes: &FxHashMap<&str, WordSet>,
        set: &mut WordSet,
    ) -> Result<(), String> {
        if word.starts_with('@') {
            set.extend(classes.get(word).ok_or(format!("沒有定義 {word}"))?);
            return Ok(());
        }
        let next = (self.ids.len() + self.endings.len()) as u32;
        let id = match word.strip_prefix('*') {
            Some(ending) => {
                let mut chars = ending.chars();
                let (Some(ending), None) = (chars.next(), chars.next()) else {
                    return Err(format!("詞尾只能是一個字：{word}"));
                };
                self.longest = self.longest.max(ENDING_WORD_LEN);
                *self.endings.entry(ending).or_insert(next)
            }
            None => {
                self.longest = self.longest.max(word.chars().count());
                *self.ids.entry(word.to_owned()).or_insert(next)
            }
        };
        set.insert(id);
        Ok(())
    }

    fn add(&mut self, line: &str, classes: &FxHashMap<&str, WordSet>) -> Result<(), String> {
        let rule = self
            .rule(line, classes)
            .map_err(|e| format!("{e}：{line}"))?;
        if let Some(Part::Words { set, .. }) = rule.parts.first() {
            for &id in set {
                self.by_head.entry(id).or_default().push(self.rules.len());
            }
        }
        self.rules.push(rule);
        Ok(())
    }

    fn words(&mut self, body: &str, classes: &FxHashMap<&str, WordSet>) -> Result<WordSet, String> {
        let mut set = WordSet::default();
        for word in body.split('|') {
            self.collect(word, classes, &mut set)?;
        }
        Ok(set)
    }

    fn rule(&mut self, line: &str, classes: &FxHashMap<&str, WordSet>) -> Result<Rule, String> {
        let mut columns = line.split_whitespace();
        let weight = columns
            .next()
            .and_then(|w| w.parse().ok())
            .filter(|w: &f32| w.is_finite() && *w > 0.0)
            .ok_or("規則要以正數的加分開頭")?;
        let mut rule = Rule {
            weight,
            ..Rule::default()
        };
        for token in columns {
            if !rule.right.is_empty() {
                return Err("右文條件須放在規則結尾".into());
            }
            match token {
                "^" => rule.from_start = true,
                "^^" => {
                    rule.from_start = true;
                    rule.alone = true;
                }
                "$" => rule.to_end = true,
                _ => {
                    if let Some(body) = token.strip_prefix('^') {
                        if !rule.parts.is_empty() || body.is_empty() {
                            return Err("前文條件須放在規則開頭".into());
                        }
                        rule.from_start = true;
                        let word = if let Some((word, gap)) = body.rsplit_once('~') {
                            rule.left_gap = gap.parse().map_err(|_| "前文間隔不是數字")?;
                            word
                        } else {
                            body
                        };
                        if word.is_empty() {
                            return Err("缺少前文詞".into());
                        }
                        rule.left.extend(self.words(word, classes)?);
                        continue;
                    }
                    if let Some(body) = token.strip_prefix('$') {
                        rule.to_end = true;
                        let word = if let Some(rest) = body.strip_prefix('+') {
                            let n = rest.bytes().take_while(u8::is_ascii_digit).count();
                            rule.right_gap = rest[..n].parse().map_err(|_| "右文間隔不是數字")?;
                            if rule.right_gap == 0 {
                                return Err("右文間隔須大於零".into());
                            }
                            &rest[n..]
                        } else {
                            body
                        };
                        for part in word.split('+') {
                            if part.is_empty() {
                                return Err("缺少右文詞".into());
                            }
                            rule.right.push(self.words(part, classes)?);
                        }
                        continue;
                    }
                    if let Some(gap) = token.strip_prefix('~') {
                        let gap = gap.parse().map_err(|_| "間隔不是數字")?;
                        rule.parts.push(Part::Gap(gap));
                        continue;
                    }
                    if let Some(body) = token.strip_prefix('!') {
                        let (body, anywhere) = match body.strip_prefix('~') {
                            Some(body) => (body, true),
                            None => (body, false),
                        };
                        let set = self.words(body, classes)?;
                        if rule.parts.is_empty() {
                            rule.not_after.extend(set);
                        } else {
                            rule.parts.push(Part::Not { set, anywhere });
                        }
                        continue;
                    }
                    let (token, whole) = match token.strip_prefix('=') {
                        Some(token) => (token, true),
                        None => (token, false),
                    };
                    let (body, min, max) = match (token.strip_suffix('?'), token.strip_suffix('*'))
                    {
                        (Some(body), _) => (body, 0, 1),
                        (_, Some(body)) => (body, 0, REPEATS),
                        _ => (token, 1, 1),
                    };
                    let set = self.words(body, classes)?;
                    rule.parts.push(Part::Words {
                        set,
                        min,
                        max,
                        whole,
                    });
                }
            }
        }
        if !matches!(rule.parts.first(), Some(Part::Words { min: 1, .. })) {
            return Err("規則要從一個必要的詞開始".into());
        }
        Ok(rule)
    }
}
