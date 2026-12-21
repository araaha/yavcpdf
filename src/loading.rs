//! Work on a thread of its own whose one result is picked up later: a document being opened.
use std::sync::mpsc::{Receiver, TryRecvError};
use std::time::{Duration, Instant};

/// How long the work takes before it is worth saying that it is going on.
const SLOW_AFTER: Duration = Duration::from_millis(150);

/// Work going on, with `data` for whoever picks up its result. Dropping it gives the result up:
/// the thread finishes on its own and what it made goes nowhere.
pub struct Task<T, D> {
    receive: Receiver<T>,
    pub data: D,
    since: Instant,
    /// Set by `tick` once the work has taken a while.
    pub slow: bool,
}

/// Calls its function when dropped, so a thread that panics still says it is over.
struct Wake<F: FnOnce()>(Option<F>);

impl<F: FnOnce()> Drop for Wake<F> {
    fn drop(&mut self) {
        if let Some(wake) = self.0.take() {
            wake();
        }
    }
}

impl<T: Send + 'static, D> Task<T, D> {
    /// Starts `work` on a thread, which calls `wake` once its result can be picked up.
    pub fn spawn(data: D, now: Instant, work: impl FnOnce() -> T + Send + 'static, wake: impl FnOnce() + Send + 'static) -> std::io::Result<Self> {
        let (send, receive) = std::sync::mpsc::channel();
        let wake = Wake(Some(wake));
        std::thread::Builder::new().name("loading".to_owned()).spawn(move || {
            // Locals drop in reverse order: the channel closes before the wake.
            let _wake = wake;
            let send = send;
            // Nobody may be waiting any more.
            let _ = send.send(work());
        })?;
        Ok(Self { receive, data, since: now, slow: false })
    }

    /// Takes the task out of `slot` once it is over, with its result or why there is none.
    pub fn poll(slot: &mut Option<Self>) -> Option<(D, Result<T, String>)> {
        let result = match slot.as_ref()?.receive.try_recv() {
            Ok(result) => Ok(result),
            Err(TryRecvError::Empty) => return None,
            Err(TryRecvError::Disconnected) => Err("the loading thread failed".to_owned()),
        };
        slot.take().map(|task| (task.data, result))
    }

    /// Marks the work as slow when it has taken a while; until then, how long that is away.
    pub fn tick(&mut self, now: Instant) -> Option<Duration> {
        let left = SLOW_AFTER.saturating_sub(now.saturating_duration_since(self.since));
        self.slow = left.is_zero();
        (!self.slow).then_some(left)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::{Receiver, channel};

    /// A task running `work`, and what hears its wake.
    fn task(work: impl FnOnce() -> u32 + Send + 'static) -> (Option<Task<u32, &'static str>>, Receiver<()>) {
        let (wake, woken) = channel();
        let hear = move || {
            let _ = wake.send(());
            // The thread is held here, so what is picked up is what was there when the wake was called.
            std::thread::sleep(Duration::from_millis(100));
        };
        let task = Task::spawn("data", Instant::now(), work, hear).unwrap();
        (Some(task), woken)
    }

    fn wait(woken: &Receiver<()>) {
        woken.recv_timeout(Duration::from_secs(10)).expect("the task never said it was over");
    }

    #[test]
    fn the_result_can_be_picked_up_as_soon_as_the_wake_is_heard() {
        let (mut slot, woken) = task(|| 7);
        wait(&woken);
        assert_eq!(Task::poll(&mut slot), Some(("data", Ok(7))));
        assert!(slot.is_none() && Task::poll(&mut slot).is_none());
    }

    #[test]
    fn a_thread_that_panics_ends_in_an_error_and_not_in_waiting() {
        let (mut slot, woken) = task(|| panic!("broken on purpose"));
        wait(&woken);
        assert!(matches!(Task::poll(&mut slot), Some((_, Err(_)))));
        assert!(slot.is_none());
    }

    #[test]
    fn the_result_of_a_replaced_task_is_never_delivered() {
        let (go, waiting) = channel::<()>();
        let (mut slot, old_woken) = task(|| 1);
        wait(&old_woken);
        // The first has its result ready when the second takes its place.
        let (newer, woken) = task(move || {
            let _ = waiting.recv();
            2
        });
        drop(std::mem::replace(&mut slot, newer));
        assert_eq!(Task::poll(&mut slot), None);
        go.send(()).unwrap();
        wait(&woken);
        assert_eq!(Task::poll(&mut slot), Some(("data", Ok(2))));
    }

    #[test]
    fn a_task_says_it_is_slow_only_after_the_time_it_asked_to_be_woken_in() {
        let (go, waiting) = channel::<()>();
        let now = Instant::now();
        let work = move || {
            let _ = waiting.recv();
        };
        let mut task = Task::spawn((), now, work, || {}).unwrap();
        let left = task.tick(now).expect("to be woken for the message");
        assert!(!task.slow);
        assert_eq!(task.tick(now + left), None);
        assert!(task.slow);
        drop(go);
    }
}
