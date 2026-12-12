//! Publish already-verified files with no replacement. Each link is atomic, not the
//! whole pair; a failure rolls back only links this operation actually created.
use crate::Cancel;
use anyhow::{anyhow, bail, ensure, Result};
#[cfg(unix)]
use rustix::fs::{self as rx, AtFlags, OFlags};
#[cfg(unix)]
use std::os::unix::fs::MetadataExt;
use std::{
    fs::{self, File},
    io,
    path::{Path, PathBuf},
};

pub(super) struct Destination {
    path: PathBuf,
    #[cfg(unix)]
    handle: File,
}
impl Destination {
    pub(super) fn open(root: &Path, name: &str) -> Result<Self> {
        let path = root.join(name);
        match fs::create_dir(&path) {
            Ok(()) => {}
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(output_error(e)),
        }
        ensure!(
            fs::symlink_metadata(&path)?.is_dir(),
            "拒绝使用符号链接或非目录输出位置"
        );
        #[cfg(unix)]
        let handle = File::from(
            rx::open(
                &path,
                OFlags::RDONLY | OFlags::CLOEXEC | OFlags::DIRECTORY | OFlags::NOFOLLOW,
                rx::Mode::empty(),
            )
            .map_err(|e| output_error(e.into()))?,
        );
        Ok(Self {
            path,
            #[cfg(unix)]
            handle,
        })
    }
    fn check(&self) -> Result<()> {
        let meta = fs::symlink_metadata(&self.path)?;
        ensure!(meta.is_dir(), "拒绝使用符号链接或非目录输出位置");
        #[cfg(unix)]
        {
            let held = self.handle.metadata()?;
            ensure!(
                held.dev() == meta.dev() && held.ino() == meta.ino(),
                "输出目录发生变化，已停止提交"
            );
        }
        Ok(())
    }
    fn link(&self, src: &Path, name: &str) -> io::Result<()> {
        #[cfg(unix)]
        return rx::linkat(rx::CWD, src, &self.handle, name, AtFlags::empty()).map_err(Into::into);
        #[cfg(not(unix))]
        fs::hard_link(src, self.path.join(name))
    }
    fn rollback(&self, src: &Path, name: &str) -> Result<()> {
        #[cfg(unix)]
        {
            let original = src.metadata()?;
            let dest = rx::statat(&self.handle, name, AtFlags::SYMLINK_NOFOLLOW)?;
            ensure!(
                i128::from(dest.st_dev) == i128::from(original.dev())
                    && i128::from(dest.st_ino) == i128::from(original.ino()),
                "目标已被更换"
            );
            rx::unlinkat(&self.handle, name, AtFlags::empty())?;
        }
        #[cfg(not(unix))]
        {
            let _ = src;
            self.check()?;
            fs::remove_file(self.path.join(name))?;
        }
        Ok(())
    }
}
pub(super) fn output_error(e: io::Error) -> anyhow::Error {
    match e.kind() {
        io::ErrorKind::StorageFull => anyhow!("输出磁盘空间不足"),
        io::ErrorKind::PermissionDenied | io::ErrorKind::ReadOnlyFilesystem => {
            anyhow!("输出目录不可写，请检查权限和只读挂载")
        }
        io::ErrorKind::CrossesDevices | io::ErrorKind::Unsupported => {
            anyhow!("请使用同一文件系统内支持硬链接的目录")
        }
        _ => anyhow!("写入输出失败：{e}"),
    }
}
pub(super) fn space(file: &File, remaining: u64) -> Result<()> {
    #[cfg(unix)]
    if let Ok(fs) = rx::fstatvfs(file) {
        let free = u128::from(fs.f_bavail) * u128::from(fs.f_frsize);
        ensure!(
            fs.f_frsize == 0 || u128::from(remaining) <= free,
            "输出磁盘空间不足"
        );
    }
    #[cfg(not(unix))]
    let _ = (file, remaining);
    Ok(())
}
pub(super) type Staged<'a> = (&'a Path, Destination, &'static str);

pub(super) fn publish(files: &[Staged<'_>], name: &str, stop: &Cancel) -> Result<Vec<PathBuf>> {
    for (src, dir, _) in files {
        stop.check()?;
        dir.check()?;
        let file = File::open(src)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            file.set_permissions(fs::Permissions::from_mode(0o600))
                .map_err(output_error)?;
        }
        file.sync_all().map_err(output_error)?;
    }
    // Keep MP3 and MKV suffixes paired even if only one of them already exists.
    for i in 0..10_000 {
        let stem = if i == 0 {
            name.to_string()
        } else {
            format!("{name} ({i})")
        };
        let mut made = Vec::new();
        let result: Result<bool> = (|| {
            for (src, dir, ext) in files {
                stop.check()?;
                dir.check()?;
                let file = format!("{stem}.{ext}");
                match dir.link(src, &file) {
                    Ok(()) => made.push((*src, dir, file)),
                    Err(e) if e.kind() == io::ErrorKind::AlreadyExists => return Ok(false),
                    Err(e) => return Err(output_error(e)),
                }
            }
            for (_, dir, _) in &made {
                dir.check()?;
                #[cfg(target_os = "linux")]
                dir.handle.sync_all().map_err(output_error)?;
            }
            stop.check()?;
            Ok(true)
        })();
        if matches!(result, Ok(true)) {
            return Ok(made
                .into_iter()
                .map(|(_, dir, file)| dir.path.join(file))
                .collect());
        }
        let mut rollback_failed = false;
        for (src, dir, file) in made.into_iter().rev() {
            rollback_failed |= dir.rollback(src, &file).is_err();
        }
        ensure!(
            !rollback_failed,
            "提交中断且无法完整回滚，请手动检查输出目录"
        );
        result?;
    }
    bail!("同名文件过多")
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn paired_collisions_and_second_link_failure_do_not_damage_previous_files() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let a = root.join("staged-a");
        let v = root.join("staged-v");
        fs::write(&a, b"new audio").unwrap();
        fs::write(&v, b"new video").unwrap();
        let audio = Destination::open(root, "Audio").unwrap();
        let video = Destination::open(root, "Video").unwrap();
        let old = video.path.join("demo.mkv");
        fs::write(&old, b"original").unwrap();
        let files: Vec<Staged<'_>> = vec![(&a, audio, "mp3"), (&v, video, "mkv")];
        let paths = publish(&files, "demo", &Cancel::default()).unwrap();
        assert_eq!(
            paths,
            [
                root.join("Audio/demo (1).mp3"),
                root.join("Video/demo (1).mkv")
            ]
        );
        assert_eq!(fs::read(&old).unwrap(), b"original");
        assert!(!root.join("Audio/demo.mp3").exists());
        let bad: Vec<Staged<'_>> = vec![
            (&a, Destination::open(root, "Audio").unwrap(), "mp3"),
            (&v, Destination::open(root, "Video").unwrap(), "/invalid"),
        ];
        assert!(publish(&bad, "fail", &Cancel::default()).is_err());
        assert!(!root.join("Audio/fail.mp3").exists());
    }
    #[cfg(unix)]
    #[test]
    fn directory_swapped_after_validation_does_not_redirect_commit() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let d = Destination::open(root, "Audio").unwrap();
        let old = root.join("old");
        fs::rename(&d.path, &old).unwrap();
        std::os::unix::fs::symlink(&old, &d.path).unwrap();
        let file = root.join("staged");
        fs::write(&file, b"v").unwrap();
        assert!(publish(&[(&file, d, "mp3")], "demo", &Cancel::default()).is_err());
        assert_eq!(fs::read_dir(old).unwrap().count(), 0);
    }
}
