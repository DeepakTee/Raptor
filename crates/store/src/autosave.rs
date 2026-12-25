use std::time::{Duration, Instant};

/// How long after the last key the text is written.
const REST: Duration = Duration::from_millis(500);
/// The longest that text stays unwritten while typing goes on. Leaves a tenth of
/// a second for the writing itself, so that a crash loses at most one second.
const LONGEST: Duration = Duration::from_millis(900);

/// Decides when to write a tab's text (FIL-1). Knows no clock: the caller says
/// what time it is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Autosave {
    /// The first and the last change that are not written.
    waiting: Option<(Instant, Instant)>,
}

impl Autosave {
    /// The text has changed.
    pub fn changed(&mut self, now: Instant) {
        let first = self.waiting.map_or(now, |(first, _)| first);
        self.waiting = Some((first, now));
    }

    /// When to write, if there is anything to write. Another change may move it.
    pub fn due(&self) -> Option<Instant> {
        self.waiting.map(|(first, last)| (last + REST).min(first + LONGEST))
    }

    /// Whether to write now. If so, everything up to now counts as written. Call
    /// [`changed`](Self::changed) again if the writing fails.
    pub fn take(&mut self, now: Instant) -> bool {
        let due = self.due().is_some_and(|due| due <= now);
        if due {
            self.waiting = None;
        }
        due
    }

    /// Whether anything is not written.
    pub fn is_waiting(&self) -> bool {
        self.waiting.is_some()
    }

    /// Everything was written for another reason, such as closing the tab.
    pub fn written(&mut self) {
        self.waiting = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MS: Duration = Duration::from_millis(1);

    #[test]
    fn writes_half_a_second_after_the_last_key() {
        let start = Instant::now();
        let mut autosave = Autosave::default();
        assert_eq!(autosave.due(), None);
        autosave.changed(start);
        autosave.changed(start + 200 * MS);
        assert_eq!(autosave.due(), Some(start + 700 * MS));
        assert!(!autosave.take(start + 699 * MS));
        assert!(autosave.take(start + 700 * MS));
        assert!(!autosave.is_waiting() && !autosave.take(start + 5000 * MS));
    }

    #[test]
    fn steady_typing_is_written_every_second() {
        let start = Instant::now();
        let mut autosave = Autosave::default();
        let (mut oldest, mut longest, mut writes) = (None, Duration::ZERO, 0);
        for tick in 0..60_000 {
            let now = start + tick * MS;
            if tick % 80 == 0 {
                autosave.changed(now);
                oldest.get_or_insert(now);
            }
            if autosave.take(now) {
                longest = longest.max(now - oldest.take().unwrap());
                writes += 1;
            }
        }
        assert!(longest <= Duration::from_secs(1), "{longest:?}");
        assert!((60..=70).contains(&writes), "{writes}");
    }
}
