//! donut-sftp against OpenSSH's own sftp-server over stdio (real SFTP semantics, no SSH).

use std::process::Stdio;

use donut_sftp::{Sftp, SftpError};
use tokio::process::Command;

fn server_path() -> Option<&'static str> {
    ["/usr/libexec/sftp-server", "/usr/lib/openssh/sftp-server", "/usr/lib/ssh/sftp-server"]
        .into_iter()
        .find(|p| std::path::Path::new(p).exists())
}

async fn connect(root: &std::path::Path) -> Option<(Sftp, tokio::process::Child)> {
    let mut child = Command::new(server_path()?)
        .args(["-d", root.to_str().unwrap()])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .ok()?;
    let stream = tokio::io::join(child.stdout.take().unwrap(), child.stdin.take().unwrap());
    Some((Sftp::over_stream(stream).await.unwrap(), child))
}

fn tempdir(tag: &str) -> std::path::PathBuf {
    let d = std::env::temp_dir().join(format!("donut-sftp-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d.canonicalize().unwrap()
}

#[tokio::test]
async fn browse_edit_and_organise() {
    let root = tempdir("main");
    std::fs::create_dir(root.join("src")).unwrap();
    std::fs::write(root.join("README.md"), "hello\n").unwrap();
    std::fs::write(root.join("b.txt"), "b").unwrap();
    let Some((sftp, _child)) = connect(&root).await else { eprintln!("no sftp-server; skipping"); return };

    let home = sftp.home().await.unwrap();
    assert_eq!(home, root.to_str().unwrap(), "-d sets the starting directory");

    let names: Vec<String> = sftp.list(&home).await.unwrap().into_iter().map(|e| e.name).collect();
    assert_eq!(names, ["src", "b.txt", "README.md"], "folders first, then case-insensitive names");

    let readme = format!("{home}/README.md");
    assert_eq!(sftp.read(&readme, 1024).await.unwrap(), b"hello\n");
    assert!(matches!(sftp.read(&readme, 3).await, Err(SftpError::TooLarge { size: 6, .. })));

    // Atomic overwrite keeps the mode and leaves no temp file behind.
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(root.join("README.md"), std::fs::Permissions::from_mode(0o640)).unwrap();
    sftp.write_atomic(&readme, b"edited on the phone\n").await.unwrap();
    assert_eq!(std::fs::read_to_string(root.join("README.md")).unwrap(), "edited on the phone\n");
    assert_eq!(std::fs::metadata(root.join("README.md")).unwrap().permissions().mode() & 0o777, 0o640);
    assert!(!std::fs::read_dir(&root).unwrap().any(|e| e.unwrap().file_name().to_string_lossy().contains(".donut-")));

    // New file, mkdir, rename, delete.
    sftp.write_atomic(&format!("{home}/new.txt"), b"x").await.unwrap();
    sftp.mkdir(&format!("{home}/docs")).await.unwrap();
    sftp.rename(&format!("{home}/new.txt"), &format!("{home}/docs/new.txt")).await.unwrap();
    assert!(root.join("docs/new.txt").exists());
    sftp.remove(&format!("{home}/docs/new.txt")).await.unwrap();
    sftp.remove(&format!("{home}/docs")).await.unwrap();
    assert!(!root.join("docs").exists());

    std::fs::write(root.join("log.txt"), "line1\nline2\nline3\n").unwrap();
    let (tail, truncated) = sftp.read_tail(&format!("{home}/log.txt"), 8).await.unwrap();
    assert_eq!((tail.as_slice(), truncated), (&b"2\nline3\n"[..], true));
    let (all, truncated) = sftp.read_tail(&format!("{home}/log.txt"), 1000).await.unwrap();
    assert_eq!((all.len(), truncated), (18, false));

    // Saving keeps 0600 files private and writes through symlinks without replacing them.
    std::fs::write(root.join("secret.env"), "A=1\n").unwrap();
    std::fs::set_permissions(root.join("secret.env"), std::fs::Permissions::from_mode(0o600)).unwrap();
    std::os::unix::fs::symlink(root.join("secret.env"), root.join("link.env")).unwrap();
    sftp.write_atomic(&format!("{home}/link.env"), b"A=2\n").await.unwrap();
    assert!(std::fs::symlink_metadata(root.join("link.env")).unwrap().file_type().is_symlink(), "link kept");
    assert_eq!(std::fs::read_to_string(root.join("secret.env")).unwrap(), "A=2\n");
    assert_eq!(std::fs::metadata(root.join("secret.env")).unwrap().permissions().mode() & 0o777, 0o600);
    sftp.write_atomic(&format!("{home}/fresh.txt"), b"x").await.unwrap();
    assert_eq!(std::fs::metadata(root.join("fresh.txt")).unwrap().permissions().mode() & 0o777, 0o600, "new files are private");

    // Non-regular files are refused rather than read without bound.
    assert!(sftp.read(&format!("{home}/src"), 1024).await.is_err());

    let st = sftp.stat(&format!("{home}/src")).await.unwrap();
    assert!(st.is_dir);
    std::fs::remove_dir_all(&root).ok();
}
