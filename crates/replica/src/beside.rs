//! The pane beside another in a window's layout: where focus goes for
//! "the pane to the left", from the cells tmux gave each pane.
//!
//! The pane beside is one whose edge faces the pane's own across the
//! divider and whose rows (or columns) overlap its own. Of several, it is
//! the one focused most recently, and otherwise the topmost (or leftmost).
//! At the window's edge there is none: focus does not wrap around to the
//! far side, as it would with tmux's own `select-pane -L`.

/// A side of a pane.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Side {
    Left,
    Right,
    Up,
    Down,
}

/// The pane of `panes` on `side` of `from`, both in one window. `recent`
/// is panes by when they were focused, newest first; a pane it does not
/// name was focused before all it names. For a zoomed pane, `from` is
/// where the layout has it (see [`unzoomed`]).
pub fn beside(from: &api::Pane, side: Side, panes: &[api::Pane], recent: &[u32]) -> Option<u32> {
    // A pane's extent along the side's axis, and across it.
    let spans = |p: &api::Pane| match side {
        Side::Left | Side::Right => ((p.left, p.width), (p.top, p.height)),
        Side::Up | Side::Down => ((p.top, p.height), (p.left, p.width)),
    };
    let ((at, len), (start, size)) = spans(from);
    panes
        .iter()
        .filter(|q| q.id != from.id && q.window == from.window)
        .filter_map(|q| {
            let ((q_at, q_len), (q_start, q_size)) = spans(q);
            // One cell between the two is tmux's divider.
            let faces = match side {
                Side::Left | Side::Up => q_at + q_len + 1 == at,
                Side::Right | Side::Down => at + len + 1 == q_at,
            };
            let overlaps = q_start < start + size && start < q_start + q_size;
            let age = recent
                .iter()
                .position(|r| *r == q.id)
                .unwrap_or(recent.len());
            (faces && overlaps).then_some(((age, q_start), q.id))
        })
        .min()
        .map(|(_, id)| id)
}

/// A zoomed pane where its window's layout has it. tmux reports a zoomed
/// pane as filling the window and the others where they were, so its own
/// place is the one the others leave free.
pub fn unzoomed(zoomed: &api::Pane, window: &api::Window, panes: &[api::Pane]) -> api::Pane {
    let others: Vec<&api::Pane> = panes
        .iter()
        .filter(|q| q.id != zoomed.id && q.window == zoomed.window)
        .collect();
    // A pane's cells, with the divider on its right and below it.
    let within = |q: &api::Pane, x: u32, y: u32| {
        (q.left..=q.left + q.width).contains(&x) && (q.top..=q.top + q.height).contains(&y)
    };
    // The free place starts at the window's edge or past a divider.
    let starts = |edge: fn(&api::Pane) -> u32| {
        let mut v: Vec<u32> = others.iter().map(|q| edge(q) + 1).collect();
        v.push(0);
        v.sort_unstable();
        v
    };
    let (xs, ys) = (starts(|q| q.left + q.width), starts(|q| q.top + q.height));
    let corner = ys
        .iter()
        .filter(|y| **y < window.height)
        .flat_map(|y| xs.iter().map(move |x| (*x, *y)))
        .find(|(x, y)| *x < window.width && !others.iter().any(|q| within(q, *x, *y)));
    let Some((left, top)) = corner else {
        return zoomed.clone();
    };
    // It ends at the window's edge or before the next pane's divider.
    let right = others
        .iter()
        .filter(|q| q.left > left && (q.top..=q.top + q.height).contains(&top))
        .map(|q| q.left - 1)
        .min()
        .unwrap_or(window.width);
    let bottom = others
        .iter()
        .filter(|q| q.top > top && (q.left..=q.left + q.width).contains(&left))
        .map(|q| q.top - 1)
        .min()
        .unwrap_or(window.height);
    api::Pane {
        left,
        top,
        width: right.saturating_sub(left),
        height: bottom.saturating_sub(top),
        ..zoomed.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pane(id: u32, left: u32, top: u32, width: u32, height: u32) -> api::Pane {
        api::Pane {
            id,
            left,
            top,
            width,
            height,
            ..api::Pane::default()
        }
    }

    #[test]
    fn the_pane_beside_is_across_the_divider_and_none_is_past_the_edge() {
        // 81x25 in four: %0 top left, %1 top right, %2 bottom left, %3
        // bottom right.
        let panes = [
            pane(0, 0, 0, 40, 12),
            pane(1, 41, 0, 40, 12),
            pane(2, 0, 13, 40, 12),
            pane(3, 41, 13, 40, 12),
        ];
        let go = |from: usize, side| beside(&panes[from], side, &panes, &[]);
        assert_eq!(go(0, Side::Right), Some(1));
        assert_eq!(go(0, Side::Down), Some(2));
        assert_eq!(go(3, Side::Left), Some(2));
        assert_eq!(go(3, Side::Up), Some(1));
        // The edge: no wrapping to the far side.
        assert_eq!(go(0, Side::Left), None);
        assert_eq!(go(0, Side::Up), None);
        assert_eq!(go(3, Side::Right), None);
        assert_eq!(go(3, Side::Down), None);
        // A pane of another window is never beside.
        let mut other = pane(9, 41, 0, 40, 12);
        other.window = 7;
        assert_eq!(beside(&panes[0], Side::Right, &[other], &[]), None);
    }

    #[test]
    fn a_zoomed_pane_is_placed_where_the_others_leave_room() {
        let window = api::Window {
            width: 100,
            height: 30,
            ..api::Window::default()
        };
        // %0 fills the left; on the right %1, and under it %2 beside %3.
        let panes = [
            pane(0, 0, 0, 49, 30),
            pane(1, 50, 0, 50, 9),
            pane(2, 50, 10, 24, 20),
            pane(3, 75, 10, 25, 20),
        ];
        for at in 0..panes.len() {
            // Zoomed, tmux reports the pane as the whole window.
            let mut reported = panes.to_vec();
            reported[at] = pane(panes[at].id, 0, 0, 100, 30);
            assert_eq!(
                unzoomed(&reported[at], &window, &reported),
                panes[at],
                "%{at}"
            );
        }
        // The only pane of a window is where it is.
        let alone = pane(0, 0, 0, 100, 30);
        assert_eq!(
            unzoomed(&alone, &window, std::slice::from_ref(&alone)),
            alone
        );
    }

    #[test]
    fn of_several_panes_beside_the_one_focused_last_is_taken() {
        // %0 fills the left; %1 above %2 on the right.
        let panes = [
            pane(0, 0, 0, 49, 30),
            pane(1, 50, 0, 50, 14),
            pane(2, 50, 15, 50, 15),
        ];
        // Never focused: the topmost.
        assert_eq!(beside(&panes[0], Side::Right, &panes, &[]), Some(1));
        // Left from the lower pane and right again comes back to it.
        assert_eq!(beside(&panes[2], Side::Left, &panes, &[2]), Some(0));
        assert_eq!(beside(&panes[0], Side::Right, &panes, &[0, 2]), Some(2));
        assert_eq!(beside(&panes[0], Side::Right, &panes, &[0, 1, 2]), Some(1));
        // Up and down stay in the column.
        assert_eq!(beside(&panes[1], Side::Down, &panes, &[]), Some(2));
        assert_eq!(beside(&panes[0], Side::Down, &panes, &[]), None);
    }
}
