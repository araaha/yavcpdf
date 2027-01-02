//! Reads the text of pages on threads of its own, and prepares it there, so that the window only has to pick it up.
use std::collections::HashSet;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use pdfcraft_render::{RenderConfig, RenderPool, RenderRequest, RenderedPage, RequestKind};

use crate::smart::{Line, Written, labelled_equations, lines_of, written_on};
use crate::text::PageText;

/// How soon the pool, which can't wake anyone, is asked again for what it has finished. The wait doubles up to `SLOWEST_POLL` while
/// nothing comes, as asking wakes all of its threads.
const POLL: Duration = Duration::from_millis(2);
const SLOWEST_POLL: Duration = Duration::from_millis(16);
/// How long nothing has to be read before the pool is dropped, to free the fonts and images its threads keep.
const IDLE: Duration = Duration::from_secs(10);

/// How many threads read text: one fewer than can run at once, which leaves room for the window, but at least two.
fn threads() -> usize {
    std::thread::available_parallelism().map_or(2, |n| n.get().saturating_sub(1).clamp(2, 8))
}

/// The text of a page, and what is made from it once for everything that looks through it.
#[derive(Debug, Default)]
pub struct PageRead {
    pub page: usize,
    pub text: Arc<PageText>,
    pub lines: Vec<Line>,
    /// See `smart::written_on`.
    pub written: Vec<Written>,
    /// See `smart::labelled_equations`.
    pub equations: HashSet<String>,
}

impl PageRead {
    /// A page whose text can't be read counts as empty, so nothing waits for it. PdfCraft's text is dropped here, and the
    /// compact copy kept.
    fn new(done: RenderedPage) -> Self {
        let page = done.request.page;
        let prepare = || {
            let text = done.text.map(|text| PageText::from(&*text)).unwrap_or_default();
            let mut lines = lines_of(&text);
            lines.iter_mut().for_each(Line::shrink);
            lines.shrink_to_fit();
            Self { page, equations: labelled_equations(&lines), written: written_on(&lines), lines, text: Arc::new(text) }
        };
        catch_unwind(AssertUnwindSafe(prepare)).unwrap_or_else(|_| Self { page, ..Self::default() })
    }
}

/// What the window and the reading thread hand each other.
#[derive(Debug, Default)]
struct Exchange {
    /// The pages to read from now on, until the thread has seen them.
    asked: Option<Vec<usize>>,
    /// The pages read, until the window picks them up.
    done: Vec<PageRead>,
    closed: bool,
}

impl Exchange {
    /// Asks for `pages`, except those that only wait to be picked up.
    fn ask(&mut self, mut pages: Vec<usize>) {
        pages.retain(|page| self.done.iter().all(|read| read.page != *page));
        self.asked = Some(pages);
    }

    /// Hands over a page, which the window may have asked for again while it was being prepared.
    fn finish(&mut self, read: PageRead) {
        if let Some(asked) = &mut self.asked {
            asked.retain(|page| *page != read.page);
        }
        self.done.push(read);
    }
}

#[derive(Debug, Default)]
struct Shared {
    exchange: Mutex<Exchange>,
    changed: Condvar,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, Exchange> {
        self.exchange.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The pages newly asked for, if any are within `wait` (without one, however long it takes). `None` once closed.
    fn next(&self, wait: Option<Duration>) -> Option<Option<Vec<usize>>> {
        let quiet = |exchange: &mut Exchange| exchange.asked.is_none() && !exchange.closed;
        let exchange = self.lock();
        let mut exchange = match wait {
            Some(wait) => self.changed.wait_timeout_while(exchange, wait, quiet).unwrap_or_else(PoisonError::into_inner).0,
            None => self.changed.wait_while(exchange, quiet).unwrap_or_else(PoisonError::into_inner),
        };
        (!exchange.closed).then(|| exchange.asked.take())
    }
}

/// Reads the text of a document's pages. Its threads stop with it.
#[derive(Debug)]
pub struct TextReader {
    shared: Arc<Shared>,
}

impl TextReader {
    pub fn new(bytes: Arc<Vec<u8>>, config: RenderConfig) -> std::io::Result<Self> {
        Self::idling(bytes, config, IDLE)
    }

