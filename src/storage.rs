//! v1 snapshot format shared with ExactFold 0.2.x.
use crate::{MAX, count, input};
use anyhow::{Result, bail, ensure};
use flate2::{Compression, Decompress, FlushDecompress, Status, write::ZlibEncoder};
use rusqlite::{Connection, OpenFlags, OptionalExtension, TransactionBehavior, params};
use sha2::{Digest, Sha256};
use std::fmt::Write as _;
use std::io::{self, Write};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt};
use std::path::PathBuf;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use std::{env, fs};

pub const MISSING: &str = "Snapshot not found in this session or expired. Re-read the source.";
pub const CORRUPT: &str = "Snapshot integrity error";
pub type Fingerprint = [u8; 16];

fn now() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs_f64()
}

pub fn digest(text: impl AsRef<[u8]>) -> String {
    let bytes = Sha256::digest(text);
    format!(
        "{:016x}",
        u64::from_be_bytes(bytes[..8].try_into().unwrap())
    )
}

/// Keep the two possible header widths in the same eviction slot.
/// Neither the source nor the display is duplicated here.
pub struct Preview {
    settings: [u8; 17],
    proofs: [Option<[u8; 32]>; 2],
}

impl Preview {
    pub fn new(budget: usize, context: usize, issues: bool) -> Self {
        let mut settings = [0; 17];
        settings[0] = u8::from(issues);
        settings[1..9].copy_from_slice(&(budget as u64).to_le_bytes());
        settings[9..].copy_from_slice(&(context as u64).to_le_bytes());
        Self {
            settings,
            proofs: [None, None],
        }
    }

    fn digest(&self, display: &str, failed: bool) -> [u8; 32] {
        Sha256::new()
            .chain_update(self.settings)
            .chain_update([u8::from(failed)])
            .chain_update(display.as_bytes())
            .finalize()
            .into()
    }

    pub fn observe(&mut self, display: &str, failed: bool) {
        self.proofs[usize::from(failed)] = Some(self.digest(display, failed));
    }

    pub fn confirm(&self, display: &str, failed: bool) -> Result<bool> {
        let Some(expected) = self.proofs[usize::from(failed)] else {
            return Ok(false);
        };
        // One stale variant must not make an ambiguous preview look
        // unambiguous. Require every retained variant to match.
        ensure!(
            self.digest(display, failed) == expected,
            "Previous preview has changed. Read the original with exactfold get ID."
        );
        Ok(true)
    }
}

pub fn unchanged(id: &str) -> String {
    format!("[unchanged · exactfold get {id}]\n")
}

pub const TTL_SECONDS: u64 = 7200;
const TTL: f64 = TTL_SECONDS as f64;
pub const MAX_SNAPSHOTS: usize = 256;

/// Never fall back from an explicitly configured or unsafe runtime directory.
/// A bare Linux container often has no login manager to create /run/user/UID.
pub fn runtime() -> Result<(PathBuf, &'static str)> {
    // SAFETY: geteuid has no preconditions or external side effects.
    let uid = unsafe { libc::geteuid() };
    if let Some(dir) = env::var_os("XDG_RUNTIME_DIR").filter(|x| !x.is_empty()) {
        let dir = PathBuf::from(dir);
        ensure!(dir.is_absolute(), "XDG_RUNTIME_DIR must be absolute");
        return Ok((dir, "xdg"));
    }
    let login = PathBuf::from(format!("/run/user/{uid}"));
    match login.symlink_metadata() {
        Ok(_) => return Ok((login, "login")),
        Err(e) if e.kind() == io::ErrorKind::NotFound => (),
        Err(e) => return Err(e.into()),
    }
    #[cfg(target_os = "linux")]
    {
        let base = PathBuf::from("/dev/shm");
        if let Ok(meta) = base.symlink_metadata()
            && meta.is_dir()
            && meta.uid() == 0
            && meta.mode() & 0o1000 != 0
        {
            let dir = base.join(format!("exactfold-{uid}"));
            if let Err(e) = fs::DirBuilder::new().mode(0o700).create(&dir)
                && e.kind() != io::ErrorKind::AlreadyExists
            {
                return Err(e.into());
            }
            return Ok((dir, "shared-memory"));
        }
    }
    bail!("Set XDG_RUNTIME_DIR to an absolute, private directory with mode 0700")
}

