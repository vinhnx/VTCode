//! Incremental secret redaction across chunk boundaries.

use super::redact_secrets;
use std::ops::Range;

/// Incrementally redact streamed output without retaining the full stream.
///
/// Each call releases a prefix of the carried text, redacted on its own, so the
/// release point is chosen where no secret is split: never inside a run
/// without whitespace, never after the head of one, and never inside the
/// look-ahead that balances a generic type. Whatever [`redact_secrets`] does to
/// the whole text has been done to the released text once [`Self::finish`]
/// returns. Text is held back only while it could still turn out to be part of
/// a secret, within three bounds: a run longer than [`MAX_HELD_RUN_BYTES`] is
/// cut, since values that long are not credentials; a head followed by that
/// much whitespace is abandoned; and an open `<` is followed back at most
/// [`MAX_RELEASE_PASSES`] look-aheads, past which a value is redacted rather
/// than spared.
#[derive(Debug, Default)]
pub struct StreamingSecretRedactor {
    pending: String,
    /// Byte offsets in `pending` where its last run without whitespace begins
    /// and ends, moved forward as chunks arrive, so a long held run is not
    /// rescanned for its start on every chunk.
    last_run_start: usize,
    last_run_end: usize,
    /// Offset in `pending` where the value (`[^\s"']`) being carried begins.
    segment: usize,
    /// The `<` in `pending` that no `>` has closed, oldest first.
    open_angles: Vec<OpenAngle>,
    /// The `<` in `pending` closed by a `>` that may still be held back, since
    /// a release point can lie before the `>` that closes them.
    closed_angles: Vec<ClosedAngle>,
}

/// A `<` in the carried text, with the offset of the value it lies in.
#[derive(Debug, Clone, Copy)]
struct OpenAngle {
    at: usize,
    segment: usize,
}

/// A `<` and the offset of the `>` that closed it.
#[derive(Debug, Clone, Copy)]
struct ClosedAngle {
    opened: OpenAngle,
    closed: usize,
}

/// Text kept back so a secret split at an I/O boundary is seen whole.
pub(super) const STREAMING_REDACTION_CARRY_BYTES: usize = 1_024;

/// Longest run without whitespace that is held back whole, and the longest
/// whitespace that is skipped to find the head of a secret.
const MAX_HELD_RUN_BYTES: usize = 64 * 1024;

/// Characters before a release point that are checked for an unclosed `<`.
/// The redactor spares a code-shaped value only when the generic closes within
/// this many characters of the value, so an older `<` decides nothing.
const OPEN_GENERIC_CHARS: usize = 512;

/// Runs without whitespace, back from a release point, that are checked for
/// the head of a secret: an assignment's key with a separator of its own
/// (`key :`), and a `Bearer` with its token. A value waiting to arrive never
/// needs text further back.
const HEAD_RUNS: usize = 2;

/// Times a release point is moved back out of an open `<` or an open head.
const MAX_RELEASE_PASSES: usize = 32;

/// How far back an open `<` can be followed: one look-ahead of up to 4-byte
/// characters per pass. Closed `<` older than this are forgotten.
pub(super) const MAX_GENERIC_HOLD_BYTES: usize = MAX_RELEASE_PASSES * OPEN_GENERIC_CHARS * 4;

/// Values appended to the head before a release point. Together they complete
/// the head of every pattern whose head can end before whitespace: a token
/// after `Bearer ` or after an assignment's separator, the separator of an
/// assignment whose key is still waiting for it, and the token after a bare
/// `Bearer`.
const OPEN_HEAD_PROBES: [&str; 3] = [
    "xxxxxxxxxxxxxxxx=xxxxxxxxxxxxxxxxxxxxxxxx",
    "=xxxxxxxxxxxxxxxxxxxxxxxx",
    " xxxxxxxxxxxxxxxxxxxxxxxxxx",
];

