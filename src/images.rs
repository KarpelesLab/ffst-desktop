//! Pictures from the network: thumbnails, posters, channel icons.
//!
//! The view asks with [`Images::get`] for each picture it shows, every time
//! it's built. What isn't there yet is queued; worker threads fetch and
//! decode it and tell the app, which builds the view again. A picture still
//! queued when the view stopped asking for it (its card scrolled away, the
//! page was left) is dropped instead of fetched, and decoded pictures are
//! forgotten, least recently shown first, past a memory budget.

use std::collections::HashMap;
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::Duration;

use stipple::prelude::Pixmap;

/// Decoded pictures kept, in bytes of pixels.
const BUDGET: usize = 96 * 1024 * 1024;
/// A queued picture nobody asked for in this many view builds is dropped.
const STALE_BUILDS: u64 = 2;
/// How long before a failed picture is tried again, in view builds.
const RETRY_BUILDS: u64 = 600;

enum Slot {
    /// Queued or being fetched; `wanted` is the last view build that asked.
    Pending {
        wanted: u64,
    },
    Ready {
        image: Arc<Pixmap>,
        used: u64,
    },
    /// It couldn't be fetched or decoded, at build `at`.
    Failed {
        at: u64,
    },
}

#[derive(Default)]
struct State {
    /// Counts view builds.
    build: u64,
    slots: HashMap<String, Slot>,
    /// URLs to fetch, newest last: what was just scrolled to goes first.
    queue: Vec<String>,
    /// Bytes of pixels in the `Ready` slots.
    bytes: usize,
}

type Wake = Box<dyn Fn() + Send + Sync>;

struct Inner {
    state: Mutex<State>,
    ready: Condvar,
    /// Tells the app a picture arrived.
    notify: OnceLock<Wake>,
}

/// The cache and its workers. Clones share them.
#[derive(Clone)]
pub struct Images {
    inner: Arc<Inner>,
}

impl std::fmt::Debug for Images {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let st = self.lock();
        f.debug_struct("Images")
            .field("pictures", &st.slots.len())
            .field("queued", &st.queue.len())
            .field("bytes", &st.bytes)
            .finish()
    }
}

impl Images {
    /// A cache that fetches with `workers` threads. With none it only holds
    /// what [`insert`](Self::insert) puts in it (the tests).
    pub fn new(workers: usize) -> Self {
        let images = Images {
            inner: Arc::new(Inner {
                state: Mutex::new(State::default()),
                ready: Condvar::new(),
                notify: OnceLock::new(),
            }),
        };
        for i in 0..workers {
            let worker = images.clone();
            std::thread::Builder::new()
                .name(format!("images-{i}"))
                .spawn(move || worker.work())
                .expect("image worker thread");
        }
        images
    }