fn private_db() -> Result<PathBuf> {
    // SAFETY: geteuid has no preconditions or external side effects.
    let uid = unsafe { libc::geteuid() };
    let (dir, _) = runtime()?;
    let state = dir.join("exactfold-v1");
    for path in [&dir, &state] {
        if path == &state
            && let Err(e) = fs::DirBuilder::new().mode(0o700).create(path)
            && e.kind() != io::ErrorKind::AlreadyExists
        {
            return Err(e.into());
        }
        let meta = path.symlink_metadata()?;
        ensure!(
            meta.is_dir() && meta.uid() == uid && meta.mode() & 0o077 == 0,
            "Unsafe runtime directory"
        );
    }
    let file = state.join("views.sqlite");
    if let Err(e) = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW)
        .open(&file)
        && e.kind() != io::ErrorKind::AlreadyExists
    {
        return Err(e.into());
    }
    let meta = file.symlink_metadata()?;
    ensure!(
        meta.is_file() && meta.uid() == uid && meta.mode() & 0o077 == 0 && meta.nlink() == 1,
        "Unsafe snapshot database"
    );
    Ok(file)
}

pub fn open() -> Result<Connection> {
    let mut db = Connection::open_with_flags(
        private_db()?,
        OpenFlags::SQLITE_OPEN_READ_WRITE
            | OpenFlags::SQLITE_OPEN_NO_MUTEX
            | OpenFlags::SQLITE_OPEN_NOFOLLOW,
    )?;
    // A group of short-lived CLI processes can otherwise retry in lockstep,
    // with gaps much longer than the writes. Spread retries over a few ms
    // and cap actual time spent waiting for each lock.
    let mut start = None;
    let mut jitter = std::process::id();
    db.busy_handler(Some(move |retry: i32| {
        let began = if retry == 0 {
            start.insert(std::time::Instant::now())
        } else {
            start.get_or_insert_with(std::time::Instant::now)
        };
        let Some(left) = Duration::from_secs(10).checked_sub(began.elapsed()) else {
            return false;
        };
        jitter = jitter.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        let micros = (retry.clamp(1, 8) as u64) * 125 + u64::from(jitter >> 21);
        std::thread::sleep(left.min(Duration::from_micros(micros)));
        true
    }))?;
    db.execute_batch(
        "PRAGMA secure_delete=ON; PRAGMA trusted_schema=OFF; PRAGMA temp_store=MEMORY;",
    )?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    // A warm database already has the schema. Check for the objects
    // under the same writer lock used for setup so a concurrent process
    // cannot race the fallback. No version stamp or additional writes.
    let ready: bool = tx.query_row(
        "SELECT count(*) = 10 FROM sqlite_schema WHERE
            (type='table' AND name IN ('cache','token_counts','languages','track','recent','metrics','previews'))
            OR (type='trigger' AND name IN ('prune_costs','prune_language','prune_previews'))",
        [],
        |row| row.get(0),
    )?;
    if !ready {
        tx.execute_batch("
      CREATE TABLE IF NOT EXISTS cache(ns TEXT,id TEXT,ts REAL,raw BLOB,PRIMARY KEY(ns,id));
      CREATE TABLE IF NOT EXISTS token_counts(ns TEXT,id TEXT,source INTEGER,receipt INTEGER,PRIMARY KEY(ns,id));
      CREATE TRIGGER IF NOT EXISTS prune_costs AFTER DELETE ON cache
      BEGIN DELETE FROM token_counts WHERE ns=OLD.ns AND id=OLD.id; END;
      CREATE TABLE IF NOT EXISTS languages(ns TEXT,id TEXT,lang TEXT,PRIMARY KEY(ns,id));
      CREATE TRIGGER IF NOT EXISTS prune_language AFTER DELETE ON cache
      BEGIN DELETE FROM languages WHERE ns=OLD.ns AND id=OLD.id; END;
      CREATE TABLE IF NOT EXISTS previews(
        ns TEXT,id TEXT,settings BLOB,proof BLOB,failure BLOB,PRIMARY KEY(ns,id,settings));
      CREATE TRIGGER IF NOT EXISTS prune_previews AFTER DELETE ON cache
      BEGIN DELETE FROM previews WHERE ns=OLD.ns AND id=OLD.id; END;
      CREATE TABLE IF NOT EXISTS track(ns TEXT,k TEXT,id TEXT,ts REAL,PRIMARY KEY(ns,k));
      CREATE TABLE IF NOT EXISTS recent(ns TEXT,scope TEXT,ts REAL,hashes BLOB);
      CREATE TABLE IF NOT EXISTS metrics(ns TEXT,mode TEXT,calls INTEGER,src INTEGER,dst INTEGER,PRIMARY KEY(ns,mode));
    ")?;
    }
    let t = now();
    tx.execute("DELETE FROM cache WHERE ts<?", [t - TTL])?;
    tx.execute("DELETE FROM track WHERE ts<?", [t - TTL])?;
    tx.execute("DELETE FROM recent WHERE ts<?", [t - 900.])?;
    // Even an unsuccessful read must leave expired rows deleted.
    tx.commit()?;
    Ok(db)
}

/// Prepare compressed bytes without holding a SQLite write transaction.
/// The optional language is the only file hint retained. No path is stored.
pub struct Encoded {
    id: String,
    source: usize,
    raw: Vec<u8>,
    lang: Option<crate::navigation::Language>,
}

impl Encoded {
    pub fn new(
        id: &str,
        s: &str,
        source: usize,
        lang: Option<crate::navigation::Language>,
    ) -> Result<Self> {
        let mut encoder = ZlibEncoder::new(Vec::new(), Compression::fast());
        encoder.write_all(s.as_bytes())?;
        let raw = encoder.finish()?;
        Ok(Self {
            id: id.to_owned(),
            raw,
            source,
            lang,
        })
    }

    pub fn id(&self) -> &str {
        &self.id
    }
}

pub struct Store<'a> {
    pub db: &'a Connection,
    pub ns: String,
}