impl StreamingSecretRedactor {
    /// Redact and return the safe prefix of `chunk`. The returned string may
    /// be empty while the carry window is being filled, or while a run or the
    /// start of a secret is held back until the rest of it arrives.
    pub fn push(&mut self, chunk: &str) -> String {
        let offset = self.pending.len();
        if let Some(index) = chunk.rfind(is_space) {
            self.last_run_start = offset + index + 1;
        }
        if let Some((index, character)) = chunk.char_indices().rev().find(|(_, character)| !is_space(*character)) {
            self.last_run_end = offset + index + character.len_utf8();
        }
        for (index, &byte) in chunk.as_bytes().iter().enumerate() {
            let at = offset + index;
            match byte {
                b'<' => self.open_angles.push(OpenAngle { at, segment: self.segment }),
                b'>' => {
                    if let Some(opened) = self.open_angles.pop() {
                        self.closed_angles.push(ClosedAngle { opened, closed: at });
                    }
                }
                _ => {}
            }
            if byte.is_ascii_whitespace() || matches!(byte, b'"' | b'\'' | b'=' | b':') {
                self.segment = at + 1;
            }
        }
        self.pending.push_str(chunk);
        if self.pending.len() <= STREAMING_REDACTION_CARRY_BYTES && !self.pending.contains('\n') {
            return String::new();
        }

        let release = self.safe_release();
        let forget = self
            .pending
            .len()
            .saturating_sub(STREAMING_REDACTION_CARRY_BYTES + MAX_GENERIC_HOLD_BYTES);
        let stale = self.closed_angles.partition_point(|angle| angle.closed < forget);
        let _ = self.closed_angles.drain(..stale);
        if release == 0 {
            return String::new();
        }
        let held = self.pending.split_off(release);
        self.last_run_start = self.last_run_start.saturating_sub(release);
        self.last_run_end = self.last_run_end.saturating_sub(release);
        self.segment = self.segment.saturating_sub(release);
        self.shift_angles(release);
        redact_secrets(std::mem::replace(&mut self.pending, held))
    }

    /// Redact and return the final carried suffix.
    pub fn finish(self) -> String {
        redact_secrets(self.pending)
    }

    /// Byte offset where the carried text may be cut without splitting a
    /// secret: everything before the carry window, or before the unfinished
    /// last line when that line ends inside the window, moved back out of a
    /// run without whitespace, of the head of a secret, and of an open generic.
    /// A point that is still unsafe after [`MAX_RELEASE_PASSES`] moves back is
    /// cut when only a generic is open there, and held while a head is.
    fn safe_release(&self) -> usize {
        let len = self.pending.len();
        let window_start = len.saturating_sub(STREAMING_REDACTION_CARRY_BYTES);
        let last_line_start = self.pending.rfind('\n').map_or(0, |index| index + 1);
        let mut release = self.pending.floor_char_boundary(window_start.max(last_line_start));
        let mut held_for_head = false;
        for _ in 0..MAX_RELEASE_PASSES {
            let boundary = self.run_start(release);
            release = boundary.start;
            if boundary.inside_long_run {
                return release;
            }
            // A secret may begin just before the cut and continue after it: a
            // token after `Bearer `, the value of an assignment whose key or
            // separator has arrived, or the rest of a generic type. Each pass
            // moves the cut back to where that begins.
            if let Some(opens_at) = self.open_generic(release) {
                release = opens_at;
                held_for_head = false;
                continue;
            }
            let Some(head_start) = self.open_head(release) else {
                return release;
            };
            release = head_start;
            held_for_head = true;
        }
        if held_for_head {
            0
        } else {
            self.run_start(release).start
        }
    }

