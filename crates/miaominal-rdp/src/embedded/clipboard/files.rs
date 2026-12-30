//! Only explicitly dropped regular files can be read. A remote offer has no
//! file handle until a local receiver supplies a destination for that index.
use super::*;
use std::{
    collections::HashSet,
    fs::{File, OpenOptions},
    io::{Read, Seek, SeekFrom, Write},
    path::PathBuf,
    sync::Mutex,
};
use tempfile::NamedTempFile;

const COUNT: usize = 128;
const TOTAL: u64 = i64::MAX as u64;
const CHUNK: u32 = 256 * 1024;
const INVALID: ClipboardError = ClipboardError::InvalidFiles;

fn validate(files: &[FileDescriptor]) -> Result<(), ClipboardError> {
    if files.is_empty() || files.len() > COUNT {
        return Err(INVALID);
    }
    let mut names = HashSet::new();
    let mut remaining = TOTAL;
    for file in files {
        let name = &file.name;
        if name.is_empty()
            || name.ends_with(['.', ' '])
            || name.contains(['/', '\\', ':', '*', '?', '"', '<', '>', '|'])
            || name.chars().any(char::is_control)
            || name.encode_utf16().count() > 255
            || ironrdp::cliprdr::is_windows_device_name(name)
            || !names.insert(name.to_lowercase())
            || file.relative_path.is_some()
            || file
                .attributes
                .is_some_and(|a| a.contains(ClipboardFileAttributes::DIRECTORY))
        {
            return Err(INVALID);
        }
        remaining = remaining
            .checked_sub(file.file_size.unwrap_or_default())
            .ok_or(INVALID)?;
    }
    Ok(())
}

pub(super) fn check_size(size: u64, huge: bool) -> Result<(), ClipboardError> {
    if size > TOTAL || (!huge && size > i32::MAX as u64) {
        return Err(ClipboardError::FileTooLarge);
    }
    Ok(())
}

pub struct Upload {
    files: Vec<Mutex<File>>,
    pub(super) descriptors: Vec<FileDescriptor>,
}

impl Upload {
    pub fn open(paths: &[PathBuf]) -> Result<Self, ClipboardError> {
        if paths.len() > COUNT {
            return Err(INVALID);
        }
        let mut files = Vec::new();
        let mut descriptors = Vec::new();
        for path in paths {
            let name = path.file_name().and_then(|s| s.to_str()).ok_or(INVALID)?;
            if !path.symlink_metadata().is_ok_and(|m| m.is_file()) {
                return Err(INVALID);
            }
            let mut options = OpenOptions::new();
            options.read(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
            }
            let file = options.open(path).map_err(|_| INVALID)?;
            let metadata = file.metadata().map_err(|_| INVALID)?;
            if !metadata.is_file() {
                return Err(INVALID);
            }
            descriptors.push(
                FileDescriptor::new(name)
                    .with_attributes(ClipboardFileAttributes::NORMAL)
                    .with_file_size(metadata.len()),
            );
            files.push(Mutex::new(file));
        }
        validate(&descriptors)?;
        Ok(Self { files, descriptors })
    }

    pub(super) fn read(&self, req: &FileContentsRequest) -> Option<OwnedFileContentsResponse> {
        let index = usize::try_from(req.index).ok()?;
        let size = self.descriptors.get(index)?.file_size?;
        if req.flags == FileContentsFlags::SIZE && req.position == 0 && req.requested_size == 8 {
            return Some(FileContentsResponse::new_size_response(req.stream_id, size));
        }
        if req.flags != FileContentsFlags::RANGE || req.requested_size == 0 {
            return None;
        }
        let count = size
            .checked_sub(req.position)?
            .min(req.requested_size.into());
        if count > MAX_SVC_MESSAGE_SIZE as u64 {
            return None;
        }
        let mut file = self.files.get(index)?.lock().ok()?;
        file.seek(SeekFrom::Start(req.position)).ok()?;
        let mut data = vec![0; count as usize];
        file.read_exact(&mut data).ok()?;
        Some(FileContentsResponse::new_data_response(req.stream_id, data))
    }
}

