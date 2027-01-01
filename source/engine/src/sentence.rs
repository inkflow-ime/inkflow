use super::*;
use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};

/// Links refer only to retained nodes. No candidate strings are copied during expansion.
#[derive(Clone, Copy)]
struct Node {
    prev: usize,
    edge: usize,
    score: f64,
}

impl Node {
    fn compare(a: &Self, b: &Self) -> Ordering {
        b.score
            .total_cmp(&a.score)
            .then(a.edge.cmp(&b.edge))
            .then(a.prev.cmp(&b.prev))
    }
}

fn best(rows: &mut Vec<Node>, limit: usize) {
    if rows.len() > limit {
        rows.select_nth_unstable_by(limit, Node::compare);
        rows.truncate(limit);
    }
    rows.sort_unstable_by(Node::compare);
}

/// Keep distinct histories that can change the next transition. The remaining
/// slots compete by score, so multiple predecessors of one word can survive.
fn prune(
    rows: &mut Vec<Node>,
    arena: &[Node],
    word_ids: &[usize],
    opts: &Options<'_>,
    histories: &mut HashMap<(usize, usize), Node>,
) {
    let reserve = opts.reserve.min(opts.beam);
    let keyed = !word_ids.is_empty() || !opts.transitions.is_empty();
    // Usually the highest scoring beam already contains enough distinct
    // histories. Partition first and touch the long tail only on a shortage.
    let width = rows.len().min(opts.beam);
    if width < rows.len() {
        rows.select_nth_unstable_by(width, Node::compare);
    }
    rows[..width].sort_unstable_by(Node::compare);
    let cutoff = rows
        .first()
        .and_then(|top| opts.prune_gap.map(|gap| top.score - gap));
    let keep = cutoff.map_or(width, |min| {
        rows[..width].partition_point(|n| n.score >= min)
    });
    if !keyed || reserve == 0 || keep == rows.len() {
        rows.truncate(keep);
        return;
    }
    let history = |node: &Node| {
        let last = if opts.transitions.is_empty() {
            word_ids[node.edge]
        } else {
            node.edge
        };
        let prior = if opts.trigram.is_some() && node.prev != 0 {
            word_ids[arena[node.prev].edge] + 1
        } else {
            0
        };
        (last, prior)
    };
    histories.clear();
    for &node in &rows[..keep] {
        histories.entry(history(&node)).or_insert(node);
        if histories.len() == reserve {
            rows.truncate(keep);
            return;
        }
    }
    for &node in &rows[keep..] {
        histories
            .entry(history(&node))
            .and_modify(|old| {
                if Node::compare(&node, old).is_lt() {
                    *old = node;
                }
            })
            .or_insert(node);
    }
    rows.truncate(keep);
    let mut protected: Vec<_> = histories.values().copied().collect();
    best(&mut protected, reserve);
    // Only replace low-ranked slots, never append a protected path twice.
    let mut free = opts.beam - protected.len();
    rows.retain(|node| {
        if protected
            .binary_search_by(|p| Node::compare(p, node))
            .is_ok()
            || free == 0
        {
            return false;
        }
        free -= 1;
        true
    });
    rows.extend(protected);
    rows.sort_unstable_by(Node::compare);
}