    /// `release` moved back to where the run without whitespace around it
    /// begins, so a token is never cut. A run too long to hold is left cut.
    fn run_start(&self, release: usize) -> RunBoundary {
        let at = |index: usize| {
            self.pending
                .as_bytes()
                .get(index)
                .is_some_and(|byte| !byte.is_ascii_whitespace())
        };
        if !at(release.wrapping_sub(1)) || !at(release) {
            return RunBoundary { start: release, inside_long_run: false };
        }
        let run_start = if self.last_run_start <= release {
            self.last_run_start
        } else {
            // Whitespace follows the cut, so the run it is inside ended earlier.
            self.pending
                .get(..release)
                .and_then(|head| head.rfind(is_space))
                .map_or(0, |index| index + 1)
        };
        let inside_long_run = release - run_start > MAX_HELD_RUN_BYTES;
        RunBoundary {
            start: if inside_long_run { release } else { run_start },
            inside_long_run,
        }
    }

    /// Position of the `<` that the text before a release point holds open,
    /// when a value ending before the point could still be spared as code once
    /// its generic closes: the oldest `<` within the look-ahead of
    /// [`super::spaced_generic_value`] that lies in a value starting as a type with
    /// generic args does and that no `>` has closed by then. The redactor
    /// balances a generic across line breaks before it spares a code-shaped
    /// value, and until the generic closes it cannot tell such a value from a
    /// secret. Any other `<` belongs to a value that is redacted whatever
    /// follows, so prose such as `a < b` and comparisons in code never hold
    /// the stream back.
    fn open_generic(&self, release: usize) -> Option<usize> {
        let from = self.budget_start(release);
        let mut classified = None;
        let open = self
            .open_angles
            .get(self.open_angles.partition_point(|angle| angle.at < from)..)
            .into_iter()
            .flatten()
            .take_while(|angle| angle.at < release);
        let closed = self
            .closed_angles
            .get(self.closed_angles.partition_point(|angle| angle.closed < release)..)
            .into_iter()
            .flatten()
            .filter(|angle| angle.opened.at >= from && angle.opened.at < release)
            .map(|angle| &angle.opened);
        open.chain(closed)
            .filter(|angle| self.in_generic_value(angle, &mut classified))
            .map(|angle| angle.at)
            .min()
    }

    /// Offset where the look-ahead of a value ending at `release` begins:
    /// [`OPEN_GENERIC_CHARS`] characters earlier.
    fn budget_start(&self, release: usize) -> usize {
        let before = self.pending.get(..release).unwrap_or_default();
        let ascii = before.floor_char_boundary(release.saturating_sub(OPEN_GENERIC_CHARS));
        if before.get(ascii..).is_some_and(str::is_ascii) {
            return ascii;
        }
        before
            .char_indices()
            .rev()
            .nth(OPEN_GENERIC_CHARS.saturating_sub(1))
            .map_or(0, |(index, _)| index)
    }

    /// Whether a `<` lies in a value that could be spared as code once its
    /// generic closes. A value is examined once: `classified` remembers the
    /// last one.
    fn in_generic_value(&self, angle: &OpenAngle, classified: &mut Option<(usize, bool)>) -> bool {
        if classified.is_none_or(|(segment, _)| segment != angle.segment) {
            *classified = Some((angle.segment, self.opens_generic_at(angle.segment)));
        }
        *classified == Some((angle.segment, true))
    }

    /// Move the tracked `<` with the carried text once `release` bytes of it
    /// have been let go, dropping the ones that went with them.
    fn shift_angles(&mut self, release: usize) {
        self.open_angles.retain(|angle| angle.at >= release);
        self.closed_angles.retain(|angle| angle.opened.at >= release);
        for angle in &mut self.open_angles {
            angle.at -= release;
            angle.segment = angle.segment.saturating_sub(release);
        }
        for angle in &mut self.closed_angles {
            angle.opened.at -= release;
            angle.opened.segment = angle.opened.segment.saturating_sub(release);
            angle.closed -= release;
        }
    }

