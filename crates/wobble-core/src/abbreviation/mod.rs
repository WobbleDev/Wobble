//! Short forms (ADR 0046): the stored compact name of an Attribute value, at most 10
//! graphemes, with its origin. This is the only place a Short form is produced or judged.

pub mod lists;
pub mod lists_generated;
pub mod revision;

use unicode_normalization::UnicodeNormalization;
use unicode_segmentation::UnicodeSegmentation;

use lists::{lists_for, Lists};

/// The most graphemes a Short form may hold.
pub const ABBREVIATION_LIMIT: usize = 10;
/// The origin of a form the core produced from the value's name.
pub const ORIGIN_GENERATED: &str = "generated";
/// The origin of a form the organizer wrote; it never changes by itself.
pub const ORIGIN_EDITED: &str = "edited";

/// Whether `origin` is one of the two accepted wire values.
pub fn is_origin(origin: &str) -> bool {
    origin == ORIGIN_GENERATED || origin == ORIGIN_EDITED
}

/// The length of `text` in user-perceived characters.
pub fn grapheme_count(text: &str) -> usize {
    text.graphemes(true).count()
}

/// `text` in Unicode normalisation form C, trimmed: the one spelling a Short form is
/// judged and stored in.
pub fn normalise(text: &str) -> String {
    text.nfc().collect::<String>().trim().to_owned()
}

/// Whether `form`, once normalised and trimmed, is an acceptable Short form: 1 to 10
/// graphemes.
pub fn is_valid(form: &str) -> bool {
    (1..=ABBREVIATION_LIMIT).contains(&grapheme_count(&normalise(form)))
}

fn fits(text: &str) -> bool {
    grapheme_count(text) <= ABBREVIATION_LIMIT
}

fn is_apostrophe(grapheme: &str) -> bool {
    grapheme == "'" || grapheme == "\u{2019}"
}

/// A name cut into runs of word characters and the separators between them. An apostrophe
/// between two letters belongs to the word ("Women's").
fn segments(name: &str) -> Vec<(bool, String)> {
    let graphemes: Vec<&str> = name.graphemes(true).collect();
    let is_alnum = |grapheme: &str| grapheme.chars().next().is_some_and(char::is_alphanumeric);
    let mut out: Vec<(bool, String)> = Vec::new();
    for (index, grapheme) in graphemes.iter().enumerate() {
        let inside_word = is_apostrophe(grapheme)
            && index > 0
            && is_alnum(graphemes[index - 1])
            && graphemes.get(index + 1).is_some_and(|next| is_alnum(next));
        let word = inside_word || is_alnum(grapheme);
        match out.last_mut() {
            Some((kind, text)) if *kind == word => text.push_str(grapheme),
            _ => out.push((word, (*grapheme).to_owned())),
        }
    }
    out
}

/// The words of a name for judging initials: a hyphen joins its two sides into one word
/// ("Self-Help"), so neither half is an initial of its own. Each word's `segments` index
/// range is kept too, so a sourced acronym's phrase match can be substituted back in.
fn words_with_spans(name: &str) -> Vec<(String, std::ops::RangeInclusive<usize>)> {
    let parts = segments(name);
    let mut out: Vec<(String, std::ops::RangeInclusive<usize>)> = Vec::new();
    let mut joined = false;
    for (index, (word, text)) in parts.iter().enumerate() {
        if *word {
            match out.last_mut() {
                Some((last, range)) if joined => {
                    last.push_str(text);
                    *range = *range.start()..=index;
                }
                _ => out.push((text.clone(), index..=index)),
            }
            joined = false;
        } else {
            joined =
                text == "-" && index > 0 && parts.get(index + 1).is_some_and(|(word, _)| *word);
        }
    }
    out
}

/// The words of a name for judging initials: a hyphen joins its two sides into one word
/// ("Self-Help"), so neither half is an initial of its own.
fn words(name: &str) -> Vec<String> {
    words_with_spans(name)
        .into_iter()
        .map(|(text, _)| text)
        .collect()
}

/// `name`'s words joined by a single space, lowercased: the key a sourced acronym's
/// expansion and a worksite value are compared by.
fn phrase_key(name: &str) -> String {
    words(name)
        .iter()
        .map(|word| word.to_lowercase())
        .collect::<Vec<_>>()
        .join(" ")
}

fn is_listed(list: &[&str], word: &str) -> bool {
    let lower = word.to_lowercase();
    list.iter().any(|entry| *entry == lower)
}

/// The letters a word contributes to initials: a number stands for itself.
fn initial(word: &str) -> String {
    if word.chars().all(char::is_numeric) {
        word.to_owned()
    } else {
        word.chars().take(1).flat_map(char::to_uppercase).collect()
    }
}

