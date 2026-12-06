use std::{
    collections::VecDeque,
    fs::{File, OpenOptions, create_dir_all},
    io::{self, BufWriter, Write},
    path::{Path, PathBuf},
    sync::Mutex,
};

use chrono::{DateTime, Local};

use crate::{models::LogEntry, windows::paths};

pub fn format_timestamp(timestamp: std::time::SystemTime) -> String {
    let local: DateTime<Local> = timestamp.into();
    local.format("%Y-%m-%d %H:%M:%S").to_string()
}

pub struct SessionLogger {
    path: PathBuf,
    file: Mutex<BufWriter<File>>,
}

impl SessionLogger {
    pub fn new() -> io::Result<Self> {
        let directory = paths::assistools_temp_directory();
        create_dir_all(&directory)?;
        let filename = format!("Assistools-{}.log", Local::now().format("%Y%m%d-%H%M%S"));
        let path = directory.join(filename);
        let file = OpenOptions::new().create(true).append(true).open(&path)?;
        Ok(Self { path, file: Mutex::new(BufWriter::new(file)) })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn append(&self, entry: &LogEntry) -> io::Result<()> {
        let mut file =
            self.file.lock().map_err(|_| io::Error::other("verrou du journal empoisonne"))?;
        writeln!(
            file,
            "{} [{}] [{}] {}",
            format_timestamp(entry.timestamp),
            entry.level.label(),
            entry.source.label(),
            entry.message
        )?;
        file.flush()
    }

    pub fn export_snapshot(&self, entries: &VecDeque<LogEntry>) -> io::Result<PathBuf> {
        let filename = format!("Assistools-export-{}.log", Local::now().format("%Y%m%d-%H%M%S"));
        let export_path = self.path.parent().unwrap_or(Path::new(".")).join(filename);
        let mut export = BufWriter::new(File::create(&export_path)?);
        for entry in entries {
            writeln!(
                export,
                "{} [{}] [{}] {}",
                format_timestamp(entry.timestamp),
                entry.level.label(),
                entry.source.label(),
                entry.message
            )?;
        }
        export.flush()?;
        Ok(export_path)
    }
}
