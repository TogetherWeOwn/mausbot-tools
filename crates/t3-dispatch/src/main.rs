mod mcp;
mod policy;

use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::SystemTime;

use serde::de::{Deserialize, DeserializeOwned, Deserializer, Error, MapAccess, Visitor};
use serde_json::{Value, json};

use mcp::{Mcp, verify_selection};
use policy::{Call, Policy, Record, Result, present};

struct Registry(BTreeMap<String, Record>);

impl<'de> Deserialize<'de> for Registry {
    fn deserialize<D: Deserializer<'de>>(decoder: D) -> std::result::Result<Self, D::Error> {
        // A derived map would silently let the last record replace a lock.
        struct Threads;
        impl<'de> Visitor<'de> for Threads {
            type Value = Registry;

            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("one record per thread")
            }

            fn visit_map<M: MapAccess<'de>>(
                self,
                mut map: M,
            ) -> std::result::Result<Registry, M::Error> {
                let mut records = BTreeMap::new();
                while let Some((thread, record)) = map.next_entry()? {
                    if records.insert(thread, record).is_some() {
                        return Err(M::Error::custom("duplicate thread key"));
                    }
                }
                Ok(Registry(records))
            }
        }
        decoder.deserialize_map(Threads)
    }
}

fn read<T: DeserializeOwned>(path: &Path) -> Result<T> {
    let data = fs::read(path).map_err(|_| "missing policy or registry")?;
    serde_json::from_slice(&data).map_err(|_| "invalid policy or registry")
}

fn save(dir: &Path, records: &BTreeMap<String, Record>) -> Result<()> {
    let temp = dir.join("registry.tmp");
    let write = || -> io::Result<()> {
        let mut file = File::create(&temp)?;
        serde_json::to_writer(&mut file, records)?;
        file.sync_all()?;
        fs::rename(&temp, dir.join("registry.json"))?;
        #[cfg(unix)]
        File::open(dir)?.sync_all()?;
        Ok(())
    };
    write().map_err(|_| "cannot persist lock; reconcile before retry")
}

fn now() -> Result<u64> {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map(|time| time.as_secs())
        .map_err(|_| "invalid clock")
}

fn dispatch(dir: &Path, call: Call) -> Result<Value> {
    // Lock a stable inode across both the read and the actual tool call. The registry
    // itself is replaced by rename and cannot serve as the mutex.
    let guard = File::options()
        .read(true)
        .write(true)
        .open(dir.join("dispatch.lock"))
        .map_err(|_| "missing dispatch lock")?;
    guard.lock().map_err(|_| "cannot lock registry")?;
    let policy: Policy = read(&dir.join("policy.json"))?;
    policy.fresh(now()?)?;
    let Registry(mut records) = read(&dir.join("registry.json"))?;
    let params = json!(call);
    let (result, revision) = match call {
        Call::Launch {
            title,
            message,
            runtime_mode,
            model_selection,
            project_id,
            ..
        } => {
            if !present(&project_id) || title.trim().is_empty() {
                return Err("missing project or title");
            }
            policy.launch(&runtime_mode, &message, &model_selection)?;
            let result = Mcp::open(dir)?.call(params)?;
            let thread = result["threadId"]
                .as_str()
                .filter(|s| present(s))
                .ok_or("missing launched thread")?;
            verify_selection(&result, thread, &model_selection)?;
            if records.contains_key(thread) {
                return Err("thread already registered; reconcile launch");
            }
            records.insert(
                thread.to_owned(),
                Record {
                    revision: 1,
                    locked: true,
                    model_selection,
                    pending: false,
                },
            );
            save(dir, &records)?;
            (result, 1)
        }
        Call::Send {
            ref thread_id,
            revision,
            ref model_selection,
            ref message,
            ..
        } => {
            policy.message(message)?;
            let record = records.get(thread_id).ok_or("missing thread lock")?;
            policy.continuation(thread_id, revision, record, model_selection.as_ref(), false)?;
            let mcp = Mcp::open(dir)?;
            mcp.verify(thread_id, &record.model_selection)?;
            policy.fresh(now()?)?;
            let result = mcp.call(params)?;
            if result["threadId"] != *thread_id {
                return Err("unconfirmed delivery; reconcile before retry");
            }
            (result, revision)
        }
        Call::Configure {
            thread_id,
            revision,
            model_selection,
        } => {
            let record = records.get_mut(&thread_id).ok_or("missing thread lock")?;
            policy.continuation(&thread_id, revision, record, Some(&model_selection), true)?;
            let next = revision.checked_add(1).ok_or("revision exhausted")?;
            let mcp = Mcp::open(dir)?;
            mcp.verify(&thread_id, &record.model_selection)?;
            policy.fresh(now()?)?;
            // A lost reply must never leave the old revision usable after restart.
            record.pending = true;
            save(dir, &records)?;
            let result = mcp.call(params)?;
            verify_selection(&result, &thread_id, &model_selection)?;
            let record = records
                .get_mut(&thread_id)
                .expect("record was marked pending");
            record.model_selection = model_selection;
            record.revision = next;
            record.pending = false;
            save(dir, &records)?;
            (result, next)
        }
    };
    Ok(json!({ "revision":revision, "result":result }))
}

fn run() -> std::result::Result<(), String> {
    let dir = std::env::var_os("T3_DISPATCH_DIR")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .ok_or("set an absolute T3_DISPATCH_DIR")?;
    let call =
        serde_json::from_reader(io::stdin().lock()).map_err(|_| "invalid dispatch request")?;
    let operation = match call {
        Call::Launch { .. } => "launch",
        Call::Send { .. } => "send",
        Call::Configure { .. } => "configure",
    };
    let result = dispatch(&dir, call).map_err(|why| format!("{operation} failed: {why}"))?;
    eprintln!("t3-dispatch: {operation} dispatched");
    writeln!(io::stdout().lock(), "{result}").map_err(|_| "cannot deliver result".to_owned())
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(reason) => {
            eprintln!("t3-dispatch: {reason}");
            ExitCode::FAILURE
        }
    }
}