#[derive(Debug)]
pub struct Snapshot {
    pub id: String,
    pub age_secs: u64,
    pub remaining_secs: u64,
    pub tokens: Option<u32>,
}

impl Store<'_> {
    /// Metadata only. No path, invocation, command label or source preview.
    pub fn snapshots(&self) -> Result<Vec<Snapshot>> {
        let mut stmt = self.db.prepare(
            "SELECT c.id,c.ts,t.source FROM cache c LEFT JOIN token_counts t USING(ns,id)
             WHERE c.ns=? ORDER BY c.ts DESC,c.rowid DESC LIMIT ?",
        )?;
        let t = now();
        let rows = stmt.query_map(params![self.ns, MAX_SNAPSHOTS as i64], |r| {
            let age = (t - r.get::<_, f64>(1)?).max(0.);
            Ok(Snapshot {
                id: r.get(0)?,
                age_secs: age as u64,
                remaining_secs: (TTL - age).max(0.).ceil() as u64,
                tokens: r.get(2)?,
            })
        })?;
        let items: Vec<_> = rows.collect::<rusqlite::Result<_>>()?;
        ensure!(
            items.iter().all(|s| s.id.len() == 16
                && s.id
                    .bytes()
                    .all(|c| c.is_ascii_digit() || matches!(c, b'a'..=b'f'))),
            CORRUPT
        );
        Ok(items)
    }

    /// A later write in this transaction may have evicted an earlier ID.
    pub fn retained(&self, id: &str) -> Result<bool> {
        Ok(self
            .db
            .prepare_cached("SELECT 1 FROM cache WHERE ns=?1 AND id=?2")?
            .exists(params![self.ns, id])?)
    }

    pub fn tracked_id(&self, k: &str) -> Result<Option<String>> {
        Ok(self
            .db
            .query_row(
                "SELECT id FROM track WHERE ns=? AND k=?",
                params![self.ns, k],
                |r| r.get(0),
            )
            .optional()?)
    }
    pub fn purge(&self) -> Result<String> {
        for name in [
            "track",
            "cache",
            "token_counts",
            "languages",
            "previews",
            "metrics",
            "recent",
        ] {
            self.db
                .execute(&format!("DELETE FROM {name} WHERE ns=?"), [&self.ns])?;
        }
        Ok("Cleared this session.\n".to_owned())
    }

    fn inflate(&self, id: &str) -> Result<Option<Vec<u8>>> {
        let blob: Option<Vec<u8>> = self
            .db
            .query_row(
                "SELECT CASE WHEN length(raw)<=?3 THEN raw ELSE x'' END FROM cache WHERE ns=?1 AND id=?2",
                params![self.ns, id, (MAX + 65536) as i64],
                |row| row.get(0),
            )
            .optional()?;
        let Some(blob) = blob else {
            return Ok(None);
        };
        let mut decoder = Decompress::new(true);
        let mut raw = vec![0; MAX + 1];
        let status = decoder.decompress(&blob, &mut raw, FlushDecompress::Finish);
        ensure!(
            matches!(status, Ok(Status::StreamEnd))
                && decoder.total_in() == blob.len() as u64
                && decoder.total_out() <= MAX as u64,
            CORRUPT
        );
        raw.truncate(decoder.total_out() as usize);
        Ok(Some(raw))
    }

    /// The caller has already checked the live input and computed its ID.
    /// Require every decompressed byte to match it, including line endings.
    /// No snapshot data leaves through this path.
    pub fn confirm(&self, id: &str, validated: &str) -> Result<bool> {
        let Some(raw) = self.inflate(id)? else {
            return Ok(false);
        };
        ensure!(raw == validated.as_bytes(), CORRUPT);
        Ok(true)
    }

    pub fn fetch(&self, id: &str) -> Result<Option<String>> {
        let Some(raw) = self.inflate(id)? else {
            return Ok(None);
        };
        ensure!(digest(&raw) == id, CORRUPT);
        let Ok(s) = String::from_utf8(raw) else {
            bail!(CORRUPT)
        };
        // Old snapshots may predate validation changes. Apply current rules
        // before any exact, selected or cross-snapshot read.
        input::validate(&s)?;
        Ok(Some(s))
    }

    pub fn require(&self, id: &str) -> Result<String> {
        self.fetch(id)?.ok_or_else(|| anyhow::anyhow!(MISSING))
    }

    pub fn language(&self, id: &str) -> Result<Option<crate::navigation::Language>> {
        let name: Option<String> = self
            .db
            .query_row(
                "SELECT lang FROM languages WHERE ns=? AND id=?",
                params![self.ns, id],
                |row| row.get(0),
            )
            .optional()?;
        Ok(name
            .as_deref()
            .and_then(crate::navigation::Language::stored))
    }

    pub fn save(&self, id: &str, s: &str, source: usize) -> Result<()> {
        self.persist(&Encoded::new(id, s, source, None)?)
    }

    /// The caller commits this together with its counters and labels.
    pub fn persist(&self, encoded: &Encoded) -> Result<()> {
        let Encoded {
            id,
            raw,
            source,
            lang,
        } = encoded;
        self.db.execute(
            "REPLACE INTO cache VALUES(?,?,?,?)",
            params![self.ns, id, now(), raw],
        )?;
        self.db.execute(
            "REPLACE INTO token_counts VALUES(?,?,?,?)",
            params![self.ns, id, *source as i64, count(&unchanged(id)) as i64],
        )?;
        if let Some(lang) = lang {
            self.db.execute(
                "REPLACE INTO languages VALUES(?,?,?)",
                params![self.ns, id, lang.as_str()],
            )?;
        }
        self.db.execute(
            "DELETE FROM cache WHERE rowid IN (SELECT rowid FROM
            (SELECT rowid,sum(length(raw)) OVER (ORDER BY ts DESC,rowid DESC) AS bytes,
             row_number() OVER (ORDER BY ts DESC,rowid DESC) AS n FROM cache)
             WHERE bytes>33554432 OR n>?)",
            [MAX_SNAPSHOTS as i64],
        )?;
        Ok(())
    }

    // Only after decompression, complete input consumption and digest verification.
    pub fn costs(&self, id: &str, s: &str) -> Result<(usize, usize)> {
        if let Some(pair) = self
            .db
            .query_row(
                "SELECT source,receipt FROM token_counts WHERE ns=? AND id=?",
                params![self.ns, id],
                |r| Ok((r.get::<_, u32>(0)? as usize, r.get::<_, u32>(1)? as usize)),
            )
            .optional()?
        {
            return Ok(pair);
        }
        let pair = (count(s), count(&unchanged(id)));
        self.db.execute(
            "REPLACE INTO token_counts VALUES(?,?,?,?)",
            params![self.ns, id, pair.0 as i64, pair.1 as i64],
        )?;
        Ok(pair)
    }

    pub fn track(&self, k: &str, id: &str, refresh: bool) -> Result<()> {
        let t = now();
        if refresh {
            self.db.execute(
                "UPDATE cache SET ts=? WHERE ns=? AND id=?",
                params![t, self.ns, id],
            )?;
        }
        self.db.execute(
            "REPLACE INTO track VALUES(?,?,?,?)",
            params![self.ns, k, id, t],
        )?;
        Ok(())
    }

    pub fn record(&self, mode: &str, a: usize, b: usize) -> Result<()> {
        self.db.execute(
            "INSERT INTO metrics VALUES(?,?,1,?,?) ON CONFLICT(ns,mode) DO UPDATE SET
                 calls=calls+1,src=src+excluded.src,dst=dst+excluded.dst",
            params![self.ns, mode, a as i64, b as i64],
        )?;
        Ok(())
    }

    /// Update and evict complete settings groups under the same writer
    /// lock. One header can fit a longer prefix of a clipped line than
    /// the other. Dropping just one proof could skip unread characters.
    pub fn remember_preview(&self, id: &str, preview: Preview) -> Result<()> {
        let older = self.previews(id, preview.settings)?;
        self.db.execute(
            "REPLACE INTO previews VALUES(?,?,?,?,?)",
            params![
                self.ns,
                id,
                preview.settings,
                preview.proofs[0].or(older[0]),
                preview.proofs[1].or(older[1])
            ],
        )?;
        self.db.execute(
            "DELETE FROM previews WHERE rowid IN (SELECT rowid FROM previews
             WHERE ns=? AND id=? ORDER BY rowid DESC LIMIT -1 OFFSET 8)",
            params![self.ns, id],
        )?;
        Ok(())
    }

    fn previews(&self, id: &str, settings: [u8; 17]) -> Result<[Option<[u8; 32]>; 2]> {
        let proofs = self
            .db
            .query_row(
                "SELECT proof,failure FROM previews WHERE ns=? AND id=? AND settings=?",
                params![self.ns, id, settings],
                |r| Ok([r.get(0)?, r.get(1)?]),
            )
            .optional()?;
        Ok(proofs.unwrap_or_default())
    }

    pub fn load_preview(&self, id: &str, mut requested: Preview) -> Result<Preview> {
        requested.proofs = self.previews(id, requested.settings)?;
        Ok(requested)
    }

    pub fn recent(&self, scope: &str) -> Result<Vec<Vec<Fingerprint>>> {
        let mut q = self.db.prepare(
            "SELECT hashes FROM recent WHERE ns=? AND scope=? ORDER BY rowid DESC LIMIT 24",
        )?;
        let data = q.query_map(params![self.ns, scope], |row| {
            let hashes: Vec<u8> = row.get(0)?;
            Ok(hashes.as_chunks::<16>().0.to_vec())
        })?;
        Ok(data.collect::<rusqlite::Result<_>>()?)
    }

    pub fn remember(&self, scope: &str, items: &[Fingerprint]) -> Result<()> {
        if !items.is_empty() {
            self.db.execute(
                "INSERT INTO recent VALUES(?,?,?,?)",
                params![self.ns, scope, now(), items.as_flattened()],
            )?;
            self.db.execute("DELETE FROM recent WHERE rowid IN (SELECT rowid FROM recent ORDER BY rowid DESC LIMIT -1 OFFSET 128)",[])?;
        }
        Ok(())
    }

    pub fn report(&self, all: bool, json: bool) -> Result<String> {
        let mut stmt = self.db.prepare(
            "SELECT mode,sum(calls),sum(src),sum(dst) FROM metrics
              WHERE ns=? OR ? GROUP BY mode ORDER BY mode",
        )?;
        let mut checkpoints = 0i64;
        let mut query = stmt.query(params![self.ns, all])?;
        let mut result = String::from("o200k_base | calls | source | shown (incl. reads)\n");
        let (mut calls, mut source, mut shown, mut reads, mut direct) =
            (0i64, 0i64, 0i64, 0i64, 0i64);
        let mut modes = Vec::new();
        while let Some(row) = query.next()? {
            let mode: String = row.get(0)?;
            let (n, a, b): (i64, i64, i64) = (row.get(1)?, row.get(2)?, row.get(3)?);
            calls += n;
            source += a;
            shown += b;
            let read = mode == "read" || mode.starts_with("read/");
            if read {
                reads += b;
            }
            // Positive list: an explicit selection or newly introduced
            // command cannot inflate savings attributed to ordinary filtering.
            if matches!(
                mode.as_str(),
                "raw"
                    | "aliases"
                    | "runs"
                    | "prefix"
                    | "numeric"
                    | "numbered"
                    | "repeat"
                    | "repeat+aliases"
                    | "paths"
                    | "locations"
                    | "hits"
                    | "directories"
                    | "series"
                    | "JSON"
                    | "JSONL"
                    | "JSONL templates"
            ) {
                direct += a - b;
            }
            if matches!(mode.as_str(), "baseline" | "save") {
                checkpoints += a;
            }
            writeln!(result, "{mode} {n} {a} {b}")?;
            let label = serde_json::to_string(&mode)?;
            modes.push(format!(
                r#"{label}: {{"calls": {n}, "shown": {b}, "source": {a}}}"#
            ));
        }
        let delta = source - shown;
        let adjusted = delta - checkpoints;
        if json {
            let modes = modes.join(", ");
            return Ok(format!(
                r#"{{"encoding": "o200k_base", "modes": {{{modes}}}, "totals": {{"calls": {calls}, "checkpoint_source": {checkpoints}, "delta": {delta}, "delta_without_checkpoint_credit": {adjusted}, "ordinary_filter_delta": {direct}, "read_tokens": {reads}, "shown": {shown}, "source": {source}}}}}
"#
            ));
        }
        writeln!(
            result,
            "Full input minus emitted text: {delta} tokens (includes {reads} restored)."
        )?;
        writeln!(
            result,
            "Excluding save and baseline inputs, including their receipts: {adjusted} tokens."
        )?;
        writeln!(
            result,
            "Ordinary filter alone, before restores: {direct} tokens."
        )?;
        result.push_str("Text estimates only. Excludes command cost, caching and model replies.\n");
        Ok(result)
    }
}
