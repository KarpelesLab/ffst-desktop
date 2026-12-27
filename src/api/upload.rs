//! Adding videos to a channel: a file sent from the disk, and an address
//! the platform fetches by itself.
//!
//! The requests are the site's (`UploadFile.vue`, `useUrlUpload.ts`).

use std::collections::HashMap;
use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::UNIX_EPOCH;

use klbfw::{UploadInfo, json};
use serde_json::Value;

use super::{Api, Error, Result, optional, text};

/// The most the app sends in one request when the platform doesn't ask
/// for parts: klbfw holds such a body in memory, whole.
const WHOLE_LIMIT: u64 = 256 << 20;

/// A media the platform just made of an upload.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Uploaded {
    /// `Channel_Media__`.
    pub id: String,
    /// The name in its address; empty if the platform didn't say.
    pub key: String,
}

/// An address for the platform to fetch a video from: a link to a file, or
/// a magnet link.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FromUrl {
    pub url: String,
    /// What to call the video; the platform names it when empty.
    pub name: String,
    pub description: String,
}

/// How far the platform is with fetching an address.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Job {
    /// Not started yet.
    Waiting,
    Running,
    /// Fetched, and being made into a media.
    Processing,
    /// Done: the ids (`Channel_Media__`) of what it made.
    Done(Vec<String>),
    Failed,
    /// Done, but what it says it made can't be read.
    Unreadable,
}

/// A file being read for an upload, which stops being readable once the
/// upload is cancelled: klbfw has no other way to be told to stop, and it
/// reads the file a part at a time.
struct Cancellable<'a> {
    file: File,
    cancel: &'a AtomicBool,
}

impl Read for Cancellable<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.cancel.load(Ordering::Relaxed) {
            // Not `Interrupted`, which readers take as "try again".
            return Err(io::Error::other("cancelled"));
        }
        self.file.read(buf)
    }
}

impl Seek for Cancellable<'_> {
    fn seek(&mut self, pos: SeekFrom) -> io::Result<u64> {
        self.file.seek(pos)
    }
}

/// What kind of file a name says it is, as a browser would tell the
/// platform.
pub fn mime_type(name: &str) -> &'static str {
    let extension = name.rsplit_once('.').map_or("", |(_, e)| e);
    match extension.to_ascii_lowercase().as_str() {
        "mp4" => "video/mp4",
        "m4v" => "video/x-m4v",
        "mkv" => "video/x-matroska",
        "webm" => "video/webm",
        "mov" => "video/quicktime",
        "avi" => "video/x-msvideo",
        "ts" | "m2ts" => "video/mp2t",
        "mpg" | "mpeg" => "video/mpeg",
        "wmv" => "video/x-ms-wmv",
        "flv" => "video/x-flv",
        "ogv" => "video/ogg",
        "3gp" => "video/3gpp",
        _ => "application/octet-stream",
    }
}

impl Api {
    /// Send the file at `path` to a channel (its id) as a new media.
    ///
    /// The file is read as it goes, a part at a time. `sent` hears how many
    /// bytes have arrived so far, after each part. Setting `cancel` stops
    /// the upload before its next part (the one on its way finishes
    /// first).
    pub fn upload_media(
        &self,
        channel_id: &str,
        path: &Path,
        cancel: &AtomicBool,
        sent: impl Fn(u64) + Send + Sync + 'static,
    ) -> Result<Uploaded> {
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let unreadable = |e: io::Error| Error::new(format!("{name} couldn't be read: {e}"));
        let file = File::open(path).map_err(unreadable)?;
        let about = file.metadata().map_err(unreadable)?;
        if !about.is_file() {
            return Err(Error::new(format!("{name} isn't a file.")));
        }
        let size = about.len();
        let modified = about
            .modified()
            .ok()
            .and_then(|at| at.duration_since(UNIX_EPOCH).ok())
            .map_or(0, |since| since.as_secs());
        let kind = mime_type(&name);

        // What the site's uploader says of each file.
        let params = json!({
            "filename": name,
            "size": size,
            "lastModified": modified,
            "type": kind,
        });
        let r = self.post(&format!("Channel/{channel_id}/Media:upload"), params)?;
        let mut info: HashMap<String, Value> = r.apply()?;
        // The platform sends numbers as strings as often as not, and klbfw
        // only takes the size of the parts as a number.
        if let Some(blocksize) = info.get_mut("Blocksize")
            && let Some(bytes) = blocksize
                .as_str()
                .and_then(|b| b.trim().parse::<u64>().ok())
        {
            *blocksize = json!(bytes);
        }
        // Neither in parts of the platform's size nor (for what is big) in
        // parts to its storage: klbfw would read the whole file into memory
        // to send it at once.
        let parts = info.get("Blocksize").is_some_and(Value::is_number)
            || (info.contains_key("Cloud_Aws_Bucket_Upload__") && size > 64 << 20);
        if !parts && size > WHOLE_LIMIT {
            return Err(Error::new(format!(
                "{name} is too big to send in one piece, which is all {} offers for it. \
                 Upload it on the site instead.",
                super::HOST
            )));
        }
        let mut upload = UploadInfo::prepare(info, self.client.clone())?;
        let total = AtomicU64::new(0);
        upload.set_progress(Box::new(move |bytes| {
            // Each part's size as it lands.
            let bytes = bytes.max(0) as u64;
            let so_far = total.fetch_add(bytes, Ordering::Relaxed) + bytes;
            sent(so_far.min(size));
        }));
        let mut reader = Cancellable { file, cancel };
        let done = upload.do_upload(&mut reader, kind, Some(size as i64));
        if cancel.load(Ordering::Relaxed) && done.is_err() {
            return Err(Error::new("Cancelled"));
        }
        let done = done?;
        let data = done.data.as_ref().unwrap_or(&Value::Null);
        Ok(Uploaded {
            id: text(data, "Channel_Media__"),
            key: text(data, "Key"),
        })
    }

