//! Intra-line emphasis: which parts of a changed line actually changed.
//!
//! The diff itself pairs deleted and added lines; this narrows the pair down to
//! the characters that differ, snapped outward to token boundaries so the
//! underline covers whole words instead of half of them.

use std::ops::Range;

/// Above this many characters a line is not worth diffing character by
/// character; the pair is shown unemphasised instead of stalling the frame.
const MAX_EMPHASIS_LEN: usize = 4096;

/// Most changed regions worth underlining in one line. Beyond this the line is
/// mangled beyond recognition and one coarse range reads better.
const MAX_REGIONS: usize = 16;

/// Returns byte ranges of `old` and `new` that differ.
///
/// Ranges are sorted, non-overlapping and snapped to token boundaries; both are
/// empty when the lines differ only in whitespace at the edges or are identical.
pub fn emphasis(old: &str, new: &str) -> (Vec<Range<usize>>, Vec<Range<usize>>) {
    if old == new || old.len() > MAX_EMPHASIS_LEN || new.len() > MAX_EMPHASIS_LEN {
        return (Vec::new(), Vec::new());
    }

    let old_offsets = char_offsets(old);
    let new_offsets = char_offsets(new);

    let mut old_regions = Vec::new();
    let mut new_regions = Vec::new();

    for op in similar::TextDiff::from_chars(old, new).ops() {
        if matches!(op.tag(), similar::DiffTag::Equal) {
            continue;
        }
        let (old_range, new_range) = (op.old_range(), op.new_range());
        if !old_range.is_empty() {
            old_regions.push(to_bytes(&old_offsets, old_range));
        }
        if !new_range.is_empty() {
            new_regions.push(to_bytes(&new_offsets, new_range));
        }
    }

    (snap_all(old, old_regions), snap_all(new, new_regions))
}

fn char_offsets(text: &str) -> Vec<usize> {
    let mut offsets: Vec<usize> = text.char_indices().map(|(index, _)| index).collect();
    offsets.push(text.len());
    offsets
}

fn to_bytes(offsets: &[usize], chars: Range<usize>) -> Range<usize> {
    let start = offsets[chars.start.min(offsets.len() - 1)];
    let end = offsets[chars.end.min(offsets.len() - 1)];
    start..end.max(start)
}

fn is_token_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// Grow each region to cover the whole token it touches, then merge overlaps.
fn snap_all(text: &str, regions: Vec<Range<usize>>) -> Vec<Range<usize>> {
    if regions.is_empty() {
        return regions;
    }

    let mut snapped: Vec<Range<usize>> = regions
        .into_iter()
        .map(|region| {
            let mut snapped = snap(text, region);
            if !snapped.is_empty() && text[snapped.clone()].trim().is_empty() {
                widen_over_whitespace(text, &mut snapped.start, &mut snapped.end);
            }
            snapped
        })
        .collect();
    snapped.sort_by_key(|region| region.start);

    let mut merged: Vec<Range<usize>> = Vec::with_capacity(snapped.len());
    for region in snapped {
        match merged.last_mut() {
            Some(last) if region.start <= last.end => last.end = last.end.max(region.end),
            _ => merged.push(region),
        }
    }

    if merged.len() > MAX_REGIONS {
        // Coarser than the real diff, but bounded: one range across everything.
        let start = merged.first().map_or(0, |region| region.start);
        let end = merged.last().map_or(text.len(), |region| region.end);
        return std::iter::once(start..end).collect();
    }
    merged
}

fn snap(text: &str, region: Range<usize>) -> Range<usize> {
    let mut start = region.start;
    let mut end = region.end;

    // Walk backwards over the token the region starts inside.
    for (index, c) in text[..start].char_indices().rev() {
        if is_token_char(c) || c == '-' || c == '.' {
            start = index;
        } else {
            break;
        }
    }
    // And forwards over the token it ends inside.
    let mut cursor = end;
    while cursor < text.len() {
        let c = text[cursor..].chars().next().expect("cursor is a boundary");
        if is_token_char(c) || c == '-' || c == '.' {
            cursor += c.len_utf8();
            end = cursor;
        } else {
            break;
        }
    }

    start..end
}