/// Created by a local drop receiver, never from a wire path. Dropping a
/// queued or active target resolves its native callback as cancelled.
pub struct DownloadTarget {
    index: usize,
    path: PathBuf,
    completion: Option<Box<dyn FnOnce(bool) + Send + Sync>>,
}

impl DownloadTarget {
    pub fn new(
        index: usize,
        path: PathBuf,
        completion: impl FnOnce(bool) + Send + Sync + 'static,
    ) -> Self {
        Self {
            index,
            path,
            completion: Some(Box::new(completion)),
        }
    }
    fn complete(mut self) {
        if let Some(finish) = self.completion.take() {
            finish(true);
        }
    }
}

impl Drop for DownloadTarget {
    fn drop(&mut self) {
        if let Some(finish) = self.completion.take() {
            finish(false);
        }
    }
}

pub(super) struct Download {
    sizes: Vec<Option<u64>>,
    huge: bool,
    done: Vec<bool>,
    target: Option<DownloadTarget>,
    current: Option<NamedTempFile>,
    offset: u64,
    pub(super) written: u64,
}

impl Download {
    pub(super) fn new(files: &[FileDescriptor], huge: bool) -> Result<Self, ClipboardError> {
        validate(files)?;
        for size in files.iter().filter_map(|file| file.file_size) {
            check_size(size, huge)?;
        }
        Ok(Self {
            sizes: files.iter().map(|f| f.file_size).collect(),
            huge,
            done: vec![false; files.len()],
            target: None,
            current: None,
            offset: 0,
            written: 0,
        })
    }

    pub(super) fn total(&self) -> Option<u64> {
        self.sizes
            .iter()
            .try_fold(0u64, |n, size| n.checked_add((*size)?))
    }

    pub(super) fn finished(&self) -> bool {
        self.done.iter().all(|done| *done)
    }

    pub(super) fn select(&mut self, target: DownloadTarget) -> Result<(), ClipboardError> {
        if self.target.is_some()
            || self.done.get(target.index) != Some(&false)
            || !target.path.is_absolute()
        {
            return Err(INVALID);
        }
        self.target = Some(target);
        self.offset = 0;
        Ok(())
    }

    pub(super) fn next(
        &mut self,
        stream_id: u32,
        authorized: impl Fn() -> bool,
    ) -> Result<Option<FileContentsRequest>, ClipboardError> {
        let Some(target) = &self.target else {
            return Ok(None);
        };
        if !authorized() {
            return Err(ClipboardError::Unavailable);
        }
        let index = target.index;
        let (flags, requested_size) = if let Some(size) = self.sizes[index] {
            if self.current.is_none() {
                if target
                    .path
                    .try_exists()
                    .map_err(|_| ClipboardError::FileIo)?
                {
                    return Err(ClipboardError::Exists);
                }
                let parent = target.path.parent().ok_or(INVALID)?;
                // Capacity can change, and some network volumes cannot report it.
                // Still check every write, including the final sync.
                if fs2::available_space(parent).is_ok_and(|free| free < size - self.offset) {
                    return Err(ClipboardError::NoSpace);
                }
                self.current = Some(
                    tempfile::Builder::new()
                        .prefix(".miaominal-")
                        .suffix(".part")
                        .tempfile_in(parent)
                        .map_err(|_| ClipboardError::FileIo)?,
                );
            }
            if self.offset == size {
                let file = self.current.take().ok_or(INVALID)?;
                file.as_file()
                    .sync_all()
                    .map_err(|_| ClipboardError::FileIo)?;
                if !authorized() {
                    return Err(ClipboardError::Unavailable);
                }
                // Same directory, no second copy and no clobber if another
                // process created the chosen name during the transfer.
                file.persist_noclobber(&target.path).map_err(|e| {
                    if e.error.kind() == std::io::ErrorKind::AlreadyExists {
                        ClipboardError::Exists
                    } else {
                        ClipboardError::FileIo
                    }
                })?;
                self.done[index] = true;
                self.target.take().ok_or(INVALID)?.complete();
                return Ok(None);
            }
            (
                FileContentsFlags::RANGE,
                (size - self.offset).min(CHUNK.into()) as u32,
            )
        } else {
            (FileContentsFlags::SIZE, 8)
        };
        Ok(Some(FileContentsRequest {
            stream_id,
            index: index as i32,
            flags,
            position: self.offset,
            requested_size,
            data_id: None,
        }))
    }

