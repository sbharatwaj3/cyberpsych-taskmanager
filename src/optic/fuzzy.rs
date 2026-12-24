//! Case-insensitive subsequence matching.

use crate::contracts::*;

/// How well a name matches. Later variants are better.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Quality {
    Scattered,
    WordStart,
    Contiguous,
    Prefix,
    Exact,
}

/// Best matches first, at most [`FUZZY_RESULT_LIMIT`]. An empty query keeps the rank order
/// the samples already have.
pub fn search(query: &str, processes: &[ProcessSample]) -> Vec<FuzzyMatch> {
    let query: Vec<char> = query.chars().map(lower).collect();
    let mut hits: Vec<_> = processes
        .iter()
        .filter_map(|p| Some((quality(&query, &p.name)?, p)))
        .collect();
    if !query.is_empty() {
        let cpu = |p: &ProcessSample| p.cpu_percent.unwrap_or(f32::NEG_INFINITY);
        hits.sort_by(|(qa, a), (qb, b)| {
            qb.cmp(qa)
                .then(cpu(b).total_cmp(&cpu(a)))
                .then(a.identity.pid.cmp(&b.identity.pid))
        });
    }
    hits.into_iter()
        .take(FUZZY_RESULT_LIMIT)
        .map(|(_, p)| FuzzyMatch {
            identity: p.identity.clone(),
            name: p.name.clone(),
            cpu_percent: p.cpu_percent,
            memory_bytes: p.memory_bytes,
        })
        .collect()
}

/// One char in, one char out, so positions line up with the original name.
fn lower(c: char) -> char {
    c.to_lowercase().next().unwrap_or(c)
}

fn quality(query: &[char], name: &str) -> Option<Quality> {
    let original: Vec<char> = name.chars().collect();
    let name: Vec<char> = original.iter().copied().map(lower).collect();
    let mut rest = name.iter();
    if !query.iter().all(|q| rest.any(|n| n == q)) {
        return None;
    }
    Some(if let Some(tail) = name.strip_prefix(query) {
        if tail.is_empty() || tail == ['.', 'e', 'x', 'e'] {
            Quality::Exact
        } else {
            Quality::Prefix
        }
    } else if name.windows(query.len()).any(|w| w == query) {
        Quality::Contiguous
    } else if matches_word_starts(query, &name, &original) {
        Quality::WordStart
    } else {
        Quality::Scattered
    })
}

/// Whether every query char can land on the start of a word or right after the previous one.
fn matches_word_starts(query: &[char], name: &[char], original: &[char]) -> bool {
    let starts_word = |i: usize| {
        i == 0
            || !original[i - 1].is_alphanumeric()
            || (original[i - 1].is_lowercase() && original[i].is_uppercase())
    };
    // Every position (ascending) where the part of the query read so far can end.
    let mut ends: Option<Vec<usize>> = None;
    for q in query {
        let next = (0..name.len())
            .filter(|&i| name[i] == *q)
            .filter(|&i| match &ends {
                None => starts_word(i),
                Some(ends) => {
                    (starts_word(i) && ends.first().is_some_and(|&e| e < i))
                        || (i > 0 && ends.binary_search(&(i - 1)).is_ok())
                }
            })
            .collect();
        ends = Some(next);
    }
    ends.is_some_and(|e| !e.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn process(pid: u32, name: &str, cpu: Option<f32>) -> ProcessSample {
        let mut p = fixtures::processes(SourceKind::Live).remove(0);
        p.identity = fixtures::identity(SourceKind::Live, pid);
        p.name = name.into();
        p.cpu_percent = cpu;
        p
    }

    fn pids(query: &str, processes: &[ProcessSample]) -> Vec<u32> {
        search(query, processes)
            .iter()
            .map(|m| m.identity.pid)
            .collect()
    }

    #[test]
    fn match_quality_outranks_cpu_load() {
        let all = [
            process(1, "sxyxnxc", Some(900.0)),
            process(2, "Super_Yellow-Nice.Cat", Some(500.0)),
            process(3, "resync", Some(90.0)),
            process(4, "syncthing", Some(50.0)),
            process(5, "SYNC", Some(0.0)),
            process(6, "nothing", Some(999.0)),
        ];
        assert_eq!(pids("sync", &all), [5, 4, 3, 2, 1]);
        assert_eq!(pids("SyNc", &all), [5, 4, 3, 2, 1]);
    }

    #[test]
    fn exact_ignores_the_exe_suffix() {
        let all = [
            process(1, "chrome_crashpad.exe", Some(50.0)),
            process(2, "Chrome.exe", Some(1.0)),
        ];
        assert_eq!(pids("chrome", &all), [2, 1]);
    }

    #[test]
    fn word_starts_include_camel_case_and_need_no_greedy_luck() {
        let all = [
            process(1, "wxxt", Some(99.0)),
            process(2, "WindowsTerminal.exe", Some(1.0)),
            process(3, "axxb", Some(99.0)),
            // A greedy match stops at the `b` inside `xb` and would call this scattered.
            process(4, "a_xb_b", Some(1.0)),
        ];
        assert_eq!(pids("wt", &all), [2, 1]);
        assert_eq!(pids("ab", &all), [4, 3]);
    }

    #[test]
    fn ties_break_on_cpu_then_pid_with_unknown_cpu_last() {
        let all = [
            process(9, "node", None),
            process(8, "node", Some(0.0)),
            process(7, "node", Some(3.0)),
            process(6, "node", Some(3.0)),
        ];
        assert_eq!(pids("node", &all), [6, 7, 8, 9]);
    }

    #[test]
    fn at_most_ten_and_an_empty_query_keeps_rank_order() {
        let all = fixtures::processes(SourceKind::Live);
        let ranked: Vec<_> = all.iter().take(10).map(|p| p.identity.pid).collect();
        assert_eq!(pids("", &all), ranked);
        let many: Vec<_> = (1..50).map(|i| process(i, "worker", None)).collect();
        assert_eq!(pids("work", &many), (1..=10).collect::<Vec<_>>());
    }

    #[test]
    fn odd_text_is_safe() {
        let all = fixtures::processes(SourceKind::Live);
        assert_eq!(pids("日プ", &all), [4105]);
        assert!(pids("zzzz", &all).is_empty());
        assert!(pids(&"a".repeat(500), &all).is_empty());
        assert!(pids("x", &[process(1, "", None)]).is_empty());
    }
}
