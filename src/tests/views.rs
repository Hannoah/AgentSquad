//! Attention sort, split view layout and the command palette.
use crate::app::{palette_matches, split_rects_for, PALETTE_ITEMS};
use crate::config::{attention_order, attention_rank, FilterLive};
use ratatui::layout::Rect;

#[test]
fn attention_order_puts_what_wants_you_first_and_keeps_the_rest() {
    let idle = FilterLive::default();
    let running = FilterLive {
        running: true,
        ..idle
    };
    let waiting = FilterLive {
        running: true,
        waiting: true,
        ..idle
    };
    let done = FilterLive {
        running: true,
        done_unseen: true,
        ..idle
    };
    let failed = FilterLive {
        failed: true,
        ..idle
    };
    assert!(attention_rank(&waiting) < attention_rank(&failed));
    assert!(attention_rank(&failed) < attention_rank(&done));
    assert!(attention_rank(&done) < attention_rank(&running));
    assert!(attention_rank(&running) < attention_rank(&idle));
    let live = [idle, running, done, waiting, running, idle];
    // Stable: equal ranks keep their order.
    assert_eq!(
        attention_order(&[0, 1, 2, 3, 4, 5], &live),
        vec![3, 2, 1, 4, 0, 5]
    );
}

#[test]
fn split_tiles_cover_the_pane_without_overlap() {
    let pane = Rect::new(30, 0, 120, 40);
    for n in 2..=4 {
        let rects = split_rects_for(pane, n);
        assert!(rects.len() >= n);
        let area: u32 = rects[..n]
            .iter()
            .map(|r| u32::from(r.width) * u32::from(r.height))
            .sum();
        assert_eq!(area, u32::from(pane.width) * u32::from(pane.height), "{n}");
        for (i, a) in rects[..n].iter().enumerate() {
            assert!(pane.contains(a.as_position()), "{n}: {a:?}");
            for b in &rects[i + 1..n] {
                assert!(a.intersection(*b).is_empty(), "{n}: {a:?} {b:?}");
            }
        }
    }
    // Two tiles go side by side when wide, stacked when narrow.
    let wide = split_rects_for(pane, 2);
    assert_eq!(wide[0].y, wide[1].y);
    let narrow = split_rects_for(Rect::new(0, 0, 60, 40), 2);
    assert_eq!(narrow[0].x, narrow[1].x);
}

#[test]
fn palette_finds_actions_by_words_or_key() {
    let all = palette_matches("");
    assert_eq!(all.len(), PALETTE_ITEMS.len());
    let label = |i: usize| PALETTE_ITEMS[i].label;
    let hits = palette_matches("split");
    assert_eq!(label(hits[0]), "Toggle split view");
    // Several words, any order and case.
    let hits = palette_matches("WORKTREE merge");
    assert_eq!(hits.len(), 1);
    assert_eq!(label(hits[0]), "Merge worktree agent back");
    // A label starting with the word ranks above one merely containing it.
    let hits = palette_matches("find");
    assert!(label(hits[0]).starts_with("Find"));
    // The key itself works too.
    assert!(palette_matches("J")
        .iter()
        .any(|&i| label(i) == "Merge worktree agent back"));
    assert!(palette_matches("zzzz").is_empty());
    // Every action replays a distinct key.
    let mut keys: Vec<_> = PALETTE_ITEMS
        .iter()
        .map(|i| format!("{:?}", i.key))
        .collect();
    keys.sort();
    keys.dedup();
    assert_eq!(keys.len(), PALETTE_ITEMS.len());
}
