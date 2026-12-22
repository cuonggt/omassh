//! Search is local to the rendering terminal. Ghostty tracks a match through
//! reflow and eviction. Never retain the grid references returned by a feed.
use super::*;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FindStatus {
    pub total: usize,
    /// One-based, newest first. Zero means no match is selected yet.
    pub current: usize,
    pub pending: bool,
    pub failed: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    Older,
    Newer,
}

impl Vt {
    pub fn find(&mut self, needle: &str, step: Option<Direction>) -> FindStatus {
        // SAFETY: the Vt owns the handle. All access, including drops, runs
        // under the same terminal mutex. Ghostty copies the needle.
        unsafe {
            if needle.is_empty() {
                ghostty_search_free(self.search);
                self.search = std::ptr::null_mut();
                return FindStatus::default();
            }
            let failed = FindStatus {
                failed: true,
                ..Default::default()
            };
            if self.search.is_null()
                && ghostty_search_new(std::ptr::null(), &mut self.search, self.term)
                    != GHOSTTY_SUCCESS
            {
                return failed;
            }
            let search = self.search;
            let text = GhosttyString {
                ptr: needle.as_ptr(),
                len: needle.len(),
            };
            if ghostty_search_set(search, GHOSTTY_SEARCH_OPT_NEEDLE, (&raw const text).cast())
                != GHOSTTY_SUCCESS
                || ghostty_search_feed(search) != GHOSTTY_SUCCESS
            {
                return failed;
            }
            // Yield between chunks of a large history, so new output and
            // keystrokes never have to wait for a complete search.
            let started = Instant::now();
            let mut status = GHOSTTY_SEARCH_STATUS_RUNNING;
            loop {
                if ghostty_search_tick(search, &mut status) != GHOSTTY_SUCCESS {
                    return failed;
                }
                if status == GHOSTTY_SEARCH_STATUS_COMPLETE
                    || started.elapsed() >= Duration::from_millis(2)
                {
                    break;
                }
                if status == GHOSTTY_SEARCH_STATUS_FEED_REQUIRED
                    && ghostty_search_feed(search) != GHOSTTY_SUCCESS
                {
                    return failed;
                }
            }
            let mut total = 0usize;
            if ghostty_search_get(
                search,
                GHOSTTY_SEARCH_DATA_TOTAL_MATCHES,
                (&raw mut total).cast(),
            ) != GHOSTTY_SUCCESS
            {
                return failed;
            }
            let current = || {
                let mut index = 0usize;
                if ghostty_search_get(
                    search,
                    GHOSTTY_SEARCH_DATA_SELECTED_INDEX,
                    (&raw mut index).cast(),
                ) == GHOSTTY_SUCCESS
                {
                    index + 1
                } else {
                    0
                }
            };
            let pending = status != GHOSTTY_SEARCH_STATUS_COMPLETE;
            if !pending && total > 0 && (step.is_some() || current() == 0) {
                let choice = if step == Some(Direction::Newer) {
                    GHOSTTY_SEARCH_OPT_SELECT_PREV
                } else {
                    GHOSTTY_SEARCH_OPT_SELECT_NEXT
                };
                if ghostty_search_set(search, choice, std::ptr::null()) != GHOSTTY_SUCCESS {
                    return failed;
                }
            }
            FindStatus {
                total,
                current: current(),
                pending,
                failed: false,
            }
        }
    }

    pub(super) fn highlight(&self, rows: &mut [Vec<Cell>]) {
        if self.search.is_null() || self.shared.held_since.is_some() {
            return;
        }
        // SAFETY: fetch all selections and translate them to coordinates
        // before releasing the lock. Query the buffer capacity first.
        unsafe {
            if ghostty_search_feed(self.search) != GHOSTTY_SUCCESS {
                return;
            }
            let mut buffer = GhosttySelectionBuffer::default();
            let key = GHOSTTY_SEARCH_DATA_VIEWPORT_MATCHES;
            if ghostty_search_get(self.search, key, (&raw mut buffer).cast())
                != GHOSTTY_OUT_OF_SPACE
            {
                return;
            }
            let mut hits = vec![GhosttySelection::default(); buffer.len];
            buffer.ptr = hits.as_mut_ptr();
            buffer.cap = hits.len();
            if ghostty_search_get(self.search, key, (&raw mut buffer).cast()) != GHOSTTY_SUCCESS {
                return;
            }
            let top = self.scrollbar().1 as usize;
            let point = |grid: &GhosttyGridRef| {
                let mut p = GhosttyPointCoordinate::default();
                (ghostty_terminal_point_from_grid_ref(
                    self.term,
                    grid,
                    GHOSTTY_POINT_TAG_SCREEN,
                    &mut p,
                ) == GHOSTTY_SUCCESS)
                    .then_some((p.y as usize, p.x as usize))
            };
            let light = self.theme.bg.0 > 128;
            let mut mark = |hit: &GhosttySelection, focus: bool| {
                let (Some(mut a), Some(mut b)) = (point(&hit.start), point(&hit.end)) else {
                    return;
                };
                if a > b {
                    std::mem::swap(&mut a, &mut b)
                }
                for y in a.0.max(top)..(b.0 + 1).min(top + rows.len()) {
                    let row = &mut rows[y - top];
                    let from = if y == a.0 { a.1 } else { 0 };
                    let mut end = if y == b.0 { b.1 + 1 } else { row.len() };
                    if row.get(end - 1).is_some_and(|c| c.wide) {
                        end += 1;
                    }
                    for cell in row.iter_mut().take(end).skip(from).filter(|c| !c.selected) {
                        cell.bg = Some(Rgb::hex(if focus {
                            0xf3c472
                        } else if light {
                            0xc5dcff
                        } else {
                            0x334f79
                        }));
                        cell.fg = Rgb::hex(if focus || light { 0x182031 } else { 0xf3f7ff });
                        cell.faint = false;
                    }
                }
            };
            for hit in &hits[..buffer.len] {
                mark(hit, false)
            }
            let mut selected = GhosttySelection {
                size: size_of::<GhosttySelection>(),
                ..Default::default()
            };
            if ghostty_search_get(
                self.search,
                GHOSTTY_SEARCH_DATA_SELECTED_MATCH,
                (&raw mut selected).cast(),
            ) == GHOSTTY_SUCCESS
            {
                mark(&selected, true)
            }
        }
    }
}
