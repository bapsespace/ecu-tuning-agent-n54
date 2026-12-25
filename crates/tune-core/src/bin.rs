use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};

use crate::{Error, Result};

/// Larger files are not ECU bins (the MSD80/81 ones have 2 MB).
const MAX_BIN: u64 = 64 << 20;

/// The bytes of a bin, held in memory. The file it came from is never written.
#[derive(Clone)]
pub struct Bin {
    data: Vec<u8>,
}

impl std::fmt::Debug for Bin {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Bin({} bytes)", self.data.len())
    }
}

pub(crate) fn read_capped(path: &Path, max: u64) -> Result<Vec<u8>> {
    let io = |source| Error::Io {
        path: path.into(),
        source,
    };
    let mut data = Vec::new();
    File::open(path)
        .map_err(io)?
        .take(max + 1)
        .read_to_end(&mut data)
        .map_err(io)?;
    if data.len() as u64 > max {
        return Err(Error::Refused(format!(
            "{}: larger than {} MB, not read",
            path.display(),
            max >> 20
        )));
    }
    Ok(data)
}

impl Bin {
    /// Read a bin file.
    pub fn load(path: impl AsRef<Path>) -> Result<Bin> {
        Ok(Bin {
            data: read_capped(path.as_ref(), MAX_BIN)?,
        })
    }

    /// A bin from bytes already in memory.
    pub fn from_bytes(data: Vec<u8>) -> Bin {
        Bin { data }
    }

    /// The bytes.
    pub fn bytes(&self) -> &[u8] {
        &self.data
    }
}

/// Write `bin` as a new file. An existing path is refused. The bytes go to a temporary file in the same folder
/// first and get the real name only when complete; afterwards the file is read back and compared.
pub fn write_new(bin: &Bin, path: &Path) -> Result<()> {
    static COUNTER: AtomicUsize = AtomicUsize::new(0);
    let io = |source| Error::Io {
        path: path.into(),
        source,
    };
    let exists = || {
        Error::Refused(format!(
            "{} already exists; a new bin never overwrites a file",
            path.display()
        ))
    };
    if fs::symlink_metadata(path).is_ok() {
        return Err(exists());
    }
    let name = path
        .file_name()
        .ok_or_else(|| Error::Refused(format!("{}: not a file name", path.display())))?;
    let dir = match path.parent() {
        Some(p) if !p.as_os_str().is_empty() => p,
        _ => Path::new("."),
    };
    let (tmp, mut file) = loop {
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let tmp = dir.join(format!(".{}.{}.{n}.tmp", name.to_string_lossy(), std::process::id()));
        match OpenOptions::new().write(true).create_new(true).open(&tmp) {
            Ok(f) => break (tmp, f),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(io(e)),
        }
    };
    let written = file.write_all(&bin.data).and_then(|()| file.sync_all());
    // closed before it gets its name and is taken away: Windows keeps the name of an open file
    drop(file);
    let placed = written.map_err(io).and_then(|()| {
        match fs::hard_link(&tmp, path) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Err(exists()),
            // A file system without hard links (FAT, some shares): create the name itself, never replacing.
            Err(_) => {
                let mut out = OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(path)
                    .map_err(|e| {
                        if e.kind() == std::io::ErrorKind::AlreadyExists {
                            exists()
                        } else {
                            io(e)
                        }
                    })?;
                out.write_all(&bin.data).and_then(|()| out.sync_all()).map_err(|e| {
                    let _ = fs::remove_file(path);
                    io(e)
                })
            }
        }
    });
    let _ = fs::remove_file(&tmp);
    placed?;
    if fs::read(path).map_err(io)? != bin.data {
        let _ = fs::remove_file(path);
        return Err(Error::Refused(format!(
            "{} did not read back as written; it was not kept",
            path.display()
        )));
    }
    Ok(())
}
