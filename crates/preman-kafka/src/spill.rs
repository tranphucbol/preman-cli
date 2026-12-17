//! Whole records on disk, so memory holds only previews (record 124). Each read writes rotating
//! segment files under a directory of its process; the oldest segment goes when the read passes
//! its limit, and writing stops while the disk is nearly full.

use std::collections::VecDeque;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, Weak};

const MIB: u64 = 1024 * 1024;
/// One segment file; the spill rotates to a new one past this.
pub const SPILL_SEGMENT_BYTES: u64 = 64 * MIB;
/// The most one read keeps on disk; past it the oldest segment is deleted.
pub const CONSUME_SPILL_BYTES: u64 = 512 * MIB;
/// Writing stops while the disk under the spill has less free than this.
pub const SPILL_MIN_FREE_BYTES: u64 = 1024 * MIB;
/// The directory under the system temp dir that holds every process's spill directories.
const SPILL_ROOT: &str = "preman-kafka-spill";
const PROCESS_PREFIX: &str = "pid-";
const READ_PREFIX: &str = "read-";
const SEGMENT_EXTENSION: &str = "seg";
/// How often the free-disk check runs, in bytes written: often enough to stop before the floor
/// is crossed by much, rarely enough to cost nothing.
const FREE_CHECK_BYTES: u64 = 8 * MIB;
const LENGTH_BYTES: usize = 4;
const ABSENT: u32 = u32::MAX;

static NEXT_READ: AtomicU64 = AtomicU64::new(1);
/// The process directories in use, so two runs in one process share one and neither deletes it
/// under the other. Each keeps its path beside it, so finding one never upgrades another: an Arc
/// upgraded under this lock can become the last handle when its run ends on another thread, and
/// dropping it here would run its guard, which takes this lock again and deadlocks.
static PROCESS_DIRS: Mutex<Vec<ProcessDir>> = Mutex::new(Vec::new());

#[derive(Debug)]
struct ProcessDir {
    path: PathBuf,
    guard: Weak<DirGuard>,
}

/// A record as Kafka gave it: what the spill keeps.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RawRecord {
    pub key: Option<Vec<u8>>,
    pub value: Option<Vec<u8>>,
    pub headers: Vec<(String, Vec<u8>)>,
}

/// Where one record is on disk.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SpillRef {
    segment: u64,
    offset: u64,
    length: u64,
}

impl SpillRef {
    /// What reading the record back costs: its bytes on disk, known before it is read.
    pub fn bytes(&self) -> u64 {
        self.length
    }
}

/// How free space is measured; a test swaps in its own.
pub type FreeSpace = fn(&Path) -> Option<u64>;

#[derive(Debug, Clone, Copy)]
pub struct SpillLimits {
    pub segment_bytes: u64,
    pub read_bytes: u64,
    pub min_free_bytes: u64,
    pub free_space: FreeSpace,
}

impl Default for SpillLimits {
    fn default() -> Self {
        Self {
            segment_bytes: SPILL_SEGMENT_BYTES,
            read_bytes: CONSUME_SPILL_BYTES,
            min_free_bytes: SPILL_MIN_FREE_BYTES,
            free_space: disk_free_space,
        }
    }
}

/// Deletes the process directory once nothing in the process holds it.
#[derive(Debug)]
struct DirGuard {
    path: PathBuf,
}

impl Drop for DirGuard {
    fn drop(&mut self) {
        // Under the lock, and only when no newer guard holds the path: between this guard's last
        // handle going and this running, a read starting on another thread may have made a new
        // guard for the same directory and opened its read in it.
        let dirs = process_dirs();
        let taken = dirs
            .iter()
            .any(|dir| dir.path == self.path && dir.guard.strong_count() > 0);
        if !taken {
            let _ = fs::remove_dir_all(&self.path);
        }
    }
}

fn process_dirs() -> std::sync::MutexGuard<'static, Vec<ProcessDir>> {
    PROCESS_DIRS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// This process's spill directory under `base`. Every handle in a process shares one directory,
/// deleted when the last handle and the last read in it go, so whatever a process spilled goes
/// when it ends; [`sweep`] removes what a crashed process left.
#[derive(Debug, Clone)]
pub struct SpillDir {
    guard: Arc<DirGuard>,
}