    /// Ask the platform to fetch a video for a channel (its id). The id of
    /// the job that does it, to follow with [`url_job`](Self::url_job).
    pub fn upload_from_url(&self, channel_id: &str, from: &FromUrl) -> Result<String> {
        let mut params = json!({ "url": from.url });
        if !from.name.is_empty() {
            params["Name"] = json!(from.name);
        }
        if !from.description.is_empty() {
            params["Description"] = json!(from.description);
        }
        let r = self.post(&format!("Channel/{channel_id}/Media:uploadFromUrl"), params)?;
        r.data
            .as_ref()
            .and_then(|d| optional(d, "ExecJob__"))
            .ok_or_else(|| Error::new("The platform didn't start fetching it."))
    }

    /// How far a job started by [`upload_from_url`](Self::upload_from_url)
    /// is.
    pub fn url_job(&self, job_id: &str) -> Result<Job> {
        let r = self.get(&format!("ExecJob/{job_id}"), json!({}))?;
        r.data
            .as_ref()
            .filter(|d| d.is_object())
            .map(job)
            .ok_or_else(|| Error::new("The platform doesn't know this job."))
    }
}

fn job(v: &Value) -> Job {
    match v["Status"].as_str().unwrap_or_default() {
        "error" => Job::Failed,
        "running" => Job::Running,
        "completed" => {
            // What it made only shows once the fetched file was processed:
            // a list of ids, as JSON in a string.
            let extra = text(v, "Extra");
            if extra.is_empty() {
                return Job::Processing;
            }
            match serde_json::from_str::<Vec<Value>>(&extra) {
                Ok(ids) => Job::Done(
                    ids.iter()
                        .filter_map(|id| id.as_str().map(str::to_owned))
                        .collect(),
                ),
                Err(_) => Job::Unreadable,
            }
        }
        _ => Job::Waiting,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_job_says_how_far_it_is() {
        assert_eq!(job(&json!({ "Status": "pending" })), Job::Waiting);
        assert_eq!(job(&json!({})), Job::Waiting);
        assert_eq!(job(&json!({ "Status": "running" })), Job::Running);
        assert_eq!(job(&json!({ "Status": "error" })), Job::Failed);
        assert_eq!(job(&json!({ "Status": "completed" })), Job::Processing);
        assert_eq!(
            job(&json!({ "Status": "completed", "Extra": null })),
            Job::Processing
        );
        assert_eq!(
            job(&json!({ "Status": "completed", "Extra": "[\"chmed-a\",\"chmed-b\"]" })),
            Job::Done(vec!["chmed-a".into(), "chmed-b".into()])
        );
        assert_eq!(
            job(&json!({ "Status": "completed", "Extra": "[]" })),
            Job::Done(Vec::new())
        );
        assert_eq!(
            job(&json!({ "Status": "completed", "Extra": "{\"no\":1}" })),
            Job::Unreadable
        );
        assert_eq!(
            job(&json!({ "Status": "completed", "Extra": "not json" })),
            Job::Unreadable
        );
    }

    #[test]
    fn a_file_is_announced_as_what_its_name_says() {
        assert_eq!(mime_type("a.mp4"), "video/mp4");
        assert_eq!(mime_type("A FILM.MKV"), "video/x-matroska");
        assert_eq!(mime_type("clip.tar.webm"), "video/webm");
        assert_eq!(mime_type("notes"), "application/octet-stream");
        assert_eq!(mime_type("notes.txt"), "application/octet-stream");
    }

    #[test]
    fn a_cancelled_file_stops_reading() {
        let dir = std::env::temp_dir();
        let path = dir.join(format!("ffst-upload-test-{}", std::process::id()));
        std::fs::write(&path, b"0123456789").unwrap();
        let cancel = AtomicBool::new(false);
        let mut reader = Cancellable {
            file: File::open(&path).unwrap(),
            cancel: &cancel,
        };
        let mut buf = [0; 4];
        assert_eq!(reader.read(&mut buf).unwrap(), 4);
        cancel.store(true, Ordering::Relaxed);
        let stopped = reader.read(&mut buf).unwrap_err();
        // What `io::copy` and `read_to_end` would try again on.
        assert_ne!(stopped.kind(), io::ErrorKind::Interrupted);
        std::fs::remove_file(&path).unwrap();
    }
}
