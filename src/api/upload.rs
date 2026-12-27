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
    /// The playlist (its id) of the channel to put the video at the end
    /// of, once it is there.
    pub playlist: Option<String>,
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
    /// first). With `playlist` (the id of one of the channel's), the
    /// platform puts the media at the end of it.
    pub fn upload_media(
        &self,
        channel_id: &str,
        playlist: Option<&str>,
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
        let mut params = json!({
            "filename": name,
            "size": size,
            "lastModified": modified,
            "type": kind,
        });
        if let Some(playlist) = playlist {
            params["Channel_Playlist__"] = json!(playlist);
        }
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
        let path = format!("Channel/{channel_id}/Media:uploadFromUrl");
        let r = self.post(&path, from_url_params(from))?;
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

/// What asks the platform to fetch an address: what the site sends.
fn from_url_params(from: &FromUrl) -> Value {
    let mut params = json!({ "url": from.url });
    if !from.name.is_empty() {
        params["Name"] = json!(from.name);
    }
    if !from.description.is_empty() {
        params["Description"] = json!(from.description);
    }
    if let Some(playlist) = &from.playlist {
        params["Channel_Playlist__"] = json!(playlist);
    }
    params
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

    // ---- The whole exchange, with this machine standing in for the
    // platform and its storage ------------------------------------------

    use std::io::Write;
    use std::net::{TcpListener, TcpStream};
    use std::sync::{Arc, Mutex};

    /// A request the stand-in got.
    #[derive(Debug, Clone)]
    struct Seen {
        method: String,
        path: String,
        range: Option<String>,
        kind: Option<String>,
        body: Vec<u8>,
    }

    /// Read one request off a connection.
    fn request(stream: &mut TcpStream) -> Option<Seen> {
        let mut head = Vec::new();
        let mut byte = [0];
        while !head.ends_with(b"\r\n\r\n") {
            if stream.read(&mut byte).ok()? == 0 {
                return None;
            }
            head.push(byte[0]);
        }
        let head = String::from_utf8_lossy(&head).into_owned();
        let mut lines = head.lines();
        let mut first = lines.next()?.split(' ');
        let (method, path) = (first.next()?.to_owned(), first.next()?.to_owned());
        let header = |name: &str| {
            head.lines().skip(1).find_map(|line| {
                let (key, value) = line.split_once(':')?;
                key.eq_ignore_ascii_case(name)
                    .then(|| value.trim().to_owned())
            })
        };
        if header("Expect").is_some() {
            stream.write_all(b"HTTP/1.1 100 Continue\r\n\r\n").ok()?;
        }
        let length = header("Content-Length").and_then(|l| l.parse().ok());
        let mut body = vec![0; length.unwrap_or(0)];
        stream.read_exact(&mut body).ok()?;
        Some(Seen {
            method,
            path,
            range: header("Content-Range"),
            kind: header("Content-Type"),
            body,
        })
    }

    /// Answer as the platform would an upload to `chan-1`, offering parts
    /// of `blocksize` (or none, for null). The API that talks to it, and
    /// what it was asked.
    fn platform(blocksize: Value) -> (Api, Arc<Mutex<Vec<Seen>>>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let host = format!("127.0.0.1:{}", listener.local_addr().unwrap().port());
        let seen = Arc::new(Mutex::new(Vec::new()));
        let (log, put) = (seen.clone(), format!("http://{host}/storage/up-1"));
        std::thread::spawn(move || {
            for mut stream in listener.incoming().flatten() {
                let Some(seen) = request(&mut stream) else {
                    continue;
                };
                let answer = match (seen.method.as_str(), seen.path.as_str()) {
                    ("POST", "/_special/rest/Channel/chan-1/Media:upload") => json!({
                        "result": "success",
                        "data": { "PUT": put, "Complete": "Blob/up-1:done", "Blocksize": blocksize },
                    }),
                    ("PUT", "/storage/up-1") => json!({}),
                    ("POST", "/_special/rest/Blob/up-1:done") => json!({
                        "result": "success",
                        "data": { "Channel_Media__": "chmed-new", "Key": "new-key" },
                    }),
                    _ => json!({ "result": "error", "error": "Not here." }),
                };
                log.lock().unwrap().push(seen);
                let answer = answer.to_string();
                let _ = write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\n\
                     Content-Length: {}\r\nConnection: close\r\n\r\n{answer}",
                    answer.len()
                );
            }
        });
        let api = Api {
            client: klbfw::Client::with_config(klbfw::Config::new("http".into(), host)),
            session: Default::default(),
        };
        (api, seen)
    }

    /// A file of `size` bytes that goes with what this returns.
    struct Scratch(std::path::PathBuf);

    impl Scratch {
        fn new(name: &str, size: usize) -> Self {
            let dir = std::env::temp_dir().join(format!("ffst-{name}-{}", std::process::id()));
            std::fs::create_dir_all(&dir).unwrap();
            let bytes: Vec<u8> = (0..size).map(|i| (i % 251) as u8).collect();
            std::fs::write(dir.join("clip.mp4"), bytes).unwrap();
            Scratch(dir)
        }

        fn file(&self) -> std::path::PathBuf {
            self.0.join("clip.mp4")
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn a_file_goes_up_in_parts_and_comes_back_as_a_media() {
        // The size of the parts as a string, as the platform may send it.
        let (api, seen) = platform(json!("1000"));
        let scratch = Scratch::new("parts", 2500);
        let progress = Arc::new(Mutex::new(Vec::new()));
        let heard = progress.clone();
        let cancel = AtomicBool::new(false);
        let media = api
            .upload_media("chan-1", None, &scratch.file(), &cancel, move |sent| {
                heard.lock().unwrap().push(sent)
            })
            .unwrap();
        assert_eq!(
            media,
            Uploaded {
                id: "chmed-new".into(),
                key: "new-key".into()
            }
        );
        assert_eq!(*progress.lock().unwrap(), [0, 1000, 2000, 2500]);

        let seen = seen.lock().unwrap();
        // What the site's uploader says of a file.
        let said: Value = serde_json::from_slice(&seen[0].body).unwrap();
        assert_eq!(said["filename"], "clip.mp4");
        assert_eq!(said["size"], 2500);
        assert_eq!(said["type"], "video/mp4");
        assert!(said["lastModified"].as_u64().unwrap() > 1_600_000_000);
        assert!(said.get("Channel_Playlist__").is_none());
        let parts: Vec<&Seen> = seen.iter().filter(|s| s.method == "PUT").collect();
        let ranges: Vec<_> = parts.iter().map(|p| p.range.as_deref().unwrap()).collect();
        assert_eq!(
            ranges,
            ["bytes 0-999/*", "bytes 1000-1999/*", "bytes 2000-2499/*"]
        );
        assert!(parts.iter().all(|p| p.kind.as_deref() == Some("video/mp4")));
        let sent: Vec<u8> = parts.iter().flat_map(|p| p.body.clone()).collect();
        assert_eq!(sent, std::fs::read(scratch.file()).unwrap());
        assert_eq!(seen.last().unwrap().path, "/_special/rest/Blob/up-1:done");
        assert_eq!(seen.len(), 5);
    }

    #[test]
    fn a_cancelled_upload_stops_before_its_next_part() {
        let (api, seen) = platform(json!(1000));
        let scratch = Scratch::new("cancel", 2500);
        let cancel = Arc::new(AtomicBool::new(false));
        let stop = cancel.clone();
        // Cancelled as the first part lands.
        let result = api.upload_media("chan-1", None, &scratch.file(), &cancel, move |sent| {
            stop.store(sent > 0, Ordering::Relaxed);
        });
        assert_eq!(result.unwrap_err().message, "Cancelled");
        let seen = seen.lock().unwrap();
        assert_eq!(seen.iter().filter(|s| s.method == "PUT").count(), 1);
        // Never said to be complete.
        assert_eq!(seen.len(), 2);
    }

    #[test]
    fn a_big_file_is_not_read_whole_where_no_parts_are_offered() {
        let (api, seen) = platform(Value::Null);
        let scratch = Scratch::new("whole", 10);
        // Big, but only in name: nothing of it is on the disk.
        let file = std::fs::OpenOptions::new()
            .write(true)
            .open(scratch.file())
            .unwrap();
        file.set_len(WHOLE_LIMIT + 1).unwrap();
        let cancel = AtomicBool::new(false);
        let error = api
            .upload_media("chan-1", None, &scratch.file(), &cancel, |_| {})
            .unwrap_err();
        assert!(error.message.contains("too big"), "{error}");
        assert_eq!(seen.lock().unwrap().len(), 1);

        // A small one goes in one piece.
        file.set_len(10).unwrap();
        let media = api
            .upload_media("chan-1", None, &scratch.file(), &cancel, |_| {})
            .unwrap();
        assert_eq!(media.key, "new-key");
        let seen = seen.lock().unwrap();
        let whole = seen.iter().find(|s| s.method == "PUT").unwrap();
        assert_eq!((whole.body.len(), &whole.range), (10, &None));
    }

    /// As the site's uploader does when a playlist is chosen: its id goes
    /// with what is said of the file.
    #[test]
    fn a_file_for_a_playlist_says_which() {
        let (api, seen) = platform(json!(1000));
        let scratch = Scratch::new("playlist", 10);
        let cancel = AtomicBool::new(false);
        api.upload_media("chan-1", Some("chpls-1"), &scratch.file(), &cancel, |_| {})
            .unwrap();
        let seen = seen.lock().unwrap();
        let said: Value = serde_json::from_slice(&seen[0].body).unwrap();
        assert_eq!(said["Channel_Playlist__"], "chpls-1");
        assert_eq!(said["filename"], "clip.mp4");
    }

    #[test]
    fn an_address_is_given_as_the_site_gives_it() {
        let mut from = FromUrl {
            url: "magnet:?xt=urn:btih:abc".into(),
            ..FromUrl::default()
        };
        assert_eq!(
            from_url_params(&from),
            json!({ "url": "magnet:?xt=urn:btih:abc" })
        );
        from.name = "A film".into();
        from.description = "About it.".into();
        from.playlist = Some("chpls-1".into());
        assert_eq!(
            from_url_params(&from),
            json!({
                "url": "magnet:?xt=urn:btih:abc",
                "Name": "A film",
                "Description": "About it.",
                "Channel_Playlist__": "chpls-1",
            })
        );
    }

    #[test]
    fn a_file_that_isnt_there_says_so_without_asking_the_platform() {
        let (api, seen) = platform(json!(1000));
        let cancel = AtomicBool::new(false);
        let missing = std::env::temp_dir().join("ffst-no-such-file.mp4");
        let error = api
            .upload_media("chan-1", None, &missing, &cancel, |_| {})
            .unwrap_err();
        assert!(
            error
                .message
                .starts_with("ffst-no-such-file.mp4 couldn't be read")
        );
        assert!(seen.lock().unwrap().is_empty());
    }
}
