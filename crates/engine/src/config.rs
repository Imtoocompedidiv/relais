#[derive(Clone, Debug)]
pub struct Destination {
    pub name: String,
    pub secret: Vec<u8>,
}

/// Durations are in milliseconds.
#[derive(Clone, Debug)]
pub struct Config {
    pub destinations: Vec<Destination>,
    /// A segment that reaches this size is closed and another one opened. Its own
    /// records take some 80 bytes: if they were most of it, cleaning would write
    /// more than it frees and never end.
    pub segment_bytes: u32,
    /// Events are refused beyond this size of the whole log.
    pub log_bytes: u64,
    /// Bodies kept in memory. The others are read back from the log.
    pub memory_bytes: usize,
    /// Largest body accepted.
    pub body_bytes: usize,
    /// How long a destination has to answer.
    pub timeout: u64,
    pub first_delay: u64,
    pub longest_delay: u64,
    /// An event refused this many times goes to the dead letters.
    pub refusals: u16,
    /// So does an event older than this whose delivery still fails.
    pub patience: u64,
    /// Outcomes of deliveries are synced after this delay at the latest.
    pub lazy_sync: u64,
    /// How long the key of a delivered event is remembered, at least.
    pub retention: u64,
    #[cfg(feature = "sabotage")]
    pub sabotage: Option<Sabotage>,
}

impl Default for Config {
    fn default() -> Self {
        const HOUR: u64 = 3_600_000;
        Self {
            destinations: Vec::new(),
            segment_bytes: 8 << 20,
            log_bytes: 4 << 30,
            memory_bytes: 64 << 20,
            body_bytes: 256 << 10,
            timeout: 20_000,
            first_delay: 5_000,
            longest_delay: 6 * HOUR,
            refusals: 12,
            patience: 72 * HOUR,
            lazy_sync: 1_000,
            retention: 24 * HOUR,
            #[cfg(feature = "sabotage")]
            sabotage: None,
        }
    }
}

impl Config {
    #[cfg(feature = "sabotage")]
    pub(crate) fn broken(&self, sabotage: Sabotage) -> bool {
        self.sabotage == Some(sabotage)
    }

    #[cfg(not(feature = "sabotage"))]
    pub(crate) const fn broken(&self, _: Sabotage) -> bool {
        false
    }
}

/// Mistakes that can be made on purpose, each one seen in real programs or
/// close to one that was. The simulator must catch them all.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sabotage {
    /// Data is written and never synced.
    MissingSync,
    /// The producer is answered once the data is written, before it is synced.
    AckBeforeSync,
    /// A new segment is synced but the directory that names it is not.
    MissingNamesSync,
    /// A segment is closed without syncing its last records.
    MissingSyncAtRotation,
    /// A failed fsync is tried again and believed when it succeeds.
    RetriedSync,
    /// Recovery trusts what it reads without writing and syncing it again.
    TrustedCache,
    /// Checksums are not compared.
    UncheckedChecksum,
    /// Recovery leaves the unfinished end of the log and writes after it.
    UncutTail,
    /// Damage in the middle of the log is cut like an unfinished end.
    TruncatedDamage,
    /// An unfinished end is taken for damage, and the service refuses to start.
    RefusedTail,
    /// An event is sent before it is durable.
    EarlySend,
    /// An event is marked delivered when it is sent.
    EarlyMark,
    /// An answer that comes after the time limit is credited to the current event.
    LateAnswer,
    /// A repeated request is answered at once, though the first one is not synced.
    EagerDuplicate,
    /// Recovery does not rebuild the table of idempotency keys.
    ForgottenKeys,
    /// Cleaning removes a segment before the copies of its events are durable.
    EarlyRemoval,
    /// Cleaning drops the dead letters.
    ForgottenDead,
    /// Recovery counts events again instead of reading the number to give next.
    ForgottenCounter,
    /// The next event leaves before the death of the previous one is durable.
    EarlyBurial,
}

impl Sabotage {
    pub const ALL: [Self; 19] = [
        Self::MissingSync,
        Self::AckBeforeSync,
        Self::MissingNamesSync,
        Self::MissingSyncAtRotation,
        Self::RetriedSync,
        Self::TrustedCache,
        Self::UncheckedChecksum,
        Self::UncutTail,
        Self::TruncatedDamage,
        Self::RefusedTail,
        Self::EarlySend,
        Self::EarlyMark,
        Self::LateAnswer,
        Self::EagerDuplicate,
        Self::ForgottenKeys,
        Self::EarlyRemoval,
        Self::ForgottenDead,
        Self::ForgottenCounter,
        Self::EarlyBurial,
    ];
}
