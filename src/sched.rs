//! Fair scheduling for the shared server (v0.34).
//!
//! Every class of caller (one per tenant, plus one for callers without a
//! tenant) has its own FIFO queue. Workers take jobs with weighted
//! round-robin over the classes that have work: a class's turn lets it
//! start up to `weight` jobs, then the next class with work gets its turn.
//! Every job costs the same, so this is deficit round-robin with a quantum
//! of `weight` and a unit cost. The queues together never hold more than
//! `capacity` jobs; a push beyond that is refused, never waited on.
//!
//! The guarantee the server relies on (property-tested below): while a
//! class has work waiting, every other class starts at most its own
//! `weight` jobs before that class starts one. A tenant that floods its
//! queue therefore delays another tenant by at most one turn of each
//! class, whatever its backlog.

use std::collections::VecDeque;
use std::sync::{Condvar, Mutex};
use std::time::{Duration, Instant};

/// Why a job was not queued.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PushError {
    /// The queues hold `capacity` jobs already.
    Full,
    /// The scheduler was closed: the server is stopping.
    Closed,
}

struct State<T> {
    queues: Vec<VecDeque<T>>,
    weights: Vec<u32>,
    /// Jobs the class at `cursor` may still start in its current turn.
    credit: u32,
    cursor: usize,
    total: usize,
    capacity: usize,
    closed: bool,
}

impl<T> State<T> {
    /// The next job in weighted round-robin order.
    fn take(&mut self) -> Option<(usize, T)> {
        if self.total == 0 {
            return None;
        }
        let n = self.queues.len();
        for _ in 0..=n {
            let c = self.cursor;
            if self.queues[c].is_empty() {
                // A class without work loses the rest of its turn.
                self.credit = 0;
                self.cursor = (c + 1) % n;
                continue;
            }
            if self.credit == 0 {
                self.credit = self.weights[c];
            }
            let job = self.queues[c].pop_front().expect("queue is not empty");
            self.total -= 1;
            self.credit -= 1;
            if self.credit == 0 || self.queues[c].is_empty() {
                self.credit = 0;
                self.cursor = (c + 1) % n;
            }
            return Some((c, job));
        }
        unreachable!("total > 0 but every queue is empty")
    }
}

/// Per-class queues drained by weighted round-robin.
pub struct Scheduler<T> {
    state: Mutex<State<T>>,
    ready: Condvar,
}