    /// Call `notify` (on a worker thread) whenever a picture arrived.
    pub fn on_ready(&self, notify: impl Fn() + Send + Sync + 'static) {
        let _ = self.inner.notify.set(Box::new(notify));
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        self.inner.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// A view build starts: what it doesn't ask for again goes stale.
    pub fn begin_build(&self) {
        self.lock().build += 1;
    }

    /// The picture at `url` if it's here; otherwise queue it and return
    /// `None` (the view shows a placeholder and is built again when it
    /// arrives).
    pub fn get(&self, url: &str) -> Option<Arc<Pixmap>> {
        let mut st = self.lock();
        let build = st.build;
        match st.slots.get_mut(url) {
            Some(Slot::Ready { image, used }) => {
                *used = build;
                return Some(image.clone());
            }
            Some(Slot::Pending { wanted }) => {
                *wanted = build;
                return None;
            }
            Some(Slot::Failed { at }) if build - *at < RETRY_BUILDS => return None,
            _ => {}
        }
        st.slots
            .insert(url.to_string(), Slot::Pending { wanted: build });
        st.queue.push(url.to_string());
        drop(st);
        self.inner.ready.notify_one();
        None
    }

    /// Put a picture in the cache as if it had been fetched.
    #[cfg(test)]
    pub fn insert(&self, url: &str, image: Pixmap) {
        let mut st = self.lock();
        st.store(url, Some(image));
    }

    /// A worker: take the newest job still wanted, fetch it, store it.
    fn work(&self) {
        loop {
            let url = {
                let mut st = self.lock();
                loop {
                    match st.queue.pop() {
                        Some(url) => {
                            let wanted = match st.slots.get(&url) {
                                Some(Slot::Pending { wanted }) => *wanted,
                                _ => continue,
                            };
                            if st.build.saturating_sub(wanted) > STALE_BUILDS {
                                // Nobody is looking at it any more.
                                st.slots.remove(&url);
                                continue;
                            }
                            break url;
                        }
                        None => {
                            st = self.inner.ready.wait(st).unwrap_or_else(|e| e.into_inner());
                        }
                    }
                }
            };
            let image = fetch(&url);
            self.lock().store(&url, image);
            if let Some(notify) = self.inner.notify.get() {
                notify();
            }
        }
    }
}

impl State {
    fn store(&mut self, url: &str, image: Option<Pixmap>) {
        let slot = match image {
            Some(image) => {
                self.bytes += image.as_bytes().len();
                Slot::Ready {
                    image: Arc::new(image),
                    used: self.build,
                }
            }
            None => Slot::Failed { at: self.build },
        };
        if let Some(Slot::Ready { image, .. }) = self.slots.insert(url.to_string(), slot) {
            self.bytes -= image.as_bytes().len();
        }
        self.evict();
    }

    /// Forget the pictures shown longest ago until the rest fit the budget.
    /// What the last build showed stays, whatever it weighs.
    fn evict(&mut self) {
        if self.bytes <= BUDGET {
            return;
        }
        let mut old: Vec<(u64, String, usize)> = self
            .slots
            .iter()
            .filter_map(|(url, slot)| match slot {
                Slot::Ready { image, used } if *used + 1 < self.build => {
                    Some((*used, url.clone(), image.as_bytes().len()))
                }
                _ => None,
            })
            .collect();
        old.sort();
        for (_, url, bytes) in old {
            if self.bytes <= BUDGET {
                break;
            }
            self.slots.remove(&url);
            self.bytes -= bytes;
        }
    }
}

/// Fetch and decode one picture; `None` when either fails.
fn fetch(url: &str) -> Option<Pixmap> {
    let response = rsurl::Request::get(url)
        .ok()?
        .connect_timeout(Duration::from_secs(10))
        .max_time(Duration::from_secs(30))
        .send()
        .ok()?;
    if response.status != 200 {
        return None;
    }
    Pixmap::decode(&response.body).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use stipple::prelude::PhysicalSize;

    fn picture(side: u32) -> Pixmap {
        Pixmap::new(PhysicalSize::new(side, side))
    }

    #[test]
    fn inserted_pictures_are_served_and_others_queue() {
        let images = Images::new(0);
        images.begin_build();
        assert!(images.get("https://example/a").is_none());
        images.insert("https://example/a", picture(4));
        assert!(images.get("https://example/a").is_some());
        // Asking again while it's queued doesn't queue it twice.
        assert!(images.get("https://example/b").is_none());
        assert!(images.get("https://example/b").is_none());
        assert_eq!(
            images.lock().queue,
            ["https://example/a", "https://example/b"]
        );
    }

    #[test]
    fn old_pictures_are_evicted_past_the_budget() {
        let images = Images::new(0);
        // 2048 x 2048 x 4 bytes = 16 MiB each: seven don't fit in 96 MiB.
        for i in 0..7 {
            images.begin_build();
            images.insert(&format!("https://example/{i}"), picture(2048));
        }
        images.begin_build();
        let st = images.lock();
        assert!(st.bytes <= BUDGET);
        assert!(!st.slots.contains_key("https://example/0"));
        assert!(st.slots.contains_key("https://example/6"));
    }
}
