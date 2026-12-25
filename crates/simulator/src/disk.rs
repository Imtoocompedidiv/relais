//! A disk that keeps only what it promised to keep.
//!
//! Every write goes to a cache first. The platter is certain to receive it only
//! when an fsync succeeds. If the power goes before that, each sector written
//! since is kept or lost on its own, in any combination, and so are the length
//! of a file, its creation and its removal. This is harsher than any one file
//! system, because it allows what each of them allows.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use engine::{DiskOp, Random, Reading};

#[derive(Clone, Default)]
pub struct File {
    /// What programs read.
    pub cache: Vec<u8>,
    /// What a power cut leaves.
    pub platter: Vec<u8>,
    /// Sectors written since the last fsync, and whether the length changed.
    pub dirty: BTreeSet<usize>,
    pub resized: bool,
    /// Whether programs see the file, and whether a power cut leaves its name.
    pub visible: bool,
    pub named: bool,
    /// Length covered by the last successful fsync.
    synced: usize,
    /// Lengths already synced, segment by segment, when this one was last
    /// lengthened and synced. What was written then can vouch for them.
    vouches: BTreeMap<u32, usize>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Naming {
    Create(u32),
    Remove(u32),
}

/// What the disk had time to do when the power went.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Fate {
    /// Orders carried out although nobody heard of their end.
    pub done: u8,
    /// One bit for each dirty sector, in order, then one for each resized file:
    /// whether it reached the platter.
    pub kept: u64,
    /// One bit for each pending creation or removal.
    pub names: u8,
    /// Sectors inside a file that were never written hold zeros, or whatever
    /// the disk had there before.
    pub stale: bool,
}

/// What the last power cut had to decide, in the order of the bits of [`Fate`].
#[derive(Clone, Default)]
pub struct Stakes {
    /// Dirty sectors: their file, their rank in it, and where their content ends.
    pub sectors: Vec<(u32, usize, usize)>,
    /// Files whose length had changed.
    pub lengths: Vec<u32>,
    pub names: Vec<Naming>,
}

#[derive(Clone)]
pub struct Disk {
    pub sector: usize,
    pub files: BTreeMap<u32, File>,
    pub queue: VecDeque<DiskOp>,
    pub namings: Vec<Naming>,
    pub stakes: Stakes,
}

fn bit(mask: u64, rank: usize) -> bool {
    mask >> (rank % 64) & 1 == 1
}

impl Disk {
    pub fn new(sector: usize) -> Self {
        Self {
            sector,
            files: BTreeMap::new(),
            queue: VecDeque::new(),
            namings: Vec::new(),
            stakes: Stakes::default(),
        }
    }

    /// Carries out the oldest order.
    pub fn work(&mut self) -> Option<(DiskOp, Result<Reading, String>)> {
        let order = self.queue.pop_front()?;
        let result = self.execute(&order);
        Some((order, result))
    }

    /// Fails the oldest order, and drops the ones that follow it. A failed write
    /// may have done part of its work. A failed fsync may have saved some
    /// sectors, and forgets that the others were not saved: Linux behaves so.
    pub fn fail(&mut self, kept: u64) -> Option<DiskOp> {
        let order = self.queue.pop_front()?;
        self.queue.clear();
        match &order {
            DiskOp::Write { segment, offset, bytes } => {
                let part = &bytes[..(kept % (bytes.len() as u64 + 1)) as usize];
                self.write(*segment, *offset as usize, part);
            }
            DiskOp::Sync { segment } => {
                let sector = self.sector;
                if let Some(file) = self.files.get_mut(segment) {
                    for (rank, dirty) in std::mem::take(&mut file.dirty).into_iter().enumerate() {
                        if bit(kept, rank) {
                            file.save(dirty, sector, &[]);
                        }
                    }
                }
            }
            _ => {}
        }
        Some(order)
    }

    /// The process dies; the system and its cache live on.
    pub fn abandon(&mut self, done: u8) {
        for _ in 0..done {
            self.work();
        }
        self.queue.clear();
    }

    /// Number of sectors, then of lengths, whose fate a power cut decides.
    pub fn exposed(&self) -> usize {
        self.files.values().map(|file| file.dirty.len() + file.resized as usize).sum()
    }

    /// The power goes. Only the platter remains.
    pub fn cut(&mut self, fate: Fate) {
        self.abandon(fate.done);
        let sector = self.sector;
        let mut stakes = Stakes { names: std::mem::take(&mut self.namings), ..Stakes::default() };
        let mut previous = Vec::new();
        for (&segment, file) in &mut self.files {
            let before = file.platter.clone();
            let filler: &[u8] = if fate.stale { &previous } else { &[] };
            for dirty in std::mem::take(&mut file.dirty) {
                if bit(fate.kept, stakes.sectors.len()) {
                    file.save(dirty, sector, filler);
                }
                stakes.sectors.push((segment, dirty, file.cache.len().min((dirty + 1) * sector)));
            }
            previous = before;
        }
        for (&segment, file) in &mut self.files {
            if std::mem::take(&mut file.resized) {
                if bit(fate.kept, stakes.sectors.len() + stakes.lengths.len()) {
                    file.platter.resize(file.cache.len(), 0);
                }
                stakes.lengths.push(segment);
            }
        }
        for (rank, &naming) in stakes.names.iter().enumerate() {
            if bit(fate.names as u64, rank) {
                self.name(naming);
            }
        }
        self.stakes = stakes;
        self.files.retain(|_, file| file.named);
        for file in self.files.values_mut() {
            file.cache.clone_from(&file.platter);
            file.visible = true;
        }
    }

