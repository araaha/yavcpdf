//! Finding text across the document. Pages are scanned as their text arrives.
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use crate::text::PageText;

use crate::view::{Anchor, Layout};

/// Where a match's top left is as shown, `[x, y]`, when the pages are turned. `None` is for pages
/// shown upright, where matches stay in the order they were found and are placed by page y.
pub type Place<'a> = Option<&'a dyn Fn(&Match) -> [f32; 2]>;

/// Where a match starts in the pages as `layout` shows them.
pub fn shown_top_left(layout: &Layout) -> impl Fn(&Match) -> [f32; 2] + '_ {
    move |m| {
        let r = m.rects.first().map_or([0.0; 4], |r| layout.shown_rect(m.page, *r));
        [r[0], r[1]]
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Match {
    pub page: usize,
    pub start: usize,
    pub end: usize,
    pub rects: Vec<[f32; 4]>,
}

impl Match {
    fn top(&self) -> f32 {
        self.rects.first().map_or(0.0, |r| r[1])
    }
}

/// A number no other search has had.
fn next_id() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

/// The matches of `query` on a page, in the order of its text.
pub fn find_matches(page: usize, text: &PageText, query: &str, case_sensitive: bool) -> Vec<Match> {
    text.find_opts(query, case_sensitive, false).into_iter().map(|r| Match { page, start: r.start, end: r.end, rects: text.line_rects(r) }).collect()
}

/// Where the jump of a search typed in the bar comes from, while it waits.
#[derive(Clone, Copy, Debug)]
struct Wait {
    /// Where the bar was opened.
    origin: Anchor,
    /// The view as it was left at the key that started this search.
    left: Anchor,
}

/// What to do with the view now that a search has settled its jump: go back to `back`, then show `reveal`.
#[derive(Debug, Default, PartialEq)]
pub struct Settled {
    pub back: Option<Anchor>,
    pub reveal: Option<(usize, [f32; 4])>,
}

/// How long a search that is still running shows the texts of the one it replaced, so that they don't flicker at every key.
const STEADY_FOR: Duration = Duration::from_millis(200);

/// What the bars said of a search when another replaced it.
#[derive(Clone, Debug)]
struct Before {
    at: Instant,
    status: String,
    counter: String,
}

/// Whether the view is still where it was, up to rounding.
fn unmoved(was: Anchor, is: Anchor) -> bool {
    was.page == is.page && (was.y - is.y).abs() < 0.5 && (was.x - is.x).abs() < 0.5
}

#[derive(Clone, Debug)]
pub struct Search {
    /// Tells apart what is being matched for this search from what was for another. A clone keeps it.
    id: u64,
    pub query: String,
    pub forward: bool,
    case_sensitive: bool,
    pub matches: Vec<Match>,
    pub current: Option<usize>,
    scanned: Vec<bool>,
    /// A jump waiting for its first match: from this page and y as shown.
    pending_jump: Option<(usize, f32)>,
    wait: Option<Wait>,
    /// The matches and current match of the search this one replaces, shown until the jump settles.
    held: Option<(Vec<Match>, Option<usize>)>,
    /// The texts shown when this search replaced another.
    before: Option<Before>,
    /// For a set of references to a thing, what that thing is called. The matches are not a query's.
    pub label: Option<String>,
}

impl Search {
    pub fn new(query: String, forward: bool, smartcase: bool, pages: usize, from: (usize, f32)) -> Self {
        let case_sensitive = smartcase && query.chars().any(char::is_uppercase);
        Self {
            id: next_id(),
            query,
            forward,
            case_sensitive,
            matches: Vec::new(),
            current: None,
            scanned: vec![false; pages],
            pending_jump: Some(from),
            wait: None,
            held: None,
            before: None,
            label: None,
        }
    }

    /// This search as typed in the bar: it starts from `origin`, where the bar was opened, leaves the view at
    /// `left` while it waits, and goes on showing what `previous` last settled on.
    pub fn replacing(mut self, origin: Anchor, left: Anchor, previous: Option<Search>) -> Self {
        self.wait = Some(Wait { origin, left });
        self.held = previous.and_then(|p| if p.pending_jump.is_some() { p.held } else { Some((p.matches, p.current)) });
        self
    }

    /// This search as typed at `now`, going on from what the bars show of `previous`, or from nothing without one.
    pub fn following(mut self, previous: Option<&Search>, place: Place, now: Instant) -> Self {
        let (status, counter) = previous.map(|p| (p.steady_status(place, now), p.steady_counter(place, now))).unwrap_or_default();
        // Texts already kept from an earlier search have been shown since then.
        let at = previous.and_then(|p| p.still_before(now)).map_or(now, |b| b.at);
        self.before = Some(Before { at, status, counter });
        self
    }

    /// The texts from before this search, while it is too early to replace them with ones that would soon change.
    fn still_before(&self, now: Instant) -> Option<&Before> {
        self.before.as_ref().filter(|b| !self.is_complete() && now.saturating_duration_since(b.at) < STEADY_FOR)
    }

    /// [`Search::status`] for the bar, steady while typing.
    pub fn steady_status(&self, place: Place, now: Instant) -> String {
        self.still_before(now).map_or_else(|| self.status(place), |b| b.status.clone())
    }

    /// [`Search::counter`] for the status bar, steady while typing.
    pub fn steady_counter(&self, place: Place, now: Instant) -> String {
        self.still_before(now).map_or_else(|| self.counter(place), |b| b.counter.clone())
    }

    /// The matches to highlight, and which of them is current. Not for counting or stepping through: until
    /// the jump settles these can be another search's.
    pub fn highlights(&self) -> (&[Match], Option<usize>) {
        self.held.as_ref().map_or((&self.matches, self.current), |(matches, current)| (matches, *current))
    }

    /// The places that refer to `label`, found already, to step through like matches.
    pub fn references(label: String, matches: Vec<Match>, pages: usize, from: (usize, f32)) -> Self {
        let scanned = vec![true; pages];
        Self {
            id: next_id(),
            query: label.clone(),
            forward: true,
            case_sensitive: false,
            matches,
            current: None,
            scanned,
            pending_jump: Some(from),
            wait: None,
            held: None,
            before: None,
            label: Some(label),
        }
    }

    /// The same search over a reloaded document. It stays where the view is, unless its jump is still waiting.
    pub fn restarted(&self, pages: usize) -> Self {
        Self { id: next_id(), matches: Vec::new(), current: None, scanned: vec![false; pages], held: None, before: None, ..self.clone() }
    }

    /// The same search as far as it got, under a new id: for one brought back after it was set aside, as pages
    /// sent to be matched under its old id may have gone to the search it was copied from.
    pub fn renewed(self) -> Self {
        Self { id: next_id(), ..self }
    }

    pub fn id(&self) -> u64 {
        self.id
    }

    pub fn case_sensitive(&self) -> bool {
        self.case_sensitive
    }

    pub fn is_scanned(&self, page: usize) -> bool {
        self.scanned.get(page).copied().unwrap_or(true)
    }

    pub fn is_complete(&self) -> bool {
        self.scanned.iter().all(|s| *s)
    }

    /// Matches a page here and now, unless it has been already. The app matches on the [`crate::scanner`] threads.
    #[cfg(test)]
    pub fn scan(&mut self, page: usize, text: &PageText) {
        if !self.is_scanned(page) {
            self.add(page, find_matches(page, text, &self.query, self.case_sensitive));
        }
    }

    /// Adds a page's matches, keeping them in document order. A page is only taken in once.
    pub fn add(&mut self, page: usize, found: Vec<Match>) {
        let Some(done) = self.scanned.get_mut(page) else { return };
        if std::mem::replace(done, true) {
            return;
        }
        let at = self.matches.partition_point(|m| m.page < page);
        if let Some(current) = self.current.as_mut().filter(|c| **c >= at) {
            *current += found.len();
        }
        self.matches.splice(at..at, found);
    }

    /// The matches' indices in reading order as shown: as found for `None`, otherwise by page, then
    /// where they start as shown.
    fn order(&self, place: Place) -> Vec<usize> {
        let mut order: Vec<usize> = (0..self.matches.len()).collect();
        if let Some(at) = place {
            let key = |i: &usize| (self.matches[*i].page, at(&self.matches[*i]));
            order.sort_by(|a, b| {
                let (ka, kb) = (key(a), key(b));
                ka.0.cmp(&kb.0).then(ka.1[1].total_cmp(&kb.1[1])).then(ka.1[0].total_cmp(&kb.1[0]))
            });
        }
        order
    }

    /// Settles a waiting jump if it can be: the first match after the start in the search's
    /// direction, wrapping around once every page is known. Returns the match to show.
    /// The start's y is as shown, so `place` says where the matches are as shown.
    pub fn resolve_jump(&mut self, place: Place) -> Option<&Match> {
        let (page, y) = self.pending_jump?;
        let key = |i: usize| {
            let m = &self.matches[i];
            let [x, y] = place.map_or_else(|| [0.0, m.top()], |at| at(m));
            (m.page, y, x)
        };
        let cmp = |a: &usize, b: &usize| {
            if place.is_none() {
                return a.cmp(b);
            }
            let (ka, kb) = (key(*a), key(*b));
            ka.0.cmp(&kb.0).then(ka.1.total_cmp(&kb.1)).then(ka.2.total_cmp(&kb.2))
        };
        // Whether a match is at or after the start: by page, then y as shown.
        let after = |i: usize| {
            let k = key(i);
            k.0 > page || (k.0 == page && k.1.total_cmp(&y).is_ge())
        };
        let all = 0..self.matches.len();
        let index = if self.forward {
            let scanned_up_to_it = |i: &usize| (page..self.matches[*i].page).all(|p| self.is_scanned(p));
            all.clone().filter(|&i| after(i)).min_by(cmp).filter(scanned_up_to_it)
        } else {
            let scanned_back_to_it = |i: &usize| (self.matches[*i].page + 1..=page).all(|p| self.is_scanned(p));
            all.clone().filter(|&i| !after(i)).max_by(cmp).filter(scanned_back_to_it)
        };
        let index = match index {
            Some(i) => i,
            None if self.is_complete() && !self.matches.is_empty() => {
                let wrapped = if self.forward { all.min_by(cmp) } else { all.max_by(cmp) };
                wrapped.unwrap_or(0)
            }
            None => {
                if self.is_complete() {
                    self.stop_waiting();
                }
                return None;
            }
        };
        self.stop_waiting();
        self.current = Some(index);
        self.matches.get(index)
    }

    fn stop_waiting(&mut self) {
        self.pending_jump = None;
        self.held = None;
    }

    /// [`Search::resolve_jump`], with what that means for a view now at `view`. A view that has been moved since
    /// the search was typed is not sent back to the origin.
    pub fn settle(&mut self, view: Anchor, place: Place) -> Settled {
        let waited = self.pending_jump.is_some();
        let reveal = self.resolve_jump(place).and_then(|m| Some((m.page, *m.rects.first()?)));
        if !waited || self.pending_jump.is_some() {
            return Settled::default();
        }
        let back = self.wait.take().filter(|w| unmoved(w.left, view)).map(|w| w.origin);
        Settled { back, reveal }
    }

    /// Follows a view moved from `was` to `is` by a change of its size, if it was still where the waiting jump left it.
    pub fn refitted(&mut self, was: Anchor, is: Anchor) {
        if let Some(wait) = self.wait.as_mut().filter(|w| unmoved(w.left, was)) {
            wait.left = is;
        }
    }

    /// Turns the origin of a waiting jump along with the pages.
    pub fn turn(&mut self, turned: impl Fn(Anchor) -> Anchor) {
        if let (Some(from), Some(wait)) = (self.pending_jump.as_mut(), self.wait.as_mut()) {
            wait.origin = turned(wait.origin);
            *from = (wait.origin.page, wait.origin.y);
        }
    }

    /// The page to match first and whether to go backwards from it: from where a waiting jump starts, in its
    /// direction, else from `current` on.
    pub fn scan_order(&self, current: usize) -> (usize, bool) {
        self.pending_jump.map_or((current, false), |(page, _)| (page, !self.forward))
    }

    /// Moves to the next match in the direction, or against it with `reverse` (`N`), in the order
    /// the matches are shown in.
    pub fn advance(&mut self, reverse: bool, place: Place) -> Option<&Match> {
        let forward = self.forward != reverse;
        let len = self.matches.len();
        if len == 0 {
            return None;
        }
        let order = self.order(place);
        let at = self.current.and_then(|c| order.iter().position(|&i| i == c));
        let next = match at {
            Some(i) if forward => order[(i + 1) % len],
            Some(i) => order[(i + len - 1) % len],
            None if forward => order[0],
            None => order[len - 1],
        };
        self.current = Some(next);
        self.before = None;
        self.stop_waiting();
        self.matches.get(next)
    }

    /// The place of the current match in the order shown, from 1; 0 with none.
    fn rank(&self, place: Place) -> usize {
        self.current.map_or(0, |c| match place {
            None => c + 1,
            Some(at) => {
                let key = |m: &Match| (m.page, at(m));
                let here = key(&self.matches[c]);
                let before = |m: &Match| {
                    let k = key(m);
                    k.0.cmp(&here.0).then(k.1[1].total_cmp(&here.1[1])).then(k.1[0].total_cmp(&here.1[0])).is_lt()
                };
                self.matches.iter().filter(|m| before(m)).count() + 1
            }
        })
    }

    /// `3/41`, with `+` while pages are still being searched. The place of the current match is
    /// its rank in the order shown when `place` is given.
    pub fn status(&self, place: Place) -> String {
        if let Some(label) = &self.label {
            return match self.matches.len() {
                0 => format!("no references to {label}"),
                n => format!("{label}: {}/{n} places", self.rank(place)),
            };
        }
        let more = if self.is_complete() { "" } else { "+" };
        if self.matches.is_empty() {
            return if self.is_complete() { format!("no match for \"{}\"", self.query) } else { "searching".to_owned() };
        }
        let rank = self.rank(place);
        format!("{rank}/{}{more}", self.matches.len())
    }

    /// The bare counter for the status bar, `n/m` (`+` while a text search runs on), empty when
    /// there is no match yet; neither the query nor a reference's label is shown.
    pub fn counter(&self, place: Place) -> String {
        if self.matches.is_empty() {
            return String::new();
        }
        let more = if self.label.is_none() && !self.is_complete() { "+" } else { "" };
        format!("{}/{}{more}", self.rank(place), self.matches.len())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::text::TextGlyph;

    /// A page with one line per entry of `lines`, 20 points apart.
    fn page(lines: &[&str]) -> PageText {
        let mut text = PageText::default();
        for (n, line) in lines.iter().enumerate() {
            for (i, c) in line.chars().enumerate() {
                let (x, y) = (i as f32 * 5.0, n as f32 * 20.0);
                text.push(TextGlyph::new(
                    c.to_string(),
                    [x, y, x + 5.0, y + 10.0],
                    [[x, y + 10.0], [x + 5.0, y + 10.0], [x + 5.0, y], [x, y]],
                    [1.0, 0.0],
                ));
                text.line_of.push(n as u32);
                text.space_before.push(false);
            }
        }
        text
    }

    fn search(query: &str, forward: bool, pages: usize, from: (usize, f32)) -> Search {
        Search::new(query.to_owned(), forward, true, pages, from)
    }

    fn at(m: Option<&Match>) -> Option<(usize, f32)> {
        m.map(|m| (m.page, m.top()))
    }

    #[test]
    fn pages_may_arrive_in_any_order() {
        let mut s = search("x", true, 3, (0, 0.0));
        s.scan(2, &page(&["x"]));
        s.scan(0, &page(&["x", "x"]));
        s.scan(1, &page(&["none"]));
        assert_eq!(s.matches.iter().map(|m| m.page).collect::<Vec<_>>(), [0, 0, 2]);
    }

    #[test]
    fn a_page_is_only_scanned_once() {
        let mut s = search("x", true, 1, (0, 0.0));
        s.scan(0, &page(&["x"]));
        s.scan(0, &page(&["x"]));
        assert_eq!(s.matches.len(), 1);
    }

    #[test]
    fn matches_that_arrive_twice_are_taken_in_once() {
        let mut s = search("x", true, 2, (0, 0.0));
        let found = find_matches(0, &page(&["x"]), "x", false);
        s.add(0, found.clone());
        // A page sent again, to a search brought back, while it was still being matched.
        s.add(0, found);
        assert_eq!(s.matches.len(), 1);
    }

    #[test]
    fn the_jump_goes_to_the_next_match_after_the_view() {
        let mut s = search("x", true, 2, (0, 15.0));
        s.scan(0, &page(&["x", "x"]));
        s.scan(1, &page(&["x"]));
        assert_eq!(at(s.resolve_jump(None)), Some((0, 20.0)));
        assert_eq!(s.status(None), "2/3");
    }

    #[test]
    fn the_jump_waits_for_the_pages_between() {
        let mut s = search("x", true, 3, (0, 0.0));
        s.scan(2, &page(&["x"]));
        assert!(s.resolve_jump(None).is_none());
        s.scan(0, &page(&["none"]));
        s.scan(1, &page(&["x"]));
        assert_eq!(at(s.resolve_jump(None)), Some((1, 0.0)));
    }

    #[test]
    fn the_jump_wraps_around_once_everything_is_known() {
        let mut s = search("x", true, 2, (1, 500.0));
        s.scan(0, &page(&["x"]));
        assert!(s.resolve_jump(None).is_none());
        s.scan(1, &page(&["none"]));
        assert_eq!(at(s.resolve_jump(None)), Some((0, 0.0)));
    }

    #[test]
    fn a_backward_search_goes_up_from_the_view() {
        let mut s = search("x", false, 2, (1, 0.0));
        s.scan(1, &page(&["x"]));
        s.scan(0, &page(&["x", "x"]));
        assert_eq!(at(s.resolve_jump(None)), Some((0, 20.0)));
    }

    #[test]
    fn n_follows_the_direction_and_shift_n_opposes_it() {
        let mut s = search("x", true, 1, (0, 0.0));
        s.scan(0, &page(&["x", "x", "x"]));
        s.resolve_jump(None);
        assert_eq!(at(s.advance(false, None)), Some((0, 20.0)));
        assert_eq!(at(s.advance(true, None)), Some((0, 0.0)));
        assert_eq!(at(s.advance(true, None)), Some((0, 40.0)), "wraps");
        s.forward = false;
        assert_eq!(at(s.advance(false, None)), Some((0, 20.0)));
        assert_eq!(at(s.advance(true, None)), Some((0, 40.0)));
    }

    #[test]
    fn the_current_match_stays_put_when_earlier_pages_arrive() {
        let mut s = search("x", true, 2, (1, 0.0));
        s.scan(1, &page(&["x"]));
        assert_eq!(at(s.resolve_jump(None)), Some((1, 0.0)));
        s.scan(0, &page(&["x", "x"]));
        assert_eq!(s.current, Some(2));
        assert_eq!(s.matches[2].page, 1);
    }

    #[test]
    fn a_restarted_search_finds_again_without_moving_the_view() {
        let mut s = search("x", true, 1, (0, 0.0));
        s.scan(0, &page(&["x"]));
        s.resolve_jump(None);
        let mut again = s.restarted(2);
        assert!(again.matches.is_empty() && !again.is_complete());
        again.scan(0, &page(&["x"]));
        again.scan(1, &page(&["x"]));
        assert_eq!(again.matches.len(), 2);
        assert!(again.resolve_jump(None).is_none());
    }

    fn anchor(page: usize, y: f32) -> Anchor {
        Anchor { page, y, x: 0.0 }
    }

    /// A search that has settled on the only `x` of page 0, and one typed in its place from `origin`.
    fn typed_after_a_search(origin: Anchor) -> (Search, Search) {
        let mut old = search("x", true, 2, (0, 0.0));
        old.scan(0, &page(&["x"]));
        old.resolve_jump(None);
        let new = search("y", true, 2, (origin.page, origin.y)).replacing(origin, anchor(0, 50.0), Some(old.clone()));
        (old, new)
    }

    #[test]
    fn the_highlights_before_stay_until_the_new_search_settles_and_are_not_counted() {
        let (old, mut new) = typed_after_a_search(anchor(0, 0.0));
        assert_eq!(new.settle(anchor(0, 50.0), None), Settled::default());
        // Typing on before any result keeps those of the last search that settled.
        new = search("yy", true, 2, (0, 0.0)).replacing(anchor(0, 0.0), anchor(0, 50.0), Some(new));
        assert_eq!(new.highlights(), (&old.matches[..], old.current));
        assert!(new.counter(None).is_empty() && new.advance(false, None).is_none());
        new.scan(0, &page(&["none"]));
        new.scan(1, &page(&["yy"]));
        let settled = new.settle(anchor(0, 50.0), None);
        assert_eq!(settled.back, Some(anchor(0, 0.0)));
        assert_eq!(settled.reveal.map(|(page, _)| page), Some(1));
        assert_eq!(new.highlights(), (&new.matches[..], Some(0)));
    }

    #[test]
    fn the_texts_change_once_the_search_is_done_or_has_run_for_a_while() {
        let (old, new) = typed_after_a_search(anchor(0, 0.0));
        let now = Instant::now();
        let mut new = new.following(Some(&old), None, now);
        assert_eq!((new.steady_status(None, now), new.steady_counter(None, now)), (old.status(None), old.counter(None)));
        // Typing on keeps what is shown, not what the search in between would say.
        let next = search("yy", true, 2, (0, 0.0)).following(Some(&new), None, now);
        assert_eq!(next.steady_status(None, now), old.status(None));
        let half = now + STEADY_FOR / 2;
        let later = search("yyy", true, 2, (0, 0.0)).following(Some(&new), None, half);
        assert_eq!(later.steady_status(None, half), old.status(None));
        assert_eq!(later.steady_status(None, now + STEADY_FOR), later.status(None), "however many keys were typed since");
        // A search that takes long says so.
        assert_eq!(new.steady_status(None, now + STEADY_FOR), new.status(None));
        new.scan(0, &page(&["y", "y"]));
        new.resolve_jump(None);
        assert_eq!(new.steady_status(None, now), old.status(None), "a count still going up");
        new.scan(1, &page(&["y"]));
        assert_eq!((new.steady_status(None, now), new.steady_counter(None, now)), ("1/3".to_owned(), "1/3".to_owned()));
    }

    #[test]
    fn no_match_goes_back_to_the_origin_and_drops_the_highlights_before() {
        let (_, mut new) = typed_after_a_search(anchor(1, 5.0));
        new.scan(0, &page(&["none"]));
        new.scan(1, &page(&["none"]));
        assert_eq!(new.settle(anchor(0, 50.0), None), Settled { back: Some(anchor(1, 5.0)), reveal: None });
        assert!(new.highlights().0.is_empty());
    }

    #[test]
    fn a_view_scrolled_while_waiting_is_not_sent_back() {
        let (_, mut new) = typed_after_a_search(anchor(0, 0.0));
        new.scan(0, &page(&["y"]));
        let settled = new.settle(anchor(1, 30.0), None);
        assert!(settled.back.is_none() && settled.reveal.is_some());
    }

    #[test]
    fn a_view_moved_by_a_resize_while_waiting_is_still_sent_back() {
        let (_, mut new) = typed_after_a_search(anchor(0, 0.0));
        new.refitted(anchor(0, 50.0), anchor(0, 60.0));
        new.scan(0, &page(&["none"]));
        new.scan(1, &page(&["none"]));
        assert_eq!(new.settle(anchor(0, 60.0), None).back, Some(anchor(0, 0.0)));
    }

    #[test]
    fn smartcase_needs_an_upper_case_letter() {
        let text = page(&["Word", "word"]);
        let mut s = search("word", true, 1, (0, 0.0));
        s.scan(0, &text);
        assert_eq!(s.matches.len(), 2);
        let mut s = search("Word", true, 1, (0, 0.0));
        s.scan(0, &text);
        assert_eq!(s.matches.len(), 1);
    }

    #[test]
    fn no_match_is_reported_and_n_does_nothing() {
        let mut s = search("zzz", true, 1, (0, 0.0));
        assert_eq!(s.status(None), "searching");
        s.scan(0, &page(&["x"]));
        assert!(s.resolve_jump(None).is_none());
        assert!(s.advance(false, None).is_none());
        assert_eq!(s.status(None), "no match for \"zzz\"");
    }

    /// The page tops as shown, for pages 100 by 100 turned to `rotation`.
    fn turned(rotation: i64) -> Layout {
        let mut layout = Layout::new(vec![[100.0, 100.0]], 8.0);
        layout.set_rotation(rotation);
        layout
    }

    fn page_y(m: Option<&Match>) -> Option<f32> {
        m.map(Match::top)
    }

    #[test]
    fn a_jump_from_a_view_y_is_found_in_shown_space_at_180() {
        let layout = turned(180);
        let place = shown_top_left(&layout);
        // Lines at page y 0, 20, 40 are shown at y 90, 70, 50; the view is at 60.
        let mut s = search("x", true, 1, (0, 60.0));
        s.scan(0, &page(&["x", "x", "x"]));
        assert_eq!(page_y(s.resolve_jump(Some(&place))), Some(20.0));
        // Going on follows the screen: down to the line shown at 90, then around to the top one.
        assert_eq!(page_y(s.advance(false, Some(&place))), Some(0.0));
        assert_eq!(page_y(s.advance(false, Some(&place))), Some(40.0));
        // Backwards from the same place is the line shown above it.
        let mut s = search("x", false, 1, (0, 60.0));
        s.scan(0, &page(&["x", "x", "x"]));
        assert_eq!(page_y(s.resolve_jump(Some(&place))), Some(40.0));
    }

    #[test]
    fn a_jump_from_a_view_y_is_found_in_shown_space_at_90() {
        let layout = turned(90);
        let place = shown_top_left(&layout);
        // Lines start at page x 0, 5, 10, which are the shown ys; the view is at 7.
        let mut s = search("x", true, 1, (0, 7.0));
        s.scan(0, &page(&["x", " x", "  x"]));
        assert_eq!(page_y(s.resolve_jump(Some(&place))), Some(40.0));
        let mut s = search("x", false, 1, (0, 7.0));
        s.scan(0, &page(&["x", " x", "  x"]));
        assert_eq!(page_y(s.resolve_jump(Some(&place))), Some(20.0));
    }

    /// A small deterministic xorshift generator.
    struct Rng(u64);

    impl Rng {
        fn next(&mut self) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0
        }

        fn below(&mut self, n: u64) -> u64 {
            self.next() % n
        }
    }

    const TURNS: [i64; 4] = [0, 90, 180, 270];

    /// Random text for a page: up to 6 lines of up to 12 columns, each cell an `x` or blank.
    fn random_lines(rng: &mut Rng) -> Vec<String> {
        (0..1 + rng.below(6)).map(|_| (0..1 + rng.below(12)).map(|_| if rng.below(3) == 0 { 'x' } else { ' ' }).collect()).collect()
    }

    fn rotated(pages: usize, rotation: i64) -> Layout {
        let mut layout = Layout::new((0..pages).map(|p| [200.0 + 10.0 * p as f32, 300.0]).collect(), 8.0);
        layout.set_rotation(rotation);
        layout
    }

    /// The matches in on-screen reading order, by brute force: page, shown y, shown x.
    fn reference(s: &Search, layout: &Layout) -> Vec<Match> {
        let place = shown_top_left(layout);
        let mut all = s.matches.clone();
        all.sort_by(|a, b| {
            let (pa, pb) = (place(a), place(b));
            a.page.cmp(&b.page).then(pa[1].total_cmp(&pb[1])).then(pa[0].total_cmp(&pb[0]))
        });
        all
    }

    fn texts(seed: u64, pages: usize) -> Vec<PageText> {
        let mut rng = Rng(seed);
        (0..pages).map(|_| page(&random_lines(&mut rng).iter().map(String::as_str).collect::<Vec<_>>())).collect()
    }

    fn scrambled(rng: &mut Rng, n: usize) -> Vec<usize> {
        let mut order: Vec<usize> = (0..n).collect();
        for i in (1..n).rev() {
            order.swap(i, rng.below(i as u64 + 1) as usize);
        }
        order
    }

    #[test]
    fn n_walks_the_screen_in_reading_order_and_wraps_at_every_rotation() {
        for seed in 1..40u64 {
            for rotation in TURNS {
                let pages = 1 + (seed % 4) as usize;
                let layout = rotated(pages, rotation);
                let place = shown_top_left(&layout);
                let texts = texts(seed * 7919, pages);
                let mut rng = Rng(seed * 104_729);
                for forward in [true, false] {
                    let mut s = search("x", forward, pages, (0, 0.0));
                    for p in scrambled(&mut rng, pages) {
                        s.scan(p, &texts[p]);
                    }
                    let want = reference(&s, &layout);
                    if want.is_empty() {
                        assert!(s.advance(false, Some(&place)).is_none());
                        continue;
                    }
                    // Forward from nothing starts at the first, backward at the last.
                    let first = if forward { 0 } else { want.len() - 1 };
                    assert_eq!(s.advance(false, Some(&place)), Some(&want[first]), "seed {seed} rot {rotation}");
                    for step in 1..=2 * want.len() {
                        let index = if forward { (first + step) % want.len() } else { (first + want.len() * 2 - step) % want.len() };
                        assert_eq!(s.advance(false, Some(&place)), Some(&want[index]), "seed {seed} rot {rotation} step {step}");
                    }
                    // N walks the other way, and back to where it was.
                    let here = s.current.map(|c| s.matches[c].clone()).unwrap();
                    let back = s.advance(true, Some(&place)).cloned().unwrap();
                    let again = s.advance(false, Some(&place)).cloned().unwrap();
                    assert_eq!(again, here);
                    let pos = want.iter().position(|m| *m == here).unwrap();
                    let opposite = if forward { (pos + want.len() - 1) % want.len() } else { (pos + 1) % want.len() };
                    assert_eq!(back, want[opposite]);
                }
            }
        }
    }

    #[test]
    fn resolve_jump_matches_a_brute_force_reference_at_every_rotation() {
        for seed in 1..30u64 {
            for rotation in TURNS {
                let pages = 1 + (seed % 3) as usize;
                let layout = rotated(pages, rotation);
                let place = shown_top_left(&layout);
                let texts = texts(seed * 31, pages);
                let mut rng = Rng(seed * 977);
                for forward in [true, false] {
                    for _ in 0..12 {
                        let (page_at, y) = (rng.below(pages as u64) as usize, rng.below(40) as f32 * 7.5 - 5.0);
                        let mut s = Search::new("x".to_owned(), forward, true, pages, (page_at, y));
                        for p in scrambled(&mut rng, pages) {
                            s.scan(p, &texts[p]);
                        }
                        let want = reference(&s, &layout);
                        let key = |m: &Match| (m.page, place(m)[1]);
                        let expected = if want.is_empty() {
                            None
                        } else if forward {
                            want.iter().find(|m| key(m) >= (page_at, y)).or(want.first())
                        } else {
                            want.iter().rev().find(|m| key(m) < (page_at, y)).or(want.last())
                        };
                        let got = s.resolve_jump(Some(&place)).cloned();
                        assert_eq!(got.as_ref(), expected, "seed {seed} rot {rotation} fwd {forward} from {page_at}/{y}");
                    }
                }
            }
        }
    }

    #[test]
    fn the_current_match_stays_the_same_when_pages_arrive_and_the_rotation_changes() {
        for seed in 1..40u64 {
            let pages = 4;
            let texts = texts(seed * 13, pages);
            let mut rng = Rng(seed * 6007);
            let mut s = search("x", true, pages, (0, 0.0));
            for p in scrambled(&mut rng, pages) {
                let before = s.current.map(|c| s.matches[c].clone());
                s.scan(p, &texts[p]);
                if let Some(before) = before {
                    assert_eq!(s.current.map(|c| &s.matches[c]), Some(&before), "seed {seed}: page {p} arrived");
                }
                for _ in 0..3 {
                    // Turn between steps: each step is relative to the layout at that step.
                    let layout = rotated(pages, TURNS[rng.below(4) as usize]);
                    let place = shown_top_left(&layout);
                    let reverse = rng.below(2) == 0;
                    let prev = s.current.map(|c| s.matches[c].clone());
                    let got = s.advance(reverse, Some(&place)).cloned();
                    if let Some(got) = got {
                        let want = reference(&s, &layout);
                        let at = want.iter().position(|m| *m == got).unwrap();
                        if let Some(prev) = prev {
                            let from = want.iter().position(|m| *m == prev).unwrap();
                            let n = want.len();
                            assert_eq!(at, if reverse { (from + n - 1) % n } else { (from + 1) % n }, "seed {seed}");
                        }
                    }
                }
            }
            assert!(s.is_complete());
        }
    }

    #[test]
    fn at_rotation_zero_a_place_agrees_with_none() {
        for seed in 1..30u64 {
            let pages = 3;
            let layout = rotated(pages, 0);
            let place = shown_top_left(&layout);
            let texts = texts(seed * 5, pages);
            for forward in [true, false] {
                let (mut a, mut b) = (search("x", forward, pages, (1, 25.0)), search("x", forward, pages, (1, 25.0)));
                for (p, text) in texts.iter().enumerate() {
                    a.scan(p, text);
                    b.scan(p, text);
                }
                assert_eq!(a.resolve_jump(None).cloned(), b.resolve_jump(Some(&place)).cloned(), "seed {seed}");
                for reverse in [false, true, false, false] {
                    assert_eq!(a.advance(reverse, None).cloned(), b.advance(reverse, Some(&place)).cloned(), "seed {seed}");
                }
            }
        }
    }

    #[test]
    fn the_status_counts_in_the_order_shown() {
        let layout = rotated(1, 180);
        let place = shown_top_left(&layout);
        let mut s = search("x", true, 1, (0, 0.0));
        s.scan(0, &page(&["x", "x", "x"]));
        for step in 1..=3 {
            s.advance(false, Some(&place));
            assert_eq!(s.status(Some(&place)), format!("{step}/3"));
        }
        assert_eq!(s.status(None), "1/3");
    }

    #[test]
    fn references_are_stepped_through_from_here() {
        let hit = |page, y: f32| Match { page, start: 0, end: 1, rects: vec![[0.0, y, 5.0, y + 10.0]] };
        let mut s = Search::references("Figure 3".to_owned(), vec![hit(0, 0.0), hit(1, 0.0), hit(1, 40.0)], 2, (1, 10.0));
        assert_eq!(at(s.resolve_jump(None)), Some((1, 40.0)));
        assert_eq!(s.status(None), "Figure 3: 3/3 places");
        assert_eq!(at(s.advance(false, None)), Some((0, 0.0)));
        let none = Search::references("Figure 3".to_owned(), Vec::new(), 2, (0, 0.0));
        assert_eq!(none.status(None), "no references to Figure 3");
        assert!(!s.counter(None).contains("Figure") && s.counter(None).contains('/'));
        assert!(none.counter(None).is_empty());
    }
}