    fn idling(bytes: Arc<Vec<u8>>, config: RenderConfig, idle: Duration) -> std::io::Result<Self> {
        let shared = Arc::new(Shared::default());
        let theirs = shared.clone();
        std::thread::Builder::new().name("text".to_owned()).spawn(move || read(&theirs, &bytes, &config, idle))?;
        Ok(Self { shared })
    }

    /// Reads `pages`, most urgent first, in place of what it was asked for before.
    pub fn set_queue(&self, pages: Vec<usize>) {
        self.shared.lock().ask(pages);
        self.shared.changed.notify_one();
    }

    /// Picks up the pages read since the last time.
    pub fn take(&self) -> Vec<PageRead> {
        std::mem::take(&mut self.shared.lock().done)
    }
}

impl Drop for TextReader {
    fn drop(&mut self) {
        self.shared.lock().closed = true;
        self.shared.changed.notify_one();
    }
}

/// Reads what is asked for until the reader is closed.
fn read(shared: &Shared, bytes: &Arc<Vec<u8>>, config: &RenderConfig, idle: Duration) {
    let mut pool: Option<RenderPool> = None;
    // What the pool still has to hand over.
    let mut left: HashSet<usize> = HashSet::new();
    let mut wait = None;
    let mut poll = POLL;
    while let Some(asked) = shared.next(wait) {
        if let Some(pages) = asked {
            poll = POLL;
            left = pages.iter().copied().collect();
            if !pages.is_empty() && pool.is_none() {
                pool = Some(RenderPool::new(bytes.clone(), threads(), config.clone()));
            }
            if let Some(pool) = &pool {
                let request = |page| RenderRequest { page, kind: RequestKind::Text, scale: 1.0, ..Default::default() };
                pool.set_queue(pages.into_iter().map(request).collect());
            }
        } else if left.is_empty() {
            // Nothing was asked for in all of the idle spell.
            pool = None;
        }
        let done = if left.is_empty() { None } else { pool.as_ref().and_then(RenderPool::try_recv) };
        let found = done.is_some();
        if let Some(done) = done {
            left.remove(&done.request.page);
            // Prepared before the lock is taken, so that the window never waits for it.
            let read = PageRead::new(done);
            shared.lock().finish(read);
        }
        wait = match (&pool, left.is_empty()) {
            (None, _) => None,
            (Some(_), true) => Some(idle),
            (Some(_), false) if found => Some(Duration::ZERO),
            (Some(_), false) => Some(poll),
        };
        poll = if found { POLL } else { (poll * 2).min(SLOWEST_POLL) };
    }
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use super::*;
    use crate::doc::placeholder_pdf;

    fn page(page: usize) -> PageRead {
        PageRead { page, ..PageRead::default() }
    }

    #[test]
    fn a_page_read_but_not_picked_up_yet_is_not_read_again() {
        let mut exchange = Exchange::default();
        exchange.finish(page(1));
        exchange.ask(vec![0, 1, 2, 3]);
        assert_eq!(exchange.asked, Some(vec![0, 2, 3]), "page 1 waits to be picked up");
        // Page 2 was being prepared when it was asked for again.
        exchange.finish(page(2));
        assert_eq!(exchange.asked, Some(vec![0, 3]));
        assert_eq!(exchange.done.len(), 2);
    }

    #[test]
    fn pages_are_read_again_after_an_idle_spell() {
        let idle = Duration::from_millis(20);
        let reader = TextReader::idling(Arc::new(placeholder_pdf()), RenderConfig::default(), idle).unwrap();
        for _ in 0..2 {
            reader.set_queue(vec![0]);
            let began = Instant::now();
            while reader.take().is_empty() {
                assert!(began.elapsed() < Duration::from_secs(10), "the page was not read");
                std::thread::sleep(Duration::from_millis(2));
            }
            std::thread::sleep(idle * 5);
        }
    }
}