impl SpillDir {
    /// `<base>/preman-kafka-spill/pid-<pid>`; created on the first read. A directory of this pid
    /// that no handle holds was left by an earlier process the system gave the same pid, and is
    /// cleared.
    pub fn for_process(base: &Path) -> Self {
        Self::for_process_in(&mut process_dirs(), base)
    }

    fn for_process_in(dirs: &mut Vec<ProcessDir>, base: &Path) -> Self {
        let path = base
            .join(SPILL_ROOT)
            .join(format!("{PROCESS_PREFIX}{}", std::process::id()));
        dirs.retain(|dir| dir.guard.strong_count() > 0);
        // Only this path's guard is upgraded, and it is returned, never dropped under the lock.
        if let Some(guard) = dirs
            .iter()
            .filter(|dir| dir.path == path)
            .find_map(|dir| dir.guard.upgrade())
        {
            return Self { guard };
        }
        let _ = fs::remove_dir_all(&path);
        let guard = Arc::new(DirGuard { path: path.clone() });
        dirs.push(ProcessDir {
            path,
            guard: Arc::downgrade(&guard),
        });
        Self { guard }
    }

    pub fn path(&self) -> &Path {
        &self.guard.path
    }

    /// A spill for one read, in its own directory under this one.
    pub fn open(&self, limits: SpillLimits) -> io::Result<Spill> {
        let read = NEXT_READ.fetch_add(1, Ordering::Relaxed);
        let path = self.guard.path.join(format!("{READ_PREFIX}{read}"));
        fs::create_dir_all(&path)?;
        Ok(Spill {
            _dir: Arc::clone(&self.guard),
            path,
            limits,
            segments: VecDeque::new(),
            next_segment: 0,
            total: 0,
            since_free_check: FREE_CHECK_BYTES,
            stopped: None,
            removed_bytes: 0,
            oversized: 0,
        })
    }
}

/// Deletes the spill directories under `base` whose process is no longer running; returns how
/// many it removed. Run when an engine starts.
pub fn sweep(base: &Path) -> usize {
    let Ok(entries) = fs::read_dir(base.join(SPILL_ROOT)) else {
        return 0;
    };
    let own = std::process::id();
    let mut system = sysinfo::System::new();
    let mut removed = 0;
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(pid) = name
            .to_str()
            .and_then(|name| name.strip_prefix(PROCESS_PREFIX))
            .and_then(|pid| pid.parse::<u32>().ok())
        else {
            continue;
        };
        if pid == own {
            continue;
        }
        let process = sysinfo::Pid::from_u32(pid);
        system.refresh_processes(sysinfo::ProcessesToUpdate::Some(&[process]), true);
        if system.process(process).is_none() && fs::remove_dir_all(entry.path()).is_ok() {
            removed += 1;
        }
    }
    removed
}

struct Segment {
    index: u64,
    file: File,
    bytes: u64,
}

/// Why the spill stopped writing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SpillStopped {
    DiskNearlyFull { free: u64 },
    Failed(String),
}

impl SpillStopped {
    pub fn message(&self) -> String {
        match self {
            Self::DiskNearlyFull { free } => format!(
                "stopped writing whole records to disk: {} MiB free, under the {} MiB floor; \
                 records past this point keep their preview only",
                free / MIB,
                SPILL_MIN_FREE_BYTES / MIB
            ),
            Self::Failed(cause) => format!(
                "stopped writing whole records to disk ({cause}); records past this point keep \
                 their preview only"
            ),
        }
    }
}

/// One read's records on disk.
pub struct Spill {
    /// Keeps the process directory while this read is in it; dropped after the read's own
    /// directory is.
    _dir: Arc<DirGuard>,
    path: PathBuf,
    limits: SpillLimits,
    segments: VecDeque<Segment>,
    next_segment: u64,
    total: u64,
    since_free_check: u64,
    stopped: Option<SpillStopped>,
    removed_bytes: u64,
    /// Records not written because one alone passes the read's limit.
    oversized: u64,
}