/// The graph is already forward reachable. Find the furthest multi-edge
/// endpoint, then skip dead branches without renumbering script-visible IDs.
/// Single edges (including a whole-key direct hit) are returned by the caller.
pub(super) fn solve(
    graph: &[Vec<Lexeme>],
    scorer: &dyn Scorer,
    spacing: Spacing,
    opts: &Options<'_>,
) -> Vec<Candidate> {
    let n = graph.len().saturating_sub(1);
    let Some(end) = graph.iter().skip(1).flatten().map(|e| e.span.end).max() else {
        return Vec::new();
    };
    let mut useful = vec![false; n + 1];
    useful[end] = true;
    let mut incoming = vec![Vec::new(); end + 1];
    let flat: Vec<_> = graph.iter().flatten().collect();
    for (id, e) in flat.iter().enumerate().rev() {
        if useful[e.span.end] && !(e.span.start == 0 && e.span.end == end) {
            useful[e.span.start] = true;
            incoming[e.span.end].push(id);
        }
    }
    let transitions: HashMap<_, _> = opts
        .transitions
        .iter()
        .map(|&(a, b, v)| ((a, b), v))
        .collect();
    let mut ids = Vec::new();
    if opts.model.is_some() || opts.trigram.is_some() {
        let mut words = HashMap::new();
        for e in &flat {
            let next = words.len();
            ids.push(*words.entry(e.text.as_str()).or_insert(next));
        }
    }

    // Cache a boundary ID per retained path. The inner beam loop must not
    // decode the same UTF-8 word for every predecessor and successor.
    let mut tails = Vec::new();
    if let Some(table) = opts.context {
        tails.push(table.id(opts.previous.chars().next_back()));
    }
    let mut histories = HashMap::new();
    let mut arena = vec![Node {
        prev: 0,
        edge: usize::MAX,
        score: 0.,
    }];
    let mut ranges = vec![0..0; end + 1];
    ranges[0] = 0..1;
    let mut rows = Vec::new();
    for (dest, edges) in incoming.iter().enumerate().skip(1) {
        if edges.is_empty() {
            continue;
        }
        rows.clear();
        for &edge in edges.iter().rev() {
            let e = flat[edge];
            let start = e.span.start;
            let exact = matches!(e.phonetic, Some(Kind::Exact | Kind::Alias));
            let context = opts.context.filter(|_| e.phonetic.is_some() && e.source != "abbreviation");
            let bias = if exact { opts.exact_bias } else { opts.word_bias };
            let mut own = scorer.score(e) + if start == 0 { 0. } else { bias };
            let head = context.map(|table| {
                let (head, internal) = table.word(&e.text);
                own += opts.char_weight * internal;
                (table, head)
            });
            for prev in ranges[start].clone() {
                let node = arena[prev];
                let previous = if prev == 0 {
                    opts.previous
                } else {
                    &flat[node.edge].text
                };
                let before = if prev == 0 {
                    opts.before
                } else if opts.trigram.is_some() && node.prev != 0 {
                    &flat[arena[node.prev].edge].text
                } else {
                    opts.previous
                };
                let mut score = node.score + own + opts.gain(before, previous, &e.text);
                if let Some((table, id)) = head {
                    score += opts.char_weight * table.score(tails[prev], id);
                }
                if !transitions.is_empty()
                    && let Some(gain) = transitions.get(&(node.edge, edge))
                {
                    score += gain;
                }
                rows.push(Node { prev, edge, score });
            }
        }
        if dest == end {
            break;
        }
        prune(&mut rows, &arena, &ids, opts, &mut histories);
        let first = arena.len();
        if let Some(table) = opts.context {
            tails.extend(rows.iter().map(|row| {
                let edge = flat[row.edge];
                table.id(edge.phonetic.and_then(|_| edge.text.chars().next_back()))
            }));
        }
        arena.extend_from_slice(&rows);
        ranges[dest] = first..arena.len();
    }
    // Several segmentations can yield the same reading and visible text.
    // Keep bounded alternatives until restoration, then fill unused slots.
    best(&mut rows, opts.beam * 4);
    let limit = if end == n { opts.beam } else { opts.nbest };
    let mut results = Vec::new();
    let mut path = Vec::new();
    let mut seen = HashSet::new();
    for node in rows {
        path.clear();
        let mut current = node;
        loop {
            path.push(flat[current.edge]);
            if current.prev == 0 {
                break;
            }
            current = arena[current.prev];
        }
        path.reverse();
        let cand = restore(&path, node.score, spacing);
        let personal = cand
            .parts
            .iter()
            .any(|p| !p.learnable || p.phonetic.is_none());
        if seen.insert((
            cand.text.clone(),
            cand.reading.clone(),
            cand.boundaries.clone(),
            personal.then(|| cand.parts.clone()),
        )) {
            results.push(cand);
            if results.len() >= limit {
                break;
            }
        }
    }
    results
}