/// A short form written into the name, "Name (ABC)", accepted only when its characters are
/// the initials of the words before it (with or without the connectors).
fn stated_form(lists: &Lists, name: &str) -> Option<String> {
    let body = name.strip_suffix(')')?;
    let (before, inner) = body.rsplit_once('(')?;
    let inner = inner.trim();
    if inner.is_empty() || !inner.chars().all(char::is_alphanumeric) {
        return None;
    }
    let before = words(before);
    let initials = |skip_connectors: bool| -> String {
        before
            .iter()
            .filter(|word| !(skip_connectors && is_listed(lists.connectors, word)))
            .map(|word| initial(word))
            .collect()
    };
    let wanted = inner.to_uppercase();
    (wanted == initials(false) || wanted == initials(true)).then(|| inner.to_owned())
}

/// A shortening in the case of the word it replaces.
fn with_case_of(word: &str, short: &str) -> String {
    let letters: Vec<char> = word.chars().filter(|c| c.is_alphabetic()).collect();
    if letters.len() > 1 && letters.iter().all(|c| c.is_uppercase()) {
        short.to_uppercase()
    } else if letters.first().is_some_and(|c| c.is_uppercase()) {
        let mut chars = short.chars();
        chars
            .next()
            .map(|first| first.to_uppercase().chain(chars).collect())
            .unwrap_or_default()
    } else {
        short.to_owned()
    }
}

/// Every form that fits as `parts` is shortened word by word, the word with the largest
/// saving going first (the earliest on a tie), skipping any index already `done`. Shared by
/// plain word shortening and the acronym step's shortening of a phrase match's remainder.
fn shorten_parts(
    lists: &Lists,
    mut parts: Vec<(bool, String)>,
    mut done: Vec<bool>,
) -> Vec<String> {
    let mut out = Vec::new();
    loop {
        let best = parts
            .iter()
            .enumerate()
            .filter(|(index, (word, _))| *word && !done[*index])
            .filter_map(|(index, (_, text))| {
                let lower = text.to_lowercase();
                let (_, short) = lists.words.iter().find(|(source, _)| *source == lower)?;
                let short = with_case_of(text, short);
                let saving = grapheme_count(text).checked_sub(grapheme_count(&short))?;
                (saving > 0).then_some((saving, index, short))
            })
            .max_by_key(|(saving, index, _)| (*saving, std::cmp::Reverse(*index)));
        let Some((_, index, short)) = best else {
            return out;
        };
        parts[index].1 = short;
        done[index] = true;
        let joined: String = parts.iter().map(|(_, text)| text.as_str()).collect();
        if fits(&joined) {
            out.push(joined);
        }
    }
}

/// Every form that fits, word by word: the word with the largest saving goes first (the
/// earliest on a tie), one at a time.
fn word_shortenings(lists: &Lists, name: &str) -> Vec<String> {
    let parts = segments(name);
    let done = vec![false; parts.len()];
    shorten_parts(lists, parts, done)
}