impl std::fmt::Debug for Spill {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Spill")
            .field("path", &self.path)
            .field("total", &self.total)
            .field("stopped", &self.stopped)
            .finish_non_exhaustive()
    }
}

impl Spill {
    /// Writes `record`; `None` once the spill has stopped, or when the record alone is bigger
    /// than the read may keep on disk.
    pub fn write(&mut self, record: &RawRecord) -> Option<SpillRef> {
        if self.stopped.is_some() {
            return None;
        }
        let encoded = encode(record);
        let length = encoded.len() as u64;
        // Trimming keeps the newest segment, so a record past the limit would stay on disk
        // whole and the read would hold more than its limit.
        if length > self.limits.read_bytes {
            self.oversized += 1;
            return None;
        }
        if self.since_free_check >= FREE_CHECK_BYTES {
            self.since_free_check = 0;
            if let Some(free) = (self.limits.free_space)(&self.path)
                && free < self.limits.min_free_bytes
            {
                self.stopped = Some(SpillStopped::DiskNearlyFull { free });
                return None;
            }
        }
        match self.append(&encoded) {
            Ok(at) => {
                self.since_free_check += length;
                self.trim();
                Some(at)
            }
            Err(error) => {
                self.stopped = Some(SpillStopped::Failed(error.to_string()));
                None
            }
        }
    }

    fn append(&mut self, encoded: &[u8]) -> io::Result<SpillRef> {
        let rotate = self
            .segments
            .back()
            .is_none_or(|segment| segment.bytes >= self.limits.segment_bytes);
        if rotate {
            let index = self.next_segment;
            self.next_segment += 1;
            let file = OpenOptions::new()
                .create_new(true)
                .read(true)
                .append(true)
                .open(self.segment_path(index))?;
            self.segments.push_back(Segment {
                index,
                file,
                bytes: 0,
            });
        }
        let segment = self
            .segments
            .back_mut()
            .ok_or_else(|| io::Error::other("no segment"))?;
        segment.file.write_all(encoded)?;
        let at = SpillRef {
            segment: segment.index,
            offset: segment.bytes,
            length: encoded.len() as u64,
        };
        segment.bytes += at.length;
        self.total += at.length;
        Ok(at)
    }

    /// Deletes the oldest segments while the read is over its limit; the newest stays.
    fn trim(&mut self) {
        while self.total > self.limits.read_bytes && self.segments.len() > 1 {
            if let Some(old) = self.segments.pop_front() {
                self.total -= old.bytes;
                self.removed_bytes += old.bytes;
                drop(old.file);
                let _ = fs::remove_file(self.segment_path(old.index));
            }
        }
    }

    /// The record at `at`; `None` when its segment was deleted to stay under the limit.
    pub fn read(&self, at: SpillRef) -> io::Result<Option<RawRecord>> {
        if !self
            .segments
            .iter()
            .any(|segment| segment.index == at.segment)
        {
            return Ok(None);
        }
        let mut file = File::open(self.segment_path(at.segment))?;
        file.seek(SeekFrom::Start(at.offset))?;
        let mut bytes = vec![0; usize::try_from(at.length).unwrap_or(usize::MAX)];
        file.read_exact(&mut bytes)?;
        decode(&bytes).map(Some)
    }

    /// Bytes on disk now.
    pub fn bytes(&self) -> u64 {
        self.total
    }

    /// Bytes deleted with old segments.
    pub fn removed_bytes(&self) -> u64 {
        self.removed_bytes
    }

    pub fn stopped(&self) -> Option<&SpillStopped> {
        self.stopped.as_ref()
    }

    /// Records left out because each alone is bigger than the read may keep on disk.
    pub fn oversized(&self) -> u64 {
        self.oversized
    }

