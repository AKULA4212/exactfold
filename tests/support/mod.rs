//! Shared process fixtures with per-test runtime directories.
use rusqlite::Connection;
use serde_json::Value;
use std::{
    fs::{self, DirBuilder},
    io::Write,
    os::unix::fs::DirBuilderExt,
    path::PathBuf,
    process::{Command, Output, Stdio},
    sync::atomic::{AtomicUsize, Ordering},
};

pub struct Sandbox(pub PathBuf);
impl Sandbox {
    pub fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let path = std::env::temp_dir().join(format!(
            "exactfold-test-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        DirBuilder::new().mode(0o700).create(&path).unwrap();
        Self(path)
    }
    pub fn file(&self) -> PathBuf {
        self.0.join("exactfold-v1/views.sqlite")
    }
    pub fn sql(&self) -> Connection {
        Connection::open(self.file()).unwrap()
    }
    pub fn call(&self, ns: &str, args: &[&str], input: &[u8]) -> Output {
        let mut child = Command::new(env!("CARGO_BIN_EXE_exactfold"))
            .env_clear()
            .env("CODEX_THREAD_ID", ns)
            .env("XDG_RUNTIME_DIR", &self.0)
            .current_dir(&self.0)
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let sent = child.stdin.take().unwrap().write_all(input);
        let output = child.wait_with_output().unwrap();
        // Invalid arguments can be rejected before the parent finishes
        // writing. Only the expected CLI rejection can close this pipe early.
        if let Err(error) = sent {
            assert_eq!(error.kind(), std::io::ErrorKind::BrokenPipe);
            assert_eq!(output.status.code(), Some(2), "{args:?}");
        }
        output
    }
    pub fn ok(&self, args: &[&str], s: &str) -> String {
        let p = self.call("test", args, s.as_bytes());
        assert!(
            p.status.success(),
            "{:?}: {}",
            args,
            String::from_utf8_lossy(&p.stderr)
        );
        assert!(p.stderr.is_empty());
        String::from_utf8(p.stdout).unwrap()
    }
    pub fn bad(&self, args: &[&str], s: &[u8]) {
        let p = self.call("test", args, s);
        assert!(p.stdout.is_empty());
        assert_eq!(p.status.code(), Some(2), "{args:?}");
    }
    pub fn ledger(&self) -> Value {
        serde_json::from_str(&self.ok(&["stats", "--json"], "")).unwrap()
    }
}
impl Drop for Sandbox {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

impl Default for Sandbox {
    fn default() -> Self {
        Self::new()
    }
}