    /// Whether the value at `start` begins as a type with generic args does
    /// (`Option<`, `std::vector<`, `&Vec<`) and is long enough to be captured,
    /// so that a `<` in it can belong to a value [`super::is_code_expression_value`]
    /// spares.
    fn opens_generic_at(&self, start: usize) -> bool {
        let bytes = self.pending.as_bytes();
        let mut index = start;
        while bytes.get(index).is_some_and(|byte| matches!(byte, b'&' | b'*')) {
            index += 1;
        }
        if !bytes.get(index).is_some_and(|byte| byte.is_ascii_alphabetic() || *byte == b'_') {
            return false;
        }
        while bytes
            .get(index)
            .is_some_and(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b':' | b'.'))
        {
            index += 1;
        }
        bytes.get(index) == Some(&b'<') && contiguous_run_length(&self.pending, start..start + 8) == 8
    }

    /// Start of the text to hold back when the text before a release point
    /// could be the head of a secret whose value has not arrived: `None` when
    /// it cannot. The last [`HEAD_RUNS`] runs are probed with single spaces
    /// standing in for the whitespace, which the patterns tell apart only as
    /// whitespace and which is not what has to be held.
    fn open_head(&self, release: usize) -> Option<usize> {
        if release.saturating_sub(self.last_run_end) > MAX_HELD_RUN_BYTES {
            return None;
        }
        let mut runs: Vec<&str> = Vec::new();
        let (mut start, mut end) = (release, release.min(self.last_run_end));
        while runs.len() < HEAD_RUNS {
            let Some(run) = self.run_before(end) else {
                break;
            };
            start = run.start;
            end = run.start;
            runs.push(self.pending.get(run).unwrap_or_default());
        }
        runs.reverse();
        let mut head = runs.join(" ");
        // Nothing at a release point continues a run, so a value starts after a space.
        head.push(' ');
        opens_secret(&head).then_some(start)
    }

    /// The run without whitespace that ends before `end`, once the whitespace
    /// before `end` is skipped: `None` when there is none, or when that
    /// whitespace is longer than any run is held.
    fn run_before(&self, end: usize) -> Option<Range<usize>> {
        let bytes = self.pending.as_bytes();
        let mut run_end = end;
        while run_end > 0
            && end - run_end <= MAX_HELD_RUN_BYTES
            && bytes.get(run_end - 1).is_some_and(|byte| byte.is_ascii_whitespace())
        {
            run_end -= 1;
        }
        let mut run_start = run_end;
        while run_start > 0 && bytes.get(run_start - 1).is_some_and(|byte| !byte.is_ascii_whitespace()) {
            run_start -= 1;
        }
        (run_start < run_end).then_some(run_start..run_end)
    }
}

/// Where a release point lands once it is moved out of a run without whitespace.
struct RunBoundary {
    start: usize,
    /// The run is longer than is held whole, so the point was left inside it.
    inside_long_run: bool,
}

fn is_space(character: char) -> bool {
    character.is_ascii_whitespace()
}

/// How many of `indices`, from the first, are bytes of `text` that are not
/// whitespace.
fn contiguous_run_length(text: &str, indices: impl Iterator<Item = usize>) -> usize {
    indices
        .map(|index| text.as_bytes().get(index).is_some_and(|byte| !byte.is_ascii_whitespace()))
        .take_while(|in_run| *in_run)
        .count()
}

/// Whether the text ending at a release point could be the start of a secret:
/// appending a value makes the redactor replace text it leaves alone as is.
fn opens_secret(head: &str) -> bool {
    // A probe that leaves the text as is says nothing; one that makes the
    // redactor replace something is compared with the head alone, since the
    // head may already hold complete secrets.
    let mut alone = None;
    for probe in OPEN_HEAD_PROBES {
        let with_value = format!("{head}{probe}");
        let redacted = redact_secrets(with_value.clone());
        if redacted == with_value {
            continue;
        }
        let alone = alone.get_or_insert_with(|| redact_secrets(head.to_string()));
        if redacted != format!("{alone}{probe}") {
            return true;
        }
    }
    false
}