    /// The warning for [`Self::oversized`] records, once a read.
    pub fn oversized_message(&self) -> Option<String> {
        (self.oversized > 0).then(|| {
            format!(
                "{} record{} bigger than the {} MiB a read keeps on disk; {} keep{} the preview only",
                self.oversized,
                if self.oversized == 1 { " was" } else { "s were" },
                self.limits.read_bytes / MIB,
                if self.oversized == 1 { "it" } else { "they" },
                if self.oversized == 1 { "s" } else { "" },
            )
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    fn segment_path(&self, index: u64) -> PathBuf {
        self.path.join(format!("{index:06}.{SEGMENT_EXTENSION}"))
    }
}

impl Drop for Spill {
    fn drop(&mut self) {
        self.segments.clear();
        let _ = fs::remove_dir_all(&self.path);
    }
}

/// Free bytes on the disk that holds `path`: the mounted disk with the longest matching mount
/// point.
pub fn disk_free_space(path: &Path) -> Option<u64> {
    let disks = sysinfo::Disks::new_with_refreshed_list();
    disks
        .list()
        .iter()
        .filter(|disk| path.starts_with(disk.mount_point()))
        .max_by_key(|disk| disk.mount_point().as_os_str().len())
        .map(sysinfo::Disk::available_space)
}

fn put(out: &mut Vec<u8>, bytes: Option<&[u8]>) {
    match bytes {
        Some(bytes) => {
            let length = u32::try_from(bytes.len()).unwrap_or(ABSENT - 1);
            out.extend_from_slice(&length.to_be_bytes());
            out.extend_from_slice(&bytes[..length as usize]);
        }
        None => out.extend_from_slice(&ABSENT.to_be_bytes()),
    }
}

fn encode(record: &RawRecord) -> Vec<u8> {
    let mut out = Vec::new();
    put(&mut out, record.key.as_deref());
    put(&mut out, record.value.as_deref());
    let count = u32::try_from(record.headers.len()).unwrap_or(u32::MAX);
    out.extend_from_slice(&count.to_be_bytes());
    for (name, value) in record.headers.iter().take(count as usize) {
        put(&mut out, Some(name.as_bytes()));
        put(&mut out, Some(value));
    }
    out
}

struct Cursor<'a> {
    bytes: &'a [u8],
}

impl Cursor<'_> {
    fn length(&mut self) -> io::Result<u32> {
        if self.bytes.len() < LENGTH_BYTES {
            return Err(io::Error::from(io::ErrorKind::UnexpectedEof));
        }
        let (head, rest) = self.bytes.split_at(LENGTH_BYTES);
        self.bytes = rest;
        Ok(u32::from_be_bytes([head[0], head[1], head[2], head[3]]))
    }

    fn part(&mut self) -> io::Result<Option<Vec<u8>>> {
        let length = self.length()?;
        if length == ABSENT {
            return Ok(None);
        }
        let length = length as usize;
        if self.bytes.len() < length {
            return Err(io::Error::from(io::ErrorKind::UnexpectedEof));
        }
        let (head, rest) = self.bytes.split_at(length);
        self.bytes = rest;
        Ok(Some(head.to_vec()))
    }
}

fn decode(bytes: &[u8]) -> io::Result<RawRecord> {
    let mut cursor = Cursor { bytes };
    let key = cursor.part()?;
    let value = cursor.part()?;
    let count = cursor.length()?;
    let mut headers = Vec::new();
    for _ in 0..count {
        let name = cursor.part()?.unwrap_or_default();
        let value = cursor.part()?.unwrap_or_default();
        headers.push((String::from_utf8_lossy(&name).into_owned(), value));
    }
    Ok(RawRecord {
        key,
        value,
        headers,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plenty(_: &Path) -> Option<u64> {
        Some(u64::MAX)
    }

    fn nearly_full(_: &Path) -> Option<u64> {
        Some(SPILL_MIN_FREE_BYTES - 1)
    }

    fn record(value: usize) -> RawRecord {
        RawRecord {
            key: Some(b"k".to_vec()),
            value: Some(vec![b'v'; value]),
            headers: vec![("trace".to_owned(), b"t-1".to_vec())],
        }
    }

    fn limits(segment_bytes: u64, read_bytes: u64, free_space: FreeSpace) -> SpillLimits {
        SpillLimits {
            segment_bytes,
            read_bytes,
            min_free_bytes: SPILL_MIN_FREE_BYTES,
            free_space,
        }
    }

    #[test]
    fn given_a_record_when_spilled_then_it_reads_back_whole() {
        let base = tempfile::tempdir().unwrap();
        let dir = SpillDir::for_process(base.path());
        let mut spill = dir.open(SpillLimits::default()).unwrap();
        let absent = RawRecord::default();
        let at = spill.write(&record(5_000)).unwrap();
        let tombstone = spill.write(&absent).unwrap();
        assert_eq!(spill.read(at).unwrap(), Some(record(5_000)));
        assert_eq!(spill.read(tombstone).unwrap(), Some(absent));
    }

    #[test]
    fn given_a_read_past_its_spill_limit_when_written_then_the_oldest_segments_go() {
        let base = tempfile::tempdir().unwrap();
        let dir = SpillDir::for_process(base.path());
        let mut spill = dir.open(limits(10_000, 30_000, plenty)).unwrap();
        let refs: Vec<SpillRef> = (0..100)
            .map(|_| spill.write(&record(1_000)).unwrap())
            .collect();
        assert!(spill.bytes() <= 30_000 + 10_000);
        assert!(spill.removed_bytes() > 0);
        assert_eq!(spill.read(refs[0]).unwrap(), None);
        assert_eq!(spill.read(refs[99]).unwrap(), Some(record(1_000)));
        let files = fs::read_dir(spill.path()).unwrap().count();
        assert!(files <= 4, "{files} segment files left");
    }

    #[test]
    fn given_a_nearly_full_disk_when_written_then_the_spill_stops_and_says_why() {
        let base = tempfile::tempdir().unwrap();
        let dir = SpillDir::for_process(base.path());
        let mut spill = dir
            .open(limits(
                SPILL_SEGMENT_BYTES,
                CONSUME_SPILL_BYTES,
                nearly_full,
            ))
            .unwrap();
        assert_eq!(spill.write(&record(10)), None);
        assert!(matches!(
            spill.stopped(),
            Some(SpillStopped::DiskNearlyFull { .. })
        ));
        assert_eq!(spill.bytes(), 0);
    }

    #[test]
    fn given_a_process_spill_dir_when_dropped_then_it_is_deleted() {
        let base = tempfile::tempdir().unwrap();
        let dir = SpillDir::for_process(base.path());
        let mut spill = dir.open(SpillLimits::default()).unwrap();
        spill.write(&record(10)).unwrap();
        let path = dir.path().to_path_buf();
        assert!(path.exists());
        drop(spill);
        drop(dir);
        assert!(!path.exists());
    }

    #[test]
    fn given_two_runs_in_one_process_when_one_ends_then_the_others_read_keeps_its_records() {
        let base = tempfile::tempdir().unwrap();
        let first = SpillDir::for_process(base.path());
        let second = SpillDir::for_process(base.path());
        let mut spill = second.open(SpillLimits::default()).unwrap();
        let at = spill.write(&record(10)).unwrap();
        drop(first);
        drop(second);
        assert_eq!(spill.read(at).unwrap(), Some(record(10)));
        assert!(spill.write(&record(10)).is_some());
        let path = base.path().join(SPILL_ROOT);
        drop(spill);
        assert_eq!(fs::read_dir(path).unwrap().count(), 0);
    }

    #[test]
    fn given_a_record_bigger_than_the_read_limit_when_written_then_it_is_left_out_and_counted() {
        let base = tempfile::tempdir().unwrap();
        let dir = SpillDir::for_process(base.path());
        let mut spill = dir.open(limits(10_000, 30_000, plenty)).unwrap();
        let small = spill.write(&record(1_000)).unwrap();
        assert_eq!(spill.write(&record(40_000)), None);
        assert_eq!(spill.write(&record(50_000)), None);
        assert!(spill.bytes() <= 30_000);
        assert_eq!(spill.oversized(), 2);
        assert_eq!(spill.stopped(), None);
        assert_eq!(spill.read(small).unwrap(), Some(record(1_000)));
        assert!(spill.write(&record(1_000)).is_some());
        let message = spill.oversized_message().unwrap();
        assert!(message.starts_with("2 records were bigger"), "{message}");
    }

    #[test]
    fn given_a_spilled_record_when_referenced_then_its_size_is_known_before_reading() {
        let base = tempfile::tempdir().unwrap();
        let dir = SpillDir::for_process(base.path());
        let mut spill = dir.open(SpillLimits::default()).unwrap();
        let at = spill.write(&record(5_000)).unwrap();
        assert_eq!(at.bytes(), encode(&record(5_000)).len() as u64);
    }

    #[test]
    fn given_a_read_starting_while_the_last_guard_is_dropped_when_both_finish_then_the_new_read_keeps_its_directory()
     {
        let base = tempfile::tempdir().unwrap();
        let old = SpillDir::for_process(base.path());
        let watched = Arc::downgrade(&old.guard);
        // Hold the lock as a starting read does, while another thread drops the last handle of
        // the old guard: its delete waits, and must then leave the new guard's directory alone.
        let mut dirs = process_dirs();
        let dropping = std::thread::spawn(move || drop(old));
        while watched.strong_count() > 0 {
            std::thread::yield_now();
        }
        let new = SpillDir::for_process_in(&mut dirs, base.path());
        let mut spill = new.open(SpillLimits::default()).unwrap();
        drop(dirs);
        dropping.join().unwrap();
        assert!(spill.path().exists());
        let at = spill.write(&record(10)).unwrap();
        assert_eq!(spill.read(at).unwrap(), Some(record(10)));
    }

    const RACE_TEST: &str = "spill::tests::race_runs_starting_and_ending_on_their_own_dirs";
    const RACE_THREADS: usize = 8;
    const RACE_ROUNDS: usize = 20_000;
    const RACE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(60);
    const RACE_POLL: std::time::Duration = std::time::Duration::from_millis(20);

    /// Runs alone in a child process: a deadlock here leaves the process lock held, so in this
    /// process it would hang every other test that takes it.
    #[test]
    #[ignore = "run in a child process by the deadlock test"]
    fn race_runs_starting_and_ending_on_their_own_dirs() {
        let bases: Vec<_> = (0..RACE_THREADS)
            .map(|_| tempfile::tempdir().unwrap())
            .collect();
        std::thread::scope(|scope| {
            for base in &bases {
                scope.spawn(|| {
                    for _ in 0..RACE_ROUNDS {
                        drop(SpillDir::for_process(base.path()));
                    }
                });
            }
        });
    }

    #[test]
    fn given_runs_ending_while_others_start_when_raced_then_none_deadlocks() {
        let mut child = std::process::Command::new(std::env::current_exe().unwrap())
            .args([RACE_TEST, "--exact", "--ignored", "--test-threads=1"])
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .unwrap();
        let deadline = std::time::Instant::now() + RACE_TIMEOUT;
        let status = loop {
            if let Some(status) = child.try_wait().unwrap() {
                break status;
            }
            if std::time::Instant::now() > deadline {
                let _ = child.kill();
                let _ = child.wait();
                panic!(
                    "runs starting and ending spill dirs deadlocked: no end in {RACE_TIMEOUT:?}"
                );
            }
            std::thread::sleep(RACE_POLL);
        };
        assert!(status.success(), "the race exited with {status}");
    }

    #[test]
    fn given_a_dir_an_earlier_process_with_this_pid_left_when_opened_then_it_is_cleared() {
        let base = tempfile::tempdir().unwrap();
        let stale = base
            .path()
            .join(SPILL_ROOT)
            .join(format!("{PROCESS_PREFIX}{}", std::process::id()))
            .join(format!("{READ_PREFIX}1"));
        fs::create_dir_all(&stale).unwrap();
        fs::write(stale.join("000000.seg"), b"old").unwrap();
        let dir = SpillDir::for_process(base.path());
        assert!(!stale.exists());
        let mut spill = dir.open(SpillLimits::default()).unwrap();
        assert!(spill.write(&record(10)).is_some());
    }

    #[test]
    fn given_a_dead_process_dir_when_swept_then_only_it_is_removed() {
        let base = tempfile::tempdir().unwrap();
        let root = base.path().join(SPILL_ROOT);
        let dead = root.join(format!("{PROCESS_PREFIX}{}", u32::MAX - 7));
        fs::create_dir_all(&dead).unwrap();
        let own = SpillDir::for_process(base.path());
        let spill = own.open(SpillLimits::default()).unwrap();
        assert_eq!(sweep(base.path()), 1);
        assert!(!dead.exists());
        assert!(spill.path().exists());
    }
}
