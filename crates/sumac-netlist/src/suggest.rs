/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! "Did you mean ...?"

/// ` (did you mean 'x'?)` for the closest candidate, or nothing if none is close.
pub(crate) fn did_you_mean<'a>(word: &str, candidates: impl Iterator<Item = &'a str>) -> String {
    // Any other single letter is as close to a single letter as the right one.
    let limit = match word.chars().count() {
        0 | 1 => return String::new(),
        n => (n / 3).clamp(1, 4),
    };
    let mut best: Option<(usize, usize, &str)> = None;
    // `nfet_01v8` for `sky130_fd_pr__nfet_01v8`.
    let mut prefixed: Option<&str> = None;
    for c in candidates {
        if c.strip_suffix(word).is_some_and(|p| p.ends_with('_')) && prefixed.is_none_or(|p| (c.len(), c) < (p.len(), p)) {
            prefixed = Some(c);
        }
        // The names in a kit share long beginnings, and there are thousands.
        let longer = c.len().abs_diff(word.len());
        if longer > limit {
            continue;
        }
        let d = distance(word, c, limit);
        // Among equals one of the same length, then the first in alphabetical
        // order, whatever the order of a map.
        if d <= limit && best.is_none_or(|b| (d, longer, c) < b) {
            best = Some((d, longer, c));
        }
    }
    let found = best.map(|(_, _, c)| c).or(prefixed);
    found.map(|c| format!(" (did you mean '{c}'?)")).unwrap_or_default()
}

/// Number of single-character changes, exchanges of neighbours included, that
/// turn `a` into `b`; anything above `limit` if there are more.
fn distance(a: &str, b: &str, limit: usize) -> usize {
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    let mut before: Vec<usize> = Vec::new();
    let mut last: Vec<usize> = (0..=b.len()).collect();
    for i in 1..=a.len() {
        let mut row = vec![i; b.len() + 1];
        for j in 1..=b.len() {
            let same = a[i - 1] == b[j - 1];
            row[j] = (last[j - 1] + !same as usize).min(last[j] + 1).min(row[j - 1] + 1);
            if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                row[j] = row[j].min(before[j - 2] + 1);
            }
        }
        if row.iter().all(|&d| d > limit) {
            return limit + 1;
        }
        before = std::mem::replace(&mut last, row);
    }
    last[b.len()]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn closest_name() {
        let names = ["vdd", "vss", "width", "length", "nfet_01v8", "nfet_01v8_lvt"];
        let ask = |w| did_you_mean(w, names.into_iter());
        assert_eq!(ask("widht"), " (did you mean 'width'?)");
        assert_eq!(ask("vddd"), " (did you mean 'vdd'?)");
        assert_eq!(ask("nfet_01v8_ltv"), " (did you mean 'nfet_01v8_lvt'?)");
        assert_eq!(ask("capacitor"), "");
        assert_eq!(ask(""), "");
        assert_eq!(did_you_mean("ab", ["ac", "aa"].into_iter()), " (did you mean 'aa'?)");
        assert_eq!(did_you_mean("tahn", ["tan", "tanh"].into_iter()), " (did you mean 'tanh'?)");
        let kit = ["kit__rf_nfet_01v8", "kit__nfet_01v8", "kit__nfet_01v8_lvt"];
        assert_eq!(did_you_mean("nfet_01v8", kit.into_iter()), " (did you mean 'kit__nfet_01v8'?)");
        assert_eq!(did_you_mean("fet_01v8", kit.into_iter()), "");
    }
}
