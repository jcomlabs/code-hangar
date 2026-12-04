use hangar_core::{SessionDiffHunk, SessionDiffLine};

const DIFF_CONTEXT_LINES: usize = 3;
const DIFF_OUTPUT_LINE_CAP: usize = 4_000;
const MAX_MYERS_DISTANCE: usize = 2_048;

pub(crate) struct DiffPreview {
    pub hunks: Vec<SessionDiffHunk>,
    pub added_lines: u64,
    pub removed_lines: u64,
    pub truncated: bool,
}

#[derive(Clone, Copy)]
pub(crate) enum OpKind {
    Context,
    Added,
    Removed,
}

pub(crate) struct DiffOp {
    pub(crate) kind: OpKind,
    pub(crate) content: String,
    old_line: Option<u64>,
    new_line: Option<u64>,
}

pub(crate) fn build_diff(before: &str, after: &str) -> DiffPreview {
    // `str::lines` drops a line's "\r", which made a CRLF -> LF save look like
    // no change at all. Lines keep their "\r" for comparison, so such a line
    // shows as changed, and a note says what changed.
    let before_lines = split_keeping_cr(before);
    let after_lines = split_keeping_cr(after);
    let raw = myers_ops(&before_lines, &after_lines)
        .unwrap_or_else(|| fallback_ops(&before_lines, &after_lines));
    let mut notes = Vec::new();
    if before.ends_with('\n') != after.ends_with('\n') {
        notes.push("The file's last line break changed.");
    }
    if line_ending_kinds(before) != line_ending_kinds(after) {
        notes.push("The line endings changed (Windows CRLF / Unix LF). The text of these lines looks the same.");
    }
    if before.starts_with('\u{FEFF}') != after.starts_with('\u{FEFF}') {
        notes.push("The invisible UTF-8 signature (BOM) at the start of the file changed.");
    }
    hunks_from_ops(raw, &notes, before.ends_with('\n') != after.ends_with('\n'))
}

/// Lines split on "\n" only, each keeping a trailing "\r" if it had one.
fn split_keeping_cr(text: &str) -> Vec<&str> {
    text.split_inclusive('\n')
        .map(|line| line.strip_suffix('\n').unwrap_or(line))
        .collect()
}

/// Which line-ending styles a text uses: (CRLF, bare LF, bare CR).
fn line_ending_kinds(text: &str) -> (bool, bool, bool) {
    let bytes = text.as_bytes();
    let mut kinds = (false, false, false);
    for (index, byte) in bytes.iter().enumerate() {
        match byte {
            b'\r' if bytes.get(index + 1) == Some(&b'\n') => kinds.0 = true,
            b'\r' => kinds.2 = true,
            b'\n' if index == 0 || bytes[index - 1] != b'\r' => kinds.1 = true,
            _ => {}
        }
    }
    kinds
}

fn layer_value(layer: &[isize], distance: usize, diagonal: isize) -> isize {
    let index = diagonal + distance as isize;
    if index < 0 || index as usize >= layer.len() {
        -1
    } else {
        layer[index as usize]
    }
}

pub(crate) fn myers_ops(before: &[&str], after: &[&str]) -> Option<Vec<DiffOp>> {
    let max_distance = before
        .len()
        .saturating_add(after.len())
        .min(MAX_MYERS_DISTANCE);
    let mut layers: Vec<Vec<isize>> = Vec::with_capacity(max_distance + 1);
    for distance in 0..=max_distance {
        let mut layer = vec![-1; distance * 2 + 1];
        let mut diagonal = -(distance as isize);
        while diagonal <= distance as isize {
            let mut x = if distance == 0 {
                0
            } else {
                let previous = &layers[distance - 1];
                if diagonal == -(distance as isize)
                    || (diagonal != distance as isize
                        && layer_value(previous, distance - 1, diagonal - 1)
                            < layer_value(previous, distance - 1, diagonal + 1))
                {
                    layer_value(previous, distance - 1, diagonal + 1)
                } else {
                    layer_value(previous, distance - 1, diagonal - 1) + 1
                }
            };
            if x < 0 {
                diagonal += 2;
                continue;
            }
            let mut y = x - diagonal;
            while (x as usize) < before.len()
                && (y as usize) < after.len()
                && before[x as usize] == after[y as usize]
            {
                x += 1;
                y += 1;
            }
            layer[(diagonal + distance as isize) as usize] = x;
            if x as usize >= before.len() && y as usize >= after.len() {
                layers.push(layer);
                return Some(backtrack_ops(before, after, &layers));
            }
            diagonal += 2;
        }
        layers.push(layer);
    }
    None
}

fn backtrack_ops(before: &[&str], after: &[&str], layers: &[Vec<isize>]) -> Vec<DiffOp> {
    let mut x = before.len() as isize;
    let mut y = after.len() as isize;
    let mut reversed = Vec::new();
    for distance in (1..layers.len()).rev() {
        let diagonal = x - y;
        let previous = &layers[distance - 1];
        let previous_diagonal = if diagonal == -(distance as isize)
            || (diagonal != distance as isize
                && layer_value(previous, distance - 1, diagonal - 1)
                    < layer_value(previous, distance - 1, diagonal + 1))
        {
            diagonal + 1
        } else {
            diagonal - 1
        };
        let previous_x = layer_value(previous, distance - 1, previous_diagonal).max(0);
        let previous_y = previous_x - previous_diagonal;
        while x > previous_x && y > previous_y {
            x -= 1;
            y -= 1;
            reversed.push((OpKind::Context, before[x as usize]));
        }
        if x == previous_x {
            y -= 1;
            reversed.push((OpKind::Added, after[y as usize]));
        } else {
            x -= 1;
            reversed.push((OpKind::Removed, before[x as usize]));
        }
    }
    while x > 0 && y > 0 {
        x -= 1;
        y -= 1;
        reversed.push((OpKind::Context, before[x as usize]));
    }
    while x > 0 {
        x -= 1;
        reversed.push((OpKind::Removed, before[x as usize]));
    }
    while y > 0 {
        y -= 1;
        reversed.push((OpKind::Added, after[y as usize]));
    }
    reversed.reverse();
    number_ops(reversed)
}