    fn name(&mut self, naming: Naming) {
        let (Naming::Create(segment) | Naming::Remove(segment)) = naming;
        if let Some(file) = self.files.get_mut(&segment) {
            file.named = matches!(naming, Naming::Create(_));
        }
    }

    /// Length of a segment whose loss leaves no excuse for not noticing: it was
    /// synced, then something else was written and synced, which is still there.
    fn vouched_in(&self, segment: u32) -> usize {
        let witnesses = self.files.values().filter_map(|file| file.vouches.get(&segment));
        witnesses.copied().max().unwrap_or(0).min(self.files[&segment].synced)
    }

    pub fn vouched(&self) -> usize {
        self.files.keys().map(|&segment| self.vouched_in(segment)).sum()
    }

    /// Flips one bit of what had been durable for some time.
    pub fn rot(&mut self, at: usize, flip: u8) {
        let mut at = at;
        for segment in self.files.keys().copied().collect::<Vec<_>>() {
            let vouched = self.vouched_in(segment);
            if at < vouched {
                let file = self.files.get_mut(&segment).expect("listed above");
                file.platter[at] ^= 1 << (flip % 8);
                file.cache[at] = file.platter[at];
                return;
            }
            at -= vouched;
        }
    }

    fn execute(&mut self, order: &DiskOp) -> Result<Reading, String> {
        match order {
            DiskOp::List => {
                let visible = self.files.iter().filter(|(_, file)| file.visible);
                Ok(Reading::Segments(visible.map(|(&name, file)| (name, file.cache.len() as u32)).collect()))
            }
            DiskOp::Read { segment, offset, length } => {
                let file = self.visible(*segment)?;
                let (from, to) = (*offset as usize, *offset as usize + *length as usize);
                file.cache
                    .get(from..to)
                    .map(|bytes| Reading::Bytes(bytes.to_vec()))
                    .ok_or("short read".into())
            }
            DiskOp::Create { segment } => {
                if self.visible(*segment).is_ok() {
                    return Err("file exists".into());
                }
                self.files.insert(*segment, File { visible: true, ..File::default() });
                self.namings.push(Naming::Create(*segment));
                Ok(Reading::Done)
            }
            DiskOp::Write { segment, offset, bytes } => {
                self.visible(*segment)?;
                self.write(*segment, *offset as usize, bytes);
                Ok(Reading::Done)
            }
            DiskOp::Truncate { segment, length } => {
                let sector = self.sector;
                let file = self.visible(*segment)?;
                file.cache.truncate(*length as usize);
                file.resized = true;
                file.synced = file.synced.min(*length as usize);
                file.dirty.retain(|dirty| dirty * sector < *length as usize);
                Ok(Reading::Done)
            }
            DiskOp::Sync { segment } => {
                self.sync(*segment)?;
                Ok(Reading::Done)
            }
            DiskOp::SyncNames => {
                for naming in std::mem::take(&mut self.namings) {
                    self.name(naming);
                }
                self.files.retain(|_, file| file.visible || file.named);
                Ok(Reading::Done)
            }
            DiskOp::Remove { segment } => {
                self.visible(*segment)?.visible = false;
                self.namings.push(Naming::Remove(*segment));
                Ok(Reading::Done)
            }
        }
    }

    fn visible(&mut self, segment: u32) -> Result<&mut File, String> {
        self.files.get_mut(&segment).filter(|file| file.visible).ok_or("no such file".into())
    }

    fn write(&mut self, segment: u32, offset: usize, bytes: &[u8]) {
        let sector = self.sector;
        let Some(file) = self.files.get_mut(&segment).filter(|_| !bytes.is_empty()) else { return };
        let end = offset + bytes.len();
        if end > file.cache.len() {
            file.cache.resize(end, 0);
            file.resized = true;
        }
        file.cache[offset..end].copy_from_slice(bytes);
        file.dirty.extend(offset / sector..=(end - 1) / sector);
    }

    fn sync(&mut self, segment: u32) -> Result<(), String> {
        let sector = self.sector;
        let synced = self.files.iter().map(|(&segment, file)| (segment, file.synced)).collect();
        let file = self.visible(segment)?;
        if file.cache.len() > file.synced {
            file.vouches = synced;
        }
        for dirty in std::mem::take(&mut file.dirty) {
            file.save(dirty, sector, &[]);
        }
        if std::mem::take(&mut file.resized) {
            file.platter.resize(file.cache.len(), 0);
        }
        file.synced = file.cache.len();
        Ok(())
    }
}

impl File {
    /// One sector goes from the cache to the platter. If it lies beyond the end
    /// of the file there, the gap shows `filler`, then zeros.
    fn save(&mut self, number: usize, sector: usize, filler: &[u8]) {
        let from = number * sector;
        let to = (from + sector).min(self.cache.len());
        if from >= to {
            return;
        }
        if self.platter.len() < to {
            let gap = self.platter.len()..from.max(self.platter.len());
            self.platter.extend(gap.map(|at| filler.get(at).copied().unwrap_or(0)));
            self.platter.resize(to, 0);
        }
        self.platter[from..to].copy_from_slice(&self.cache[from..to]);
    }
}

/// Draws what a power cut leaves, with the extremes more often than chance
/// would give them.
pub fn draw_fate(random: &mut Random, waiting: usize) -> Fate {
    let kept = match random.under(5) {
        0 => 0,
        1 => u64::MAX,
        2 => random.word() | random.word(),
        3 => random.word() & random.word(),
        _ => random.word(),
    };
    Fate {
        done: random.under(waiting as u64 + 1) as u8,
        kept,
        names: random.word() as u8,
        stale: random.once_in(3),
    }
}
