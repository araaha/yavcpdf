//! Matching a search's pages on a few threads of their own, so that typing and scrolling never wait for it.
use std::collections::VecDeque;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use crate::search::{Match, Search, find_matches};
use crate::text::PageText;

/// The most threads that match pages at once.
const MAX_THREADS: usize = 8;

/// One page to match, for the search `id`.
struct Job {
    id: u64,
    page: usize,
    text: Arc<PageText>,
    query: Arc<str>,
    case_sensitive: bool,
}

struct Done {
    id: u64,
    page: usize,
    found: Vec<Match>,
}

impl Job {
    fn run(self) -> Done {
        let found = matches_or_none(self.page, &self.text, &self.query, self.case_sensitive);
        Done { id: self.id, page: self.page, found }
    }
}

/// A page that makes matching panic counts as having no match, so that the search still completes.
fn matches_or_none(page: usize, text: &PageText, query: &str, case_sensitive: bool) -> Vec<Match> {
    catch_unwind(AssertUnwindSafe(|| find_matches(page, text, query, case_sensitive))).unwrap_or_default()
}

#[derive(Default)]
struct Queue {
    jobs: VecDeque<Job>,
    closed: bool,
}

#[derive(Default)]
struct Shared {
    queue: Mutex<Queue>,
    ready: Condvar,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, Queue> {
        self.queue.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Waits for the next job; `None` once the queue is closed.
    fn next(&self) -> Option<Job> {
        let mut queue = self.lock();
        while !queue.closed {
            if let Some(job) = queue.jobs.pop_front() {
                return Some(job);
            }
            queue = self.ready.wait(queue).unwrap_or_else(PoisonError::into_inner);
        }
        None
    }
}

fn work(shared: &Shared, results: &Sender<Done>) {
    while let Some(job) = shared.next() {
        if results.send(job.run()).is_err() {
            return;
        }
    }
}

/// The threads, and what has been sent to them for the current search. They stop when this is dropped.
pub struct Scanner {
    shared: Arc<Shared>,
    results: Receiver<Done>,
    threads: usize,
    /// The id of the search the pages of `sent` were sent for.
    current: Option<u64>,
    sent: Vec<bool>,
}

impl Scanner {
    pub fn new() -> Self {
        Self::with_threads(std::thread::available_parallelism().map_or(1, |n| n.get().min(MAX_THREADS)))
    }

    /// With none, or when none can be started, pages are matched in [`Scanner::pump`] itself.
    pub fn with_threads(wanted: usize) -> Self {
        let shared = Arc::new(Shared::default());
        let (send, results) = channel();
        let spawn = |_: &usize| {
            let (shared, send) = (shared.clone(), send.clone());
            std::thread::Builder::new().name("search".to_owned()).spawn(move || work(&shared, &send)).is_ok()
        };
        let threads = (0..wanted).filter(spawn).count();
        Self { shared, results, threads, current: None, sent: Vec::new() }
    }

    /// Sends the pages of `text` that `search` still has to look at, nearest first from `first`
    /// (or from where a waiting jump starts, see [`Search::scan_order`]), and takes in what has been
    /// matched, for about `budget`. To be called again until the search is complete.
    pub fn pump(&mut self, search: Option<&mut Search>, text: &[Option<Arc<PageText>>], first: usize, budget: Duration) {
        let id = search.as_ref().map(|s| s.id());
        if id != self.current {
            self.forget(id);
        }
        let Some(search) = search else { return };
        if search.is_complete() {
            return;
        }
        let first = search.scan_order(first);
        if self.threads == 0 {
            return match_here(search, text, first, budget);
        }
        self.send(search, text, first);
        self.take_in(search, budget);
    }

    /// Drops what was queued and matched for the search before, and starts over for `id`.
    fn forget(&mut self, id: Option<u64>) {
        self.shared.lock().jobs.clear();
        while self.results.try_recv().is_ok() {}
        self.sent.clear();
        self.current = id;
    }

    fn send(&mut self, search: &Search, text: &[Option<Arc<PageText>>], first: (usize, bool)) {
        self.sent.resize(text.len(), false);
        let query: Arc<str> = search.query.as_str().into();
        let mut jobs = Vec::new();
        for page in nearest_first(text.len(), first) {
            let Some(text) = text[page].as_ref().filter(|_| !self.sent[page] && !search.is_scanned(page)) else { continue };
            self.sent[page] = true;
            jobs.push(Job { id: search.id(), page, text: text.clone(), query: query.clone(), case_sensitive: search.case_sensitive() });
        }
        if !jobs.is_empty() {
            self.shared.lock().jobs.extend(jobs);
            self.shared.ready.notify_all();
        }
    }