fn fallback_ops(before: &[&str], after: &[&str]) -> Vec<DiffOp> {
    let mut prefix = 0usize;
    while prefix < before.len() && prefix < after.len() && before[prefix] == after[prefix] {
        prefix += 1;
    }
    let mut suffix = 0usize;
    while suffix < before.len().saturating_sub(prefix)
        && suffix < after.len().saturating_sub(prefix)
        && before[before.len() - 1 - suffix] == after[after.len() - 1 - suffix]
    {
        suffix += 1;
    }
    let mut raw = Vec::new();
    raw.extend(before[..prefix].iter().map(|line| (OpKind::Context, *line)));
    raw.extend(
        before[prefix..before.len().saturating_sub(suffix)]
            .iter()
            .map(|line| (OpKind::Removed, *line)),
    );
    raw.extend(
        after[prefix..after.len().saturating_sub(suffix)]
            .iter()
            .map(|line| (OpKind::Added, *line)),
    );
    raw.extend(
        before[before.len().saturating_sub(suffix)..]
            .iter()
            .map(|line| (OpKind::Context, *line)),
    );
    number_ops(raw)
}

fn number_ops(raw: Vec<(OpKind, &str)>) -> Vec<DiffOp> {
    let mut old_line = 1u64;
    let mut new_line = 1u64;
    raw.into_iter()
        .map(|(kind, content)| {
            let (old, new) = match kind {
                OpKind::Context => {
                    let result = (Some(old_line), Some(new_line));
                    old_line += 1;
                    new_line += 1;
                    result
                }
                OpKind::Removed => {
                    let result = (Some(old_line), None);
                    old_line += 1;
                    result
                }
                OpKind::Added => {
                    let result = (None, Some(new_line));
                    new_line += 1;
                    result
                }
            };
            DiffOp {
                kind,
                // The "\r" only mattered for the comparison; it is invisible when shown.
                content: content.strip_suffix('\r').unwrap_or(content).to_string(),
                old_line: old,
                new_line: new,
            }
        })
        .collect()
}

fn hunks_from_ops(ops: Vec<DiffOp>, notes: &[&str], newline_changed: bool) -> DiffPreview {
    let added_lines = ops
        .iter()
        .filter(|line| matches!(line.kind, OpKind::Added))
        .count() as u64;
    let removed_lines = ops
        .iter()
        .filter(|line| matches!(line.kind, OpKind::Removed))
        .count() as u64;
    let changed = ops
        .iter()
        .enumerate()
        .filter_map(|(index, line)| (!matches!(line.kind, OpKind::Context)).then_some(index))
        .collect::<Vec<_>>();
    let mut ranges: Vec<(usize, usize)> = Vec::new();
    for index in changed {
        let start = index.saturating_sub(DIFF_CONTEXT_LINES);
        let end = (index + DIFF_CONTEXT_LINES + 1).min(ops.len());
        if let Some(last) = ranges.last_mut().filter(|last| start <= last.1) {
            last.1 = last.1.max(end);
        } else {
            ranges.push((start, end));
        }
    }
    let mut retained = 0usize;
    let mut truncated = false;
    let mut hunks = Vec::new();
    for (start, end) in ranges {
        if retained >= DIFF_OUTPUT_LINE_CAP {
            truncated = true;
            break;
        }
        let keep_end = end.min(start + DIFF_OUTPUT_LINE_CAP.saturating_sub(retained));
        truncated |= keep_end < end;
        let slice = &ops[start..keep_end];
        let old_start = slice.iter().find_map(|line| line.old_line).unwrap_or(1);
        let new_start = slice.iter().find_map(|line| line.new_line).unwrap_or(1);
        let old_count = slice.iter().filter(|line| line.old_line.is_some()).count();
        let new_count = slice.iter().filter(|line| line.new_line.is_some()).count();
        let lines = slice
            .iter()
            .map(|line| SessionDiffLine {
                kind: match line.kind {
                    OpKind::Context => "context",
                    OpKind::Added => "added",
                    OpKind::Removed => "removed",
                }
                .to_string(),
                content: line.content.clone(),
                old_line: line.old_line,
                new_line: line.new_line,
            })
            .collect();
        retained += slice.len();
        hunks.push(SessionDiffHunk {
            header: format!("@@ -{old_start},{old_count} +{new_start},{new_count} @@"),
            old_start: Some(old_start),
            new_start: Some(new_start),
            lines,
        });
        if truncated {
            break;
        }
    }
    let mut notes = notes.to_vec();
    if truncated {
        notes.push("Additional diff lines were omitted by the local review limit.");
    }
    if !notes.is_empty() {
        let note = notes.join(" ");
        if let Some(last) = hunks.last_mut() {
            last.lines.push(SessionDiffLine {
                kind: "note".to_string(),
                content: note.to_string(),
                old_line: None,
                new_line: None,
            });
        } else {
            hunks.push(SessionDiffHunk {
                header: "File boundary change".to_string(),
                old_start: None,
                new_start: None,
                lines: vec![SessionDiffLine {
                    kind: "note".to_string(),
                    content: note.to_string(),
                    old_line: None,
                    new_line: None,
                }],
            });
        }
    }
    DiffPreview {
        hunks,
        added_lines: added_lines + u64::from(newline_changed),
        removed_lines: removed_lines + u64::from(newline_changed),
        truncated,
    }
}