/// One whole-word phrase inside a name that a sourced acronym covers: the acronym, the
/// expansion phrase it matched (to find the acronym's other expansions), and every form
/// that fits once the phrase is replaced and the remaining words are shortened as far as
/// needed (unshortened first, if that already fits). Longest phrase first, leftmost on a
/// tie, so a whole-name match (the longest possible phrase) is tried before a sub-phrase.
fn acronym_match_forms(lists: &Lists, name: &str) -> Vec<(String, String, Vec<String>)> {
    let spans = words_with_spans(name);
    let parts = segments(name);
    let mut matches: Vec<(usize, usize, usize, String, &'static str)> = Vec::new();
    for start in 0..spans.len() {
        for end in start..spans.len() {
            let phrase = spans[start..=end]
                .iter()
                .map(|(text, _)| text.to_lowercase())
                .collect::<Vec<_>>()
                .join(" ");
            if let Some((expansion, acronym)) = lists
                .acronyms
                .iter()
                .find(|(expansion, _)| *expansion == phrase)
            {
                matches.push((
                    end - start + 1,
                    start,
                    end,
                    (*expansion).to_owned(),
                    *acronym,
                ));
            }
        }
    }
    matches.sort_by_key(|(len, start, ..)| (std::cmp::Reverse(*len), *start));
    matches
        .into_iter()
        .map(|(_, start, end, expansion, acronym)| {
            let part_start = *spans[start].1.start();
            let part_end = *spans[end].1.end();
            let mut new_parts = parts.clone();
            new_parts.splice(part_start..=part_end, [(true, acronym.to_owned())]);
            let mut done = vec![false; new_parts.len()];
            done[part_start] = true;
            let whole: String = new_parts.iter().map(|(_, text)| text.as_str()).collect();
            let mut forms = Vec::new();
            if fits(&whole) {
                forms.push(whole);
            }
            forms.extend(shorten_parts(lists, new_parts, done));
            (acronym.to_owned(), expansion, forms)
        })
        .collect()
}

/// Whether a sourced acronym `acronym`, used for `expansion`, is skipped because some value
/// in `worksite_values` (a) is `acronym`, (b) matches another of `acronym`'s expansions in
/// the lists, or (c) states `acronym` explicitly for something else (ADR 0046).
fn worksite_conflict(
    lists: &Lists,
    acronym: &str,
    expansion: &str,
    worksite_values: &[&str],
) -> bool {
    let target = acronym.to_lowercase();
    worksite_values.iter().any(|value| {
        let value = normalise(value);
        let key = phrase_key(&value);
        if key == target {
            return true;
        }
        let other_expansion = lists
            .acronyms
            .iter()
            .any(|(other_expansion, other_acronym)| {
                other_acronym.eq_ignore_ascii_case(acronym)
                    && *other_expansion != expansion
                    && *other_expansion == key
            });
        if other_expansion {
            return true;
        }
        stated_form(lists, &value).is_some_and(|stated| stated.eq_ignore_ascii_case(acronym))
    })
}

/// The combined forms of the first phrase match (longest, then leftmost) whose acronym
/// passes the worksite conflict check: ranked after a stated-in-name short form and before
/// plain word shortening. Empty when every match's acronym is skipped, so step 4 alone
/// follows.
fn acronym_forms(lists: &Lists, name: &str, worksite_values: &[&str]) -> Vec<String> {
    acronym_match_forms(lists, name)
        .into_iter()
        .find(|(acronym, expansion, _)| {
            !worksite_conflict(lists, acronym, expansion, worksite_values)
        })
        .map(|(_, _, forms)| forms)
        .unwrap_or_default()
}

/// Whether a stored generated `form` of `name` may be kept as is, rather than regenerated,
/// under the current lists and `worksite_values`. A name with no acronym phrase match at all
/// is always kept: word shortenings are not checked against other meanings. Otherwise: when
/// an acronym now passes the worksite conflict check, `form` must already be one of its
/// candidates, so an add, rename or merge that removes a conflict lets the next regeneration
/// use the newly free acronym; when none passes, `form` must not be a candidate any attempted
/// match would have produced, so one that newly conflicts is regenerated to its fallback.
fn acronym_resolution_ok(lists: &Lists, name: &str, form: &str, worksite_values: &[&str]) -> bool {
    let matches = acronym_match_forms(lists, name);
    let passing = matches
        .iter()
        .find(|(acronym, expansion, _)| {
            !worksite_conflict(lists, acronym, expansion, worksite_values)
        })
        .map(|(_, _, forms)| forms);
    match passing {
        Some(forms) => forms
            .iter()
            .any(|candidate| candidate.eq_ignore_ascii_case(form)),
        None => !matches.iter().any(|(_, _, forms)| {
            forms
                .iter()
                .any(|candidate| candidate.eq_ignore_ascii_case(form))
        }),
    }
}

/// Initials of a 3 or 4 word name: connectors skipped, only letters, no qualifier word.
fn initials_form(lists: &Lists, name: &str) -> Option<String> {
    let all = words(name);
    if all.iter().any(|word| {
        !word
            .chars()
            .all(|c| c.is_alphabetic() || matches!(c, '-' | '\'' | '\u{2019}'))
    }) || all.iter().any(|word| is_listed(lists.qualifiers, word))
    {
        return None;
    }
    let kept: Vec<&String> = all
        .iter()
        .filter(|word| !is_listed(lists.connectors, word))
        .collect();
    (3..=4)
        .contains(&kept.len())
        .then(|| kept.iter().map(|word| initial(word)).collect())
}

/// The forms a name can take, best first: each step the spec orders, the ones that fit.
/// `worksite_values` is every other value's name in the worksite, for the acronym step's
/// conflict check (ADR 0046); other steps ignore it.
fn candidates(lists: &Lists, name: &str, worksite_values: &[&str]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    if fits(name) {
        out.push(name.to_owned());
    }
    out.extend(stated_form(lists, name).filter(|form| fits(form)));
    out.extend(acronym_forms(lists, name, worksite_values));
    out.extend(word_shortenings(lists, name));
    out.extend(initials_form(lists, name).filter(|s| fits(s)));
    // The spec rule is literal: 9 graphemes and then the ellipsis, even when the
    // ninth grapheme is a space ("Rotating …"). Trimming the cut broke the reviewed
    // Agitations header expectation, so the space stays.
    if !fits(name) {
        let cut: String = name.graphemes(true).take(ABBREVIATION_LIMIT - 1).collect();
        out.push(format!("{cut}…"));
    }
    out
}

/// The generated Short form of a value name from `lists`: the first step that fits and is
/// not one of the `taken` forms of the Attribute's other values (compared without regard
/// to case). When every step collides, the best step stands. `worksite_values` is every
/// other value's name across the worksite's Attributes, for the acronym step's conflict
/// check.
pub fn generate_with(
    lists: &Lists,
    name: &str,
    taken: &[&str],
    worksite_values: &[&str],
) -> String {
    let name = normalise(name);
    let found = candidates(lists, &name, worksite_values);
    let is_free = |form: &&String| {
        !taken
            .iter()
            .any(|other| normalise(other).to_lowercase() == form.to_lowercase())
    };
    found
        .iter()
        .find(is_free)
        .or(found.first())
        .cloned()
        .unwrap_or_default()
}

/// The generated Short form of a value name under the lists of `locale`'s language.
pub fn generate(locale: &str, name: &str, taken: &[&str], worksite_values: &[&str]) -> String {
    generate_with(lists_for(locale), name, taken, worksite_values)
}

/// One value of an Attribute as a save presents it: its name, the form and origin the
/// request carries, and what the core already stores for it.
pub struct Entry<'a> {
    pub name: &'a str,
    pub form: Option<&'a str>,
    pub origin: Option<&'a str>,
    /// The stored name, form and origin of the same value, when it is already stored.
    pub stored: Option<(&'a str, &'a str, &'a str)>,
}

/// The Short form and origin of every value of one Attribute, in order. An edited form is
/// kept. A stored generated form is kept while `lists_current` holds, its name is
/// unchanged, it is still valid and unique, and (when it came from the acronym step) it
/// still passes the worksite conflict check against `worksite_values` (ADR 0046): an
/// unrelated save, reorder or insert moves nothing, a change of locale regenerates nothing,
/// but an add, rename or merge that makes a generated acronym ambiguous regenerates it, and
/// so does a bundled lists revision that no longer matches the one `lists_current` reports
/// (ticket 05) — every generated value regenerates once, and an edited one is never
/// touched. Every other value is generated, avoiding the forms already taken.
pub fn resolve_attribute(
    locale: &str,
    entries: &[Entry],
    worksite_values: &[&str],
    lists_current: bool,
) -> Vec<(String, String)> {
    let lists = lists_for(locale);
    let mut resolved: Vec<Option<String>> = vec![None; entries.len()];
    let mut taken: Vec<String> = Vec::new();
    let reserve = |taken: &mut Vec<String>, form: String| {
        taken.push(form.to_lowercase());
        form
    };
    for (index, entry) in entries.iter().enumerate() {
        if let (Some(form), Some(ORIGIN_EDITED)) = (entry.form, entry.origin) {
            resolved[index] = Some(reserve(&mut taken, normalise(form)));
        }
    }
    for (index, entry) in entries.iter().enumerate() {
        let Some((name, form, origin)) = entry.stored else {
            continue;
        };
        let unchanged = lists_current
            && origin == ORIGIN_GENERATED
            && resolved[index].is_none()
            && normalise(name) == normalise(entry.name);
        let form = normalise(form);
        // The acronym scan runs last, so edited and already-taken forms never pay for it.
        let keep = unchanged
            && is_valid(&form)
            && !taken.contains(&form.to_lowercase())
            && acronym_resolution_ok(lists, &normalise(entry.name), &form, worksite_values);
        if keep {
            resolved[index] = Some(reserve(&mut taken, form));
        }
    }
    let mut result = Vec::with_capacity(entries.len());
    for (index, entry) in entries.iter().enumerate() {
        let edited = matches!((entry.form, entry.origin), (Some(_), Some(ORIGIN_EDITED)));
        let form = match resolved[index].take() {
            Some(form) => form,
            None => {
                let others: Vec<&str> = taken.iter().map(String::as_str).collect();
                let form = generate(locale, entry.name, &others, worksite_values);
                reserve(&mut taken, form)
            }
        };
        let origin = if edited {
            ORIGIN_EDITED
        } else {
            ORIGIN_GENERATED
        };
        result.push((form, origin.to_owned()));
    }
    result
}

/// The Short form and origin a value is stored with. An edited form the request carries is
/// kept (normalised, trimmed); anything else is generated from the name, so a generated
/// form follows a rename. The request guard has already refused an edited form that is not
/// valid.
pub fn resolve(
    locale: &str,
    name: &str,
    form: Option<&str>,
    origin: Option<&str>,
    taken: &[&str],
    worksite_values: &[&str],
) -> (String, String) {
    match (form, origin) {
        (Some(form), Some(ORIGIN_EDITED)) => (normalise(form), ORIGIN_EDITED.to_owned()),
        _ => (
            generate(locale, name, taken, worksite_values),
            ORIGIN_GENERATED.to_owned(),
        ),
    }
}

#[cfg(test)]
mod tests;
