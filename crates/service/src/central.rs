// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Reads the file with the central profiles that a policy names.
//!
//! [`run`] looks at the policy every minute and reads the file when the
//! policy changed, when the last reading failed and in an interval. Reading
//! runs on a thread of its own: a share that does not answer holds up
//! neither the service nor its stop. What happens with the content is up to
//! [`Shared::set_central`]. Details in
//! `docs/profile-store.md#central-profiles`.

use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use netmorph_core::exchange;
use netmorph_core::profile::ProfileDocument;
use netmorph_i18n::tr;
use tokio::sync::{oneshot, watch};

use crate::handler::Shared;

/// Where the central profiles come from.
pub trait Source: Send + Sync + 'static {
    /// The file named by the policy, `None` without the policy.
    fn path(&self) -> io::Result<Option<PathBuf>>;

    /// Reads the file. May take as long as the share needs.
    fn read(&self, path: &Path) -> Result<ProfileDocument, String>;
}

/// Reads the policy and the file of the computer the service runs on.
#[derive(Debug, Clone, Copy, Default)]
pub struct PolicySource;

impl Source for PolicySource {
    fn path(&self) -> io::Result<Option<PathBuf>> {
        netmorph_platform::policy::central_profiles()
    }

    fn read(&self, path: &Path) -> Result<ProfileDocument, String> {
        exchange::read_file(path)
    }
}

/// The times of the reader.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Timing {
    /// Time between two looks at the policy, also until a failed reading
    /// is tried again.
    pub check: Duration,
    /// Time between two readings of the file.
    pub refresh: Duration,
}

impl Default for Timing {
    fn default() -> Self {
        Self {
            check: Duration::from_secs(60),
            refresh: Duration::from_secs(15 * 60),
        }
    }
}

/// Keeps the central profiles up to date until `stop` turns true or its
/// sender is gone.
pub async fn run<H: Send + Sync + 'static>(
    shared: Arc<Shared<H>>,
    mut stop: watch::Receiver<bool>,
    source: Arc<dyn Source>,
    timing: Timing,
) {
    // File and time of the last reading, `None` if it failed.
    let mut current: Option<(PathBuf, Instant)> = None;
    let mut ticker = tokio::time::interval(timing.check);
    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        tokio::select! {
            _ = stop.wait_for(|stop| *stop) => return,
            _ = ticker.tick() => {}
        }
        let path = match source.path() {
            Ok(Some(path)) => path,
            Ok(None) => {
                current = None;
                shared.remove_central();
                continue;
            }
            Err(error) => {
                current = None;
                shared.central_policy_failed(&error);
                continue;
            }
        };
        if current
            .as_ref()
            .is_some_and(|(read, time)| *read == path && time.elapsed() < timing.refresh)
        {
            continue;
        }
        let content = tokio::select! {
            _ = stop.wait_for(|stop| *stop) => return,
            content = read(&source, &path) => content,
        };
        current = shared
            .set_central(&path, content)
            .then(|| (path, Instant::now()));
    }
}

/// Reads the file on a thread of its own, which is left behind when the
/// service stops.
async fn read(source: &Arc<dyn Source>, path: &Path) -> Result<ProfileDocument, String> {
    // Relative to the working directory of the service it names no file
    // anybody expects.
    if !path.is_absolute() {
        return Err(tr!("central.the-path-in-the-policy").to_owned());
    }
    let (sender, receiver) = oneshot::channel();
    let source = Arc::clone(source);
    let path = path.to_owned();
    std::thread::Builder::new()
        .name(tr!("central.central-profiles").to_owned())
        .spawn(move || {
            let _ = sender.send(source.read(&path));
        })
        .map_err(|error| tr!("central.cannot-start-a-thread", error))?;
    receiver
        .await
        .unwrap_or_else(|_| Err(tr!("central.reading-the-file-ended-unexpectedly").to_owned()))
}

#[cfg(test)]
mod tests {
    use std::sync::{Mutex, PoisonError, mpsc};

    use super::*;
    use netmorph_core::cipher::TestCipher;
    use netmorph_core::log::Logger;
    use netmorph_core::profile::Profile;

    use crate::system::SystemSettings;

    const FAST: Timing = Timing {
        check: Duration::from_millis(10),
        refresh: Duration::from_millis(50),
    };

    /// An absolute path on every system.
    fn file(name: &str) -> PathBuf {
        std::env::temp_dir().join(name)
    }

    fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
        mutex.lock().unwrap_or_else(PoisonError::into_inner)
    }

    type Content = Result<ProfileDocument, String>;

    struct Fake {
        path: Mutex<Option<PathBuf>>,
        content: Mutex<Content>,
        reads: Mutex<usize>,
        /// If set, a reading waits until the sender is gone.
        hang: Mutex<Option<mpsc::Receiver<()>>>,
    }

    impl Source for Fake {
        fn path(&self) -> io::Result<Option<PathBuf>> {
            Ok(lock(&self.path).clone())
        }

        fn read(&self, _: &Path) -> Content {
            *lock(&self.reads) += 1;
            let hang = lock(&self.hang).take();
            if let Some(hang) = hang {
                let _ = hang.recv();
            }
            lock(&self.content).clone()
        }
    }

    fn named(name: &str) -> Content {
        Ok(ProfileDocument {
            profiles: vec![Profile::new(name)],
            ..ProfileDocument::default()
        })
    }

    struct Run {
        shared: Arc<Shared<SystemSettings>>,
        fake: Arc<Fake>,
        stop: watch::Sender<bool>,
        task: tokio::task::JoinHandle<()>,
    }

    fn open(dir: &tempfile::TempDir) -> Arc<Shared<SystemSettings>> {
        Arc::new(Shared::with_system(
            Ok(dir.path().to_owned()),
            Logger::new(false),
            SystemSettings,
            Arc::new(TestCipher(1)),
        ))
    }

    fn start(dir: &tempfile::TempDir, path: Option<PathBuf>, content: Content) -> Run {
        start_with(dir, path, content, None, FAST)
    }

    fn start_with(
        dir: &tempfile::TempDir,
        path: Option<PathBuf>,
        content: Content,
        hang: Option<mpsc::Receiver<()>>,
        timing: Timing,
    ) -> Run {
        let shared = open(dir);
        let fake = Arc::new(Fake {
            path: Mutex::new(path),
            content: Mutex::new(content),
            reads: Mutex::new(0),
            hang: Mutex::new(hang),
        });
        let (stop, stopped) = watch::channel(false);
        let task = tokio::spawn(run(
            Arc::clone(&shared),
            stopped,
            Arc::clone(&fake) as Arc<dyn Source>,
            timing,
        ));
        Run {
            shared,
            fake,
            stop,
            task,
        }
    }

    fn names(shared: &Shared<SystemSettings>) -> Vec<String> {
        let document = shared.document().unwrap();
        document.profiles.into_iter().map(|p| p.name).collect()
    }

    async fn wait_for(what: &str, done: impl Fn() -> bool) {
        for _ in 0..500 {
            if done() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("{what} did not happen");
    }

    async fn end(run: Run) {
        run.stop.send(true).unwrap();
        run.task.await.unwrap();
    }

    #[tokio::test]
    async fn the_profiles_follow_the_file_and_the_policy() {
        let dir = tempfile::tempdir().unwrap();
        let run = start(&dir, Some(file("central.json")), named("Line 1"));
        wait_for("reading", || names(&run.shared) == ["Line 1"]).await;

        // The content changes, then the file is damaged: the last profiles
        // stay.
        *lock(&run.fake.content) = named("Line 2");
        wait_for("refreshing", || names(&run.shared) == ["Line 2"]).await;
        *lock(&run.fake.content) = Err("not reachable".to_owned());
        let reads = *lock(&run.fake.reads);
        wait_for("trying again", || *lock(&run.fake.reads) > reads + 2).await;
        assert_eq!(names(&run.shared), ["Line 2"]);

        // Another file takes their place.
        *lock(&run.fake.path) = Some(file("other.json"));
        *lock(&run.fake.content) = named("Line 3");
        wait_for("the other file", || names(&run.shared) == ["Line 3"]).await;

        *lock(&run.fake.path) = None;
        wait_for("removing", || names(&run.shared).is_empty()).await;
        end(run).await;
    }

    #[tokio::test]
    async fn the_copy_is_used_until_the_file_can_be_read() {
        let dir = tempfile::tempdir().unwrap();
        let first = start(&dir, Some(file("central.json")), named("Line 1"));
        wait_for("reading", || names(&first.shared) == ["Line 1"]).await;
        let ids = first.shared.document().unwrap().profiles[0].id;
        end(first).await;

        // Started without a connection to the share.
        let run = start(&dir, Some(file("central.json")), Err("offline".to_owned()));
        assert_eq!(names(&run.shared), ["Line 1"]);
        wait_for("trying", || *lock(&run.fake.reads) > 1).await;
        assert_eq!(run.shared.document().unwrap().profiles[0].id, ids);
        end(run).await;

        // Without the policy the copy goes as well.
        let run = start(&dir, None, Err("not asked".to_owned()));
        wait_for("removing", || names(&run.shared).is_empty()).await;
        assert_eq!(*lock(&run.fake.reads), 0);
        end(run).await;
        assert!(names(&open(&dir)).is_empty());
    }

    #[tokio::test]
    async fn the_file_is_read_again_only_after_the_interval() {
        let dir = tempfile::tempdir().unwrap();
        let timing = Timing {
            refresh: Duration::from_secs(3600),
            ..FAST
        };
        let path = Some(file("central.json"));
        let run = start_with(&dir, path, named("Line 1"), None, timing);
        wait_for("reading", || names(&run.shared) == ["Line 1"]).await;
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert_eq!(*lock(&run.fake.reads), 1);
        end(run).await;
    }

    #[tokio::test]
    async fn a_relative_path_is_not_read() {
        let dir = tempfile::tempdir().unwrap();
        let run = start(&dir, Some("central.json".into()), named("Line 1"));
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert!(names(&run.shared).is_empty());
        assert_eq!(*lock(&run.fake.reads), 0);
        end(run).await;
    }

    #[tokio::test]
    async fn a_share_that_does_not_answer_holds_nothing_up() {
        let dir = tempfile::tempdir().unwrap();
        let (release, hang) = mpsc::channel();
        let path = Some(file("central.json"));
        let run = start_with(&dir, path, named("Line 1"), Some(hang), FAST);
        wait_for("reading", || *lock(&run.fake.reads) == 1).await;
        tokio::time::timeout(Duration::from_secs(5), end(run))
            .await
            .unwrap();
        drop(release);
    }
}
