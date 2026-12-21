// Ported from ProteoWizard pwiz_tools/commandline/msconvert.cpp (UserFeedbackIterationListener)
// and pwiz/utility/misc/IterationListener.cpp (IterationListenerRegistry) at ed8dc8a
// (Apache-2.0). See NOTICE.

//! `--verbose` progress lines.

use rawbridge_msdata::io::Progress;
use std::time::{SystemTime, UNIX_EPOCH};

/// How often the registry forwards updates to the listener.
#[derive(Clone, Copy, Debug)]
pub enum Period {
    /// Every n-th iteration (`addListener(listener, n)`; mergeFiles uses 100).
    Iterations(usize),
    /// When `time()` has advanced by at least this many seconds (`addListenerWithTimer`;
    /// processFile uses 0.5).
    Seconds(f64),
}

/// `IterationListenerRegistry` with one `UserFeedbackIterationListener`, writing to `sink`
/// (msconvert's `os_`).
pub struct Feedback<'a> {
    sink: &'a mut dyn FnMut(&str),
    period: Period,
    // registry state
    timestamp: i64,
    last_index: usize,
    last_message: Option<String>,
    // listener state
    longest: usize,
    listener_message: Option<String>,
    listener_index: usize,
    listener_count: usize,
}

fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

impl<'a> Feedback<'a> {
    /// A registry forwarding to `sink` every `period`.
    pub fn new(sink: &'a mut dyn FnMut(&str), period: Period) -> Self {
        Feedback {
            sink,
            period,
            timestamp: 0,
            last_index: 0,
            last_message: None,
            longest: 0,
            listener_message: None,
            listener_index: 0,
            listener_count: 0,
        }
    }

    /// `UserFeedbackIterationListener::update`.
    fn listener_update(&mut self, index: usize, count: usize, message: &str) {
        let changed = self.listener_message.as_deref() != Some(message);
        if changed {
            self.listener_message = Some(message.to_string());
        }
        // skip update if nothing has changed (update was purely to allow for cancellation)
        if !changed && index == self.listener_index && count == self.listener_count {
            return;
        }
        self.listener_index = index;
        self.listener_count = count;
        // spectrum and chromatogram lists both iterate; put them on different lines
        if changed || (message.is_empty() && index + 1 >= count) {
            (self.sink)("\n");
        }
        let mut s = if message.is_empty() {
            format!("{}/{}", index + 1, count)
        } else {
            format!("{message}: {}/{}", index + 1, count)
        };
        self.longest = self.longest.max(s.len());
        let pad = self.longest - s.len();
        s.push_str(&" ".repeat(pad)); // erase the rest of the previous line
        s.push('\r');
        (self.sink)(&s);
    }
}

impl Progress for Feedback<'_> {
    /// `IterationListenerRegistry::broadcastUpdateMessage`. pwiz compares message *addresses*
    /// to detect a new message; the clone compares the text.
    fn update(&mut self, index: usize, count: usize, message: &str) -> bool {
        let t = now();
        let increased = index > self.last_index || self.last_message.as_deref() != Some(message);
        let periodic = match self.period {
            Period::Iterations(n) => n > 0 && (index + 1).is_multiple_of(n),
            Period::Seconds(s) => (t - self.timestamp) as f64 >= s,
        };
        let should =
            index == 0 || (increased && count > 0 && index + 1 >= count) || (increased && periodic);
        if should {
            self.listener_update(index, count, message);
            if let Period::Seconds(_) = self.period {
                self.timestamp = t;
            }
            self.last_index = index;
            self.last_message = Some(message.to_string());
        }
        true
    }
}
