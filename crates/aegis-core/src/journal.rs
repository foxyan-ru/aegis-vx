//! One local writer. A completed rename plus directory fsync is the commit point.
use anyhow::{Context, Result};
use serde::{de::DeserializeOwned, Serialize};
use std::{
    fs::{File, OpenOptions},
    io::Write,
    path::{Path, PathBuf},
};

pub struct Journal {
    dir: PathBuf,
    _lock: File,
}

fn private(path: &Path) -> Result<File> {
    let mut opts = OpenOptions::new();
    opts.write(true).create(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    Ok(opts.open(path)?)
}
impl Journal {
    pub fn open(dir: &Path) -> Result<Self> {
        std::fs::create_dir_all(dir)?;
        let lock = private(&dir.join("writer.lock"))?;
        lock.try_lock()
            .context("another guardiand owns this state directory")?;
        Ok(Self {
            dir: dir.into(),
            _lock: lock,
        })
    }
    pub fn read<T: DeserializeOwned>(&self) -> Result<Option<T>> {
        match File::open(self.dir.join("state.json")) {
            Ok(f) => Ok(Some(
                serde_json::from_reader(f).context("invalid recovery journal")?,
            )),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e.into()),
        }
    }
    pub fn write(&self, name: &str, value: &impl Serialize) -> Result<()> {
        let tmp = self.dir.join("pending.tmp");
        let mut f = private(&tmp)?;
        f.set_len(0)?;
        f.write_all(&serde_json::to_vec_pretty(value)?)?;
        f.sync_all()?;
        std::fs::rename(tmp, self.dir.join(name))?;
        File::open(&self.dir)?.sync_all()?;
        Ok(())
    }
}