    pub(super) fn append(
        &mut self,
        req: &FileContentsRequest,
        data: &[u8],
    ) -> Result<(), ClipboardError> {
        let index = self.target.as_ref().ok_or(INVALID)?.index;
        if data.is_empty()
            || data.len() > req.requested_size as usize
            || req.index != index as i32
            || self.offset != req.position
        {
            return Err(INVALID);
        }
        if req.flags == FileContentsFlags::SIZE {
            let size = u64::from_le_bytes(data.try_into().map_err(|_| INVALID)?);
            check_size(size, self.huge)?;
            self.sizes[index] = Some(size);
            self.sizes
                .iter()
                .flatten()
                .try_fold(TOTAL, |n, s| n.checked_sub(*s))
                .ok_or(INVALID)?;
        } else {
            self.current
                .as_mut()
                .ok_or(INVALID)?
                .write_all(data)
                .map_err(|_| ClipboardError::FileIo)?;
            self.offset += data.len() as u64;
            self.written += data.len() as u64;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_multiple_files_in_chunks_including_unknown_and_zero_sizes() {
        let source = tempfile::tempdir().unwrap();
        let paths = [
            source.path().join("测试.bin"),
            source.path().join("empty.txt"),
        ];
        let bytes = vec![0x89; CHUNK as usize * 2 + 7];
        std::fs::write(&paths[0], &bytes).unwrap();
        std::fs::write(&paths[1], []).unwrap();
        let upload = Upload::open(&paths).unwrap();
        let mut descriptors = upload.descriptors.clone();
        descriptors[0].file_size = None;
        let dest = tempfile::tempdir().unwrap();
        let mut download = Download::new(&descriptors, true).unwrap();
        assert!(download.next(0, || true).unwrap().is_none());
        assert_eq!(dest.path().read_dir().unwrap().count(), 0);
        let mut id = 0;
        for index in [1, 0] {
            let path = dest.path().join(&descriptors[index].name);
            download
                .select(DownloadTarget::new(index, path, |ok| assert!(ok)))
                .unwrap();
            while let Some(req) = download.next(id, || true).unwrap() {
                let response = upload.read(&req).unwrap();
                download.append(&req, response.data()).unwrap();
                id += 1;
            }
        }
        assert!(download.finished());
        assert_eq!(id, 4);
        assert_eq!(std::fs::read(dest.path().join("测试.bin")).unwrap(), bytes);
        assert_eq!(
            std::fs::metadata(dest.path().join("empty.txt"))
                .unwrap()
                .len(),
            0
        );
    }

    #[test]
    fn cancellation_and_conflicts_do_not_publish_partial_files() {
        for conflict in [false, true] {
            let root = tempfile::tempdir().unwrap();
            let path = root.path().join("file");
            let mut download =
                Download::new(&[FileDescriptor::new("file").with_file_size(3)], true).unwrap();
            let (tx, rx) = std::sync::mpsc::channel();
            download
                .select(DownloadTarget::new(0, path.clone(), move |ok| {
                    tx.send(ok).unwrap()
                }))
                .unwrap();
            let req = download.next(0, || true).unwrap().unwrap();
            assert!(!path.exists());
            download.append(&req, b"new").unwrap();
            if conflict {
                std::fs::write(&path, b"old").unwrap();
            }
            assert_eq!(
                download.next(1, || conflict).unwrap_err(),
                if conflict {
                    ClipboardError::Exists
                } else {
                    ClipboardError::Unavailable
                }
            );
            drop(download);
            assert!(!rx.recv().unwrap());
            assert_eq!(
                root.path().read_dir().unwrap().count(),
                usize::from(conflict)
            );
            if conflict {
                assert_eq!(std::fs::read(path).unwrap(), b"old");
            }
        }
    }

    #[test]
    fn insufficient_space_stops_before_the_first_range_or_partial_file() {
        let root = tempfile::tempdir().unwrap();
        let mut download =
            Download::new(&[FileDescriptor::new("large").with_file_size(TOTAL)], true).unwrap();
        download
            .select(DownloadTarget::new(0, root.path().join("large"), |ok| {
                assert!(!ok)
            }))
            .unwrap();
        assert_eq!(
            download.next(0, || true).unwrap_err(),
            ClipboardError::NoSpace
        );
        assert_eq!(root.path().read_dir().unwrap().count(), 0);
    }

    #[test]
    fn huge_file_requests_keep_64_bit_offsets_without_allocating_the_file() {
        let files = [FileDescriptor::new("large").with_file_size((1u64 << 33) + 17)];
        assert!(matches!(
            Download::new(&files, false),
            Err(ClipboardError::FileTooLarge)
        ));
        let mut download = Download::new(&files, true).unwrap();
        let root = tempfile::tempdir().unwrap();
        download
            .select(DownloadTarget::new(0, root.path().join("large"), |_| {}))
            .unwrap();
        download.offset = 1u64 << 33;
        let req = download.next(9, || true).unwrap().unwrap();
        assert_eq!(req.position, 1u64 << 33);
        assert_eq!(req.requested_size, 17);
    }

    #[test]
    fn rejects_unsafe_or_oversized_offers_and_incomplete_data() {
        for name in [
            "", "..", "../x", "a\\b", "C:foo", "a:stream", "nul.txt", "foo.",
        ] {
            assert!(validate(&[FileDescriptor::new(name)]).is_err());
        }
        assert!(validate(&[FileDescriptor::new("a"), FileDescriptor::new("A")]).is_err());
        assert!(validate(&[FileDescriptor::new("a").with_file_size(TOTAL + 1)]).is_err());
        assert!(validate(&[FileDescriptor::new("a").with_relative_path("nested")]).is_err());
        assert!(
            validate(&[
                FileDescriptor::new("d").with_attributes(ClipboardFileAttributes::DIRECTORY)
            ])
            .is_err()
        );
        let root = tempfile::tempdir().unwrap();
        let mut download =
            Download::new(&[FileDescriptor::new("a").with_file_size(2)], true).unwrap();
        download
            .select(DownloadTarget::new(0, root.path().join("a"), |_| {}))
            .unwrap();
        let request = download.next(0, || true).unwrap().unwrap();
        assert!(download.append(&request, &[]).is_err());
        assert!(download.append(&request, &[1, 2, 3]).is_err());
        download.append(&request, &[1]).unwrap();
        assert_eq!(download.next(1, || true).unwrap().unwrap().position, 1);
    }

    #[test]
    fn only_dropped_regular_files_and_valid_ranges_are_readable() {
        let root = tempfile::tempdir().unwrap();
        assert!(Upload::open(&[root.path().to_owned()]).is_err());
        let path = root.path().join("sample");
        std::fs::write(&path, b"abc").unwrap();
        #[cfg(unix)]
        {
            let link = root.path().join("link");
            std::os::unix::fs::symlink(&path, &link).unwrap();
            assert!(Upload::open(&[link]).is_err());
        }
        let files = Upload::open(&[path]).unwrap();
        let mut req = FileContentsRequest {
            stream_id: 3,
            index: 0,
            flags: FileContentsFlags::RANGE,
            position: 1,
            requested_size: 1024,
            data_id: None,
        };
        assert_eq!(files.read(&req).unwrap().data(), b"bc");
        req.position = u64::MAX;
        assert!(files.read(&req).is_none());
        req.index = 1;
        req.position = 0;
        assert!(files.read(&req).is_none());
    }
}