/// A change that is pure whitespace has no token to snap to; widen it until it
/// touches a word on both sides, otherwise the underline would be invisible.
fn widen_over_whitespace(text: &str, start: &mut usize, end: &mut usize) {
    let mut left = *start;
    while let Some(c) = text[..left].chars().next_back() {
        if !c.is_whitespace() {
            break;
        }
        left -= c.len_utf8();
    }
    while let Some(c) = text[..left].chars().next_back() {
        if !is_token_char(c) {
            break;
        }
        left -= c.len_utf8();
    }

    let mut right = *end;
    while let Some(c) = text[right..].chars().next() {
        if !c.is_whitespace() {
            break;
        }
        right += c.len_utf8();
    }
    while let Some(c) = text[right..].chars().next() {
        if !is_token_char(c) {
            break;
        }
        right += c.len_utf8();
    }

    *start = left;
    *end = right;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text<'a>(value: &'a str, region: &Range<usize>) -> &'a str {
        &value[region.clone()]
    }

    #[test]
    fn identical_lines_have_no_emphasis() {
        let (old, new) = emphasis("let x = 1;", "let x = 1;");
        assert!(old.is_empty() && new.is_empty());
    }

    #[test]
    fn emphasises_the_changed_word_only() {
        let (old, new) = emphasis("let value = 1;", "let another = 1;");
        assert_eq!(old.len(), 1);
        assert_eq!(new.len(), 1);
        assert_eq!(text("let value = 1;", &old[0]), "value");
        assert_eq!(text("let another = 1;", &new[0]), "another");
    }

    #[test]
    fn pure_insertion_emphasises_only_the_new_side() {
        let (old, new) = emphasis("foo(1);", "foo(1, 2);");
        assert!(old.is_empty(), "old side unchanged: {old:?}");
        assert!(!new.is_empty());
        assert!(text("foo(1, 2);", &new[0]).contains('2'));
    }

    #[test]
    fn pure_deletion_emphasises_only_the_old_side() {
        let (old, new) = emphasis("foo(1, 2);", "foo(1);");
        assert!(!old.is_empty());
        assert!(new.is_empty(), "new side unchanged: {new:?}");
        assert!(text("foo(1, 2);", &old[0]).contains('2'));
    }

    #[test]
    fn whitespace_only_change_widens_to_the_surrounding_words() {
        let old_text = "a  +  b";
        let new_text = "a + b";
        let (old, new) = emphasis(old_text, new_text);
        for region in &old {
            assert!(!text(old_text, region).trim().is_empty(), "{region:?}");
        }
        for region in &new {
            assert!(!text(new_text, region).trim().is_empty(), "{region:?}");
        }
    }

    #[test]
    fn ranges_are_sorted_and_do_not_overlap() {
        let (old, _new) = emphasis(
            "alpha beta gamma delta epsilon",
            "ALPHA beta GAMMA delta EPSILON",
        );
        for pair in old.windows(2) {
            assert!(pair[0].end <= pair[1].start, "overlapping: {old:?}");
        }
    }

    #[test]
    fn very_long_lines_are_skipped() {
        let long = "x".repeat(MAX_EMPHASIS_LEN + 1);
        let (old, new) = emphasis(&long, &format!("{long}y"));
        assert!(old.is_empty() && new.is_empty());
    }

    #[test]
    fn multibyte_characters_stay_on_char_boundaries() {
        let old_text = "привет мир";
        let new_text = "привет свет";
        let (old, new) = emphasis(old_text, new_text);
        assert_eq!(old.len(), 1);
        assert_eq!(new.len(), 1);
        assert_eq!(&old_text[old[0].clone()], "мир");
        assert_eq!(&new_text[new[0].clone()], "свет");
    }
}