impl<T> Scheduler<T> {
    /// One class per weight; a weight of 0 counts as 1.
    pub fn new(weights: Vec<u32>, capacity: usize) -> Self {
        assert!(!weights.is_empty(), "a scheduler needs at least one class");
        let weights: Vec<u32> = weights.into_iter().map(|w| w.max(1)).collect();
        Scheduler {
            state: Mutex::new(State {
                queues: weights.iter().map(|_| VecDeque::new()).collect(),
                weights,
                credit: 0,
                cursor: 0,
                total: 0,
                capacity,
                closed: false,
            }),
            ready: Condvar::new(),
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, State<T>> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Queues `job` for `class`, or says why not.
    pub fn push(&self, class: usize, job: T) -> Result<(), PushError> {
        let mut s = self.lock();
        if s.closed {
            return Err(PushError::Closed);
        }
        if s.total >= s.capacity {
            return Err(PushError::Full);
        }
        let class = class.min(s.queues.len() - 1);
        s.queues[class].push_back(job);
        s.total += 1;
        drop(s);
        self.ready.notify_one();
        Ok(())
    }

    /// The next job without waiting.
    pub fn try_pop(&self) -> Option<(usize, T)> {
        self.lock().take()
    }

    /// Waits for the next job; `None` once closed and empty.
    pub fn pop(&self) -> Option<(usize, T)> {
        let mut s = self.lock();
        loop {
            if let Some(j) = s.take() {
                return Some(j);
            }
            if s.closed {
                return None;
            }
            s = self.ready.wait(s).unwrap_or_else(|e| e.into_inner());
        }
    }

    /// Like [`pop`](Self::pop), but gives up after `timeout`.
    pub fn pop_timeout(&self, timeout: Duration) -> Option<(usize, T)> {
        let end = Instant::now() + timeout;
        let mut s = self.lock();
        loop {
            if let Some(j) = s.take() {
                return Some(j);
            }
            let now = Instant::now();
            if s.closed || now >= end {
                return None;
            }
            s = self
                .ready
                .wait_timeout(s, end - now)
                .unwrap_or_else(|e| e.into_inner())
                .0;
        }
    }

    /// Stops accepting jobs; waiting workers drain what is queued, then stop.
    pub fn close(&self) {
        self.lock().closed = true;
        self.ready.notify_all();
    }

    /// Jobs queued now, in all classes.
    pub fn len(&self) -> usize {
        self.lock().total
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Jobs queued now, per class.
    pub fn depths(&self) -> Vec<usize> {
        self.lock().queues.iter().map(VecDeque::len).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A small deterministic generator, so failures reproduce.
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

    #[test]
    fn each_class_is_fifo_and_nothing_is_lost() {
        let s = Scheduler::new(vec![1, 3, 2], 100);
        for i in 0..30 {
            s.push(i % 3, i).unwrap();
        }
        let mut seen = vec![vec![]; 3];
        while let Some((c, j)) = s.try_pop() {
            seen[c].push(j);
        }
        for (c, jobs) in seen.iter().enumerate() {
            let want: Vec<usize> = (0..30).filter(|i| i % 3 == c).collect();
            assert_eq!(jobs, &want);
        }
        assert!(s.is_empty());
    }

    #[test]
    fn capacity_is_shared_and_refused_not_waited_on() {
        let s = Scheduler::new(vec![1, 1], 3);
        s.push(0, 1).unwrap();
        s.push(0, 2).unwrap();
        s.push(1, 3).unwrap();
        assert_eq!(s.push(1, 4), Err(PushError::Full));
        assert_eq!(s.depths(), vec![2, 1]);
        s.close();
        assert_eq!(s.push(0, 5), Err(PushError::Closed));
        // Closing drains what is queued.
        assert_eq!(s.pop().map(|x| x.1), Some(1));
        assert_eq!(s.pop().map(|x| x.1), Some(3));
        assert_eq!(s.pop().map(|x| x.1), Some(2));
        assert_eq!(s.pop(), None);
    }

    #[test]
    fn a_flooding_class_takes_turns_by_weight() {
        // Class 0 has 100 jobs queued, class 1 has 5, weights 1 and 1.
        let s = Scheduler::new(vec![1, 1], 1000);
        for i in 0..100 {
            s.push(0, i).unwrap();
        }
        for i in 0..5 {
            s.push(1, 1000 + i).unwrap();
        }
        let order: Vec<usize> = std::iter::from_fn(|| s.try_pop().map(|x| x.0))
            .take(10)
            .collect();
        assert_eq!(order, vec![0, 1, 0, 1, 0, 1, 0, 1, 0, 1]);

        // Weight 3 against 1: three of class 1 per one of class 0.
        let s = Scheduler::new(vec![1, 3], 1000);
        for i in 0..20 {
            s.push(0, i).unwrap();
            s.push(1, i).unwrap();
        }
        let order: Vec<usize> = std::iter::from_fn(|| s.try_pop().map(|x| x.0))
            .take(8)
            .collect();
        assert_eq!(order, vec![0, 1, 1, 1, 0, 1, 1, 1]);
    }

    /// Property: while class `a` has work queued, any other class `b`
    /// starts at most `weight[b]` jobs between two jobs of `a` (and before
    /// `a`'s first, counted from when `a` became backlogged). Checked over
    /// random weights, arrivals and pops.
    #[test]
    fn no_class_waits_behind_more_than_each_others_weight() {
        let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
        for round in 0..400 {
            let classes = 2 + rng.below(5) as usize;
            let weights: Vec<u32> = (0..classes).map(|_| 1 + rng.below(6) as u32).collect();
            let s = Scheduler::new(weights.clone(), 10_000);
            // since[a][b]: jobs of b started since a last started one while backlogged.
            let mut since = vec![vec![0u32; classes]; classes];
            for _step in 0..600 {
                if rng.below(3) > 0 {
                    let c = rng.below(classes as u64) as usize;
                    let burst = 1 + rng.below(if c == 0 { 20 } else { 3 }) as usize;
                    for _ in 0..burst {
                        let was_empty = s.depths()[c] == 0;
                        s.push(c, ()).unwrap();
                        if was_empty {
                            since[c].iter_mut().for_each(|x| *x = 0);
                        }
                    }
                } else if let Some((got, ())) = s.try_pop() {
                    let depths = s.depths();
                    for a in 0..classes {
                        if a == got || depths[a] == 0 {
                            since[a].iter_mut().for_each(|x| *x = 0);
                        } else {
                            since[a][got] += 1;
                            assert!(
                                since[a][got] <= weights[got],
                                "round {round}: class {a} (backlogged) waited behind {} jobs of class {got} (weight {}); weights {weights:?}",
                                since[a][got],
                                weights[got]
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn pop_wakes_for_a_push_and_times_out_without_one() {
        let s = std::sync::Arc::new(Scheduler::new(vec![1], 4));
        let t0 = Instant::now();
        assert_eq!(s.pop_timeout(Duration::from_millis(50)), None);
        assert!(t0.elapsed() >= Duration::from_millis(50));
        let s2 = s.clone();
        let h = std::thread::spawn(move || s2.pop());
        std::thread::sleep(Duration::from_millis(20));
        s.push(0, 7).unwrap();
        assert_eq!(h.join().unwrap(), Some((0, 7)));
    }
}