    fn take_in(&mut self, search: &mut Search, budget: Duration) {
        let began = Instant::now();
        while let Ok(done) = self.results.try_recv() {
            if done.id == search.id() {
                search.add(done.page, done.found);
            }
            if began.elapsed() > budget {
                break;
            }
        }
    }
}

impl Drop for Scanner {
    fn drop(&mut self) {
        let mut queue = self.shared.lock();
        queue.closed = true;
        queue.jobs.clear();
        drop(queue);
        self.shared.ready.notify_all();
    }
}

/// The pages from `first` on, or back from it, wrapping around.
fn nearest_first(pages: usize, (first, backwards): (usize, bool)) -> impl Iterator<Item = usize> {
    let first = first.min(pages.saturating_sub(1));
    (0..pages).map(move |step| (first + if backwards { pages - step } else { step }) % pages)
}

/// Matching without threads, for about `budget`.
fn match_here(search: &mut Search, text: &[Option<Arc<PageText>>], first: (usize, bool), budget: Duration) {
    let began = Instant::now();
    for page in nearest_first(text.len(), first) {
        if let Some(text) = text[page].as_ref().filter(|_| !search.is_scanned(page)) {
            let found = matches_or_none(page, text, &search.query, search.case_sensitive());
            search.add(page, found);
            if began.elapsed() > budget {
                break;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::text::TextGlyph;

    /// A page with the one line `line`.
    fn page(line: &str) -> Option<Arc<PageText>> {
        let mut text = PageText::default();
        for (i, c) in line.chars().enumerate() {
            let x = i as f32 * 5.0;
            text.push(TextGlyph::new(c.to_string(), [x, 0.0, x + 5.0, 10.0], [[x, 10.0], [x + 5.0, 10.0], [x + 5.0, 0.0], [x, 0.0]], [1.0, 0.0]));
            text.line_of.push(0);
            text.space_before.push(false);
        }
        Some(Arc::new(text))
    }

    fn search(query: &str, pages: usize, from: usize) -> Search {
        Search::new(query.to_owned(), true, true, pages, (from, 0.0))
    }

    fn pump_until(scanner: &mut Scanner, search: &mut Search, text: &[Option<Arc<PageText>>], done: impl Fn(&Search) -> bool) {
        let began = Instant::now();
        while !done(search) {
            scanner.pump(Some(search), text, 0, Duration::from_millis(5));
            assert!(began.elapsed() < Duration::from_secs(10), "the search for {:?} never got there", search.query);
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    /// The page of each match.
    fn found(search: &Search) -> Vec<usize> {
        search.matches.iter().map(|m| m.page).collect()
    }

    #[test]
    fn a_result_of_the_search_before_is_not_taken_in() {
        let mut scanner = Scanner::with_threads(1);
        let old = search("a", 1, 0);
        let mut new = search("b", 1, 0);
        scanner.pump(Some(&mut new), &[None], 0, Duration::ZERO);
        // A page of the old search still being matched when the new one starts: its result arrives first.
        let text = page("a a a b");
        let late = Job { id: old.id(), page: 0, text: text.clone().unwrap(), query: "a".into(), case_sensitive: false };
        scanner.shared.lock().jobs.push_back(late);
        scanner.shared.ready.notify_all();
        pump_until(&mut scanner, &mut new, &[text], Search::is_complete);
        assert_eq!(found(&new), [0], "only the one b");
    }

    #[test]
    fn a_search_restarted_for_a_reload_matches_the_new_text() {
        let mut scanner = Scanner::with_threads(2);
        let mut before = search("x", 2, 0);
        pump_until(&mut scanner, &mut before, &[page("x x"), page("x")], Search::is_complete);
        let mut after = before.restarted(3);
        pump_until(&mut scanner, &mut after, &[page("-"), page("x"), page("x")], Search::is_complete);
        assert_eq!(found(&after), [1, 2]);
    }

    #[test]
    fn a_search_brought_back_after_another_completes() {
        let mut scanner = Scanner::with_threads(2);
        let text = vec![page("a b"); 20];
        let mut first = search("a", 20, 0);
        scanner.pump(Some(&mut first), &text, 0, Duration::ZERO);
        // What `/` keeps and Escape puts back.
        let mut kept = first.clone();
        let mut other = search("b", 20, 0);
        scanner.pump(Some(&mut other), &text, 0, Duration::ZERO);
        pump_until(&mut scanner, &mut kept, &text, Search::is_complete);
        assert_eq!(found(&kept), (0..20).collect::<Vec<_>>());
    }

    #[test]
    fn a_search_brought_back_completes_after_the_one_it_was_copied_from_went_on() {
        let mut scanner = Scanner::with_threads(2);
        let text = vec![page("a b"); 20];
        let mut first = search("a", 20, 0);
        // What `/` keeps, while the search goes on behind the empty bar.
        let kept = first.clone();
        pump_until(&mut scanner, &mut first, &text, Search::is_complete);
        let mut kept = kept.renewed();
        pump_until(&mut scanner, &mut kept, &text, Search::is_complete);
        assert_eq!(found(&kept), (0..20).collect::<Vec<_>>());
    }

    #[test]
    fn pages_whose_text_arrives_later_are_matched_and_the_current_match_stays() {
        let mut scanner = Scanner::with_threads(2);
        let mut s = search("x", 4, 2);
        pump_until(&mut scanner, &mut s, &[None, None, page("x"), page("x")], |s| s.is_scanned(2) && s.is_scanned(3));
        assert_eq!(s.resolve_jump(None).map(|m| m.page), Some(2));
        pump_until(&mut scanner, &mut s, &[page("x"), page("x x"), page("x"), page("x")], Search::is_complete);
        assert_eq!(found(&s), [0, 1, 1, 2, 3]);
        assert_eq!(s.current.map(|c| s.matches[c].page), Some(2));
    }

    #[test]
    fn without_threads_each_call_gets_further_however_small_the_budget() {
        let mut scanner = Scanner::with_threads(0);
        let text = [page("x"), None, page("x x"), page("-")];
        let mut s = search("x", 4, 2);
        for _ in 0..3 {
            scanner.pump(Some(&mut s), &text, 2, Duration::ZERO);
        }
        assert_eq!(found(&s), [0, 2, 2]);
        assert!(!s.is_complete(), "the page without text is still to come");
    }
}
