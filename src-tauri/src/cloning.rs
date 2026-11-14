//! Whole-device cloning runs only in an explicitly elevated helper process.
//! No tests or discovery operations open a device for writing.
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File, OpenOptions},
    io::{BufRead, BufReader, Read, Seek, SeekFrom, Write},
    net::{TcpListener, TcpStream},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    time::{Duration, Instant},
};

#[derive(Clone, Default, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Device {
    pub id: String,
    pub label: String,
    pub serial: String,
    pub size: u64,
    pub external: bool,
    pub system: bool,
    pub read_only: bool,
    pub mounted: Vec<String>,
    pub volumes: Vec<String>,
    pub blocked_reason: String,
}
#[derive(Clone, Default, Serialize, Deserialize)]
pub struct Progress {
    pub status: String,
    pub phase: String,
    pub bytes: u64,
    pub total: u64,
    pub source: String,
    pub destination: String,
    pub message: String,
}
#[derive(Serialize)]
pub struct Scan {
    pub token: String,
    pub devices: Vec<Device>,
}
#[derive(Serialize, Deserialize)]
struct Request {
    source: Device,
    destination: Device,
    protected_root: Option<String>,
    port: u16,
    secret: String,
}
#[derive(Serialize, Deserialize)]
struct Event {
    secret: String,
    progress: Progress,
}
struct Offered {
    token: String,
    devices: Vec<Device>,
    at: Instant,
}
#[derive(Clone, Default)]
pub struct Cloner {
    progress: Arc<Mutex<Progress>>,
    offer: Arc<Mutex<Option<Offered>>>,
    cancel: Arc<AtomicBool>,
}
fn command(program: &str, args: &[&str]) -> Result<String, String> {
    #[cfg(target_os = "linux")]
    let executable = match program {
        "lsblk" => {
            if Path::new("/usr/bin/lsblk").exists() {
                "/usr/bin/lsblk"
            } else {
                "/bin/lsblk"
            }
        }
        "umount" => {
            if Path::new("/usr/bin/umount").exists() {
                "/usr/bin/umount"
            } else {
                "/bin/umount"
            }
        }
        _ => return Err("Unrecognized native disk utility".into()),
    };
    #[cfg(target_os = "macos")]
    let executable = PathBuf::from(program);
    #[cfg(target_os = "windows")]
    let executable = powershell()?;
    let mut command = Command::new(executable);
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x08000000);
    }
    let output = command
        .args(args)
        .output()
        .map_err(|e| format!("{program}: {e}"))?;
    if !output.status.success() {
        return Err(String::from_utf8_lossy(&output.stderr).trim().to_string());
    }
    String::from_utf8(output.stdout).map_err(|e| e.to_string())
}
#[cfg(target_os = "windows")]
fn powershell() -> Result<PathBuf, String> {
    #[link(name = "kernel32")]
    extern "system" {
        fn GetSystemDirectoryW(buffer: *mut u16, size: u32) -> u32;
    }
    let mut buffer = vec![0u16; 32768];
    let size = unsafe { GetSystemDirectoryW(buffer.as_mut_ptr(), buffer.len() as u32) };
    if size == 0 || size as usize >= buffer.len() {
        return Err(std::io::Error::last_os_error().to_string());
    }
    Ok(
        PathBuf::from(String::from_utf16_lossy(&buffer[..size as usize]))
            .join("WindowsPowerShell/v1.0/powershell.exe"),
    )
}
#[cfg(target_os = "linux")]
fn bool_value(value: &Value) -> bool {
    value
        .as_bool()
        .unwrap_or_else(|| value.as_u64().unwrap_or(0) != 0)
}
fn critical(mount: &str) -> bool {
    [
        "/",
        "/boot",
        "/boot/efi",
        "/boot/firmware",
        "/home",
        "/usr",
        "/var",
        "/run",
        "/System/Volumes/Data",
    ]
    .contains(&mount)
}
fn protect(devices: &mut [Device]) {
    let mut executables = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        executables.push(exe);
    }
    #[cfg(target_os = "linux")]
    if let Some(image) = std::env::var_os("APPIMAGE") {
        if let Ok(image) = fs::canonicalize(image) {
            executables.push(image);
        }
    }
    for disk in devices {
        if disk.mounted.iter().any(|m| critical(m)) {
            disk.system = true;
        }
        let holds_app = executables.iter().any(|path| {
            disk.mounted
                .iter()
                .any(|m| !m.is_empty() && path.starts_with(m))
        });
        disk.blocked_reason = if disk.system {
            "System disk is protected"
        } else if !disk.external {
            "Only external physical disks can be cloned"
        } else if disk.size == 0 {
            "Disk capacity is unknown"
        } else if holds_app {
            "Move this app onto the computer before cloning this drive"
        } else {
            ""
        }
        .into();
    }
}
#[cfg(target_os = "linux")]
pub fn devices() -> Result<Vec<Device>, String> {
    let json = command(
        "lsblk",
        &[
            "--json",
            "--bytes",
            "-o",
            "PATH,TYPE,SIZE,RM,HOTPLUG,TRAN,MODEL,SERIAL,RO,MOUNTPOINTS",
        ],
    )?;
    let value: Value = serde_json::from_str(&json).map_err(|e| e.to_string())?;
    fn mounts(value: &Value, result: &mut Vec<String>) {
        if let Some(paths) = value["mountpoints"].as_array() {
            result.extend(
                paths
                    .iter()
                    .filter_map(Value::as_str)
                    .filter(|s| !s.is_empty() && *s != "[SWAP]")
                    .map(str::to_owned),
            );
        }
        if let Some(children) = value["children"].as_array() {
            for child in children {
                mounts(child, result);
            }
        }
    }
    let mut result = Vec::new();
    for node in value["blockdevices"]
        .as_array()
        .ok_or("Invalid lsblk response")?
    {
        if node["type"] != "disk" {
            continue;
        }
        let mut mounted = Vec::new();
        mounts(node, &mut mounted);
        result.push(Device {
            id: node["path"].as_str().unwrap_or("").into(),
            label: node["model"]
                .as_str()
                .unwrap_or("External disk")
                .trim()
                .into(),
            serial: node["serial"].as_str().unwrap_or("").into(),
            size: node["size"]
                .as_u64()
                .or_else(|| node["size"].as_str().and_then(|s| s.parse().ok()))
                .unwrap_or(0),
            external: bool_value(&node["rm"])
                || ["usb", "mmc"].contains(&node["tran"].as_str().unwrap_or("")),
            system: false,
            read_only: bool_value(&node["ro"]),
            mounted,
            ..Device::default()
        });
    }
    protect(&mut result);
    if !result.iter().any(|d| d.system) {
        for disk in &mut result {
            disk.system = true;
            disk.blocked_reason =
                "Cannot identify the running system disk; cloning is disabled".into();
        }
    }
    Ok(result)
}
#[cfg(target_os = "macos")]
pub fn devices() -> Result<Vec<Device>, String> {
    let output = Command::new("/usr/sbin/diskutil")
        .args(["list", "-plist", "physical"])
        .output()
        .map_err(|e| e.to_string())?;
    if !output.status.success() {
        return Err(String::from_utf8_lossy(&output.stderr).into());
    }
    let value: Value = plist::from_bytes(&output.stdout).map_err(|e| e.to_string())?;
    let boot = Command::new("/usr/sbin/diskutil")
        .args(["info", "-plist", "/"])
        .output()
        .map_err(|e| e.to_string())?;
    let boot: Value = plist::from_bytes(&boot.stdout).map_err(|e| e.to_string())?;
    let mut system_ids = Vec::new();
    if let Some(id) = boot["ParentWholeDisk"].as_str() {
        system_ids.push(format!("/dev/{id}"));
    }
    if let Ok(apfs) = Command::new("/usr/sbin/diskutil")
        .args(["apfs", "list", "-plist"])
        .output()
    {
        if let Ok(apfs) = plist::from_bytes::<Value>(&apfs.stdout) {
            if let Some(containers) = apfs["Containers"].as_array() {
                for container in containers {
                    let boot_container = container["ContainerReference"]
                        == boot["APFSContainerReference"]
                        && !container["ContainerReference"].is_null();
                    let mounted_system = container["Volumes"].as_array().is_some_and(|volumes| {
                        volumes
                            .iter()
                            .any(|v| v["MountPoint"].as_str().is_some_and(critical))
                    });
                    if boot_container || mounted_system {
                        if let Some(stores) = container["PhysicalStores"].as_array() {
                            for store in stores {
                                if let Some(id) = store["DeviceIdentifier"].as_str() {
                                    let id =
                                        id.rsplit_once('s').map(|(disk, _)| disk).unwrap_or(id);
                                    system_ids.push(format!("/dev/{id}"));
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    fn mounts(value: &Value, paths: &mut Vec<String>) {
        if let Some(m) = value["MountPoint"].as_str() {
            paths.push(m.into());
        }
        for field in ["Partitions", "APFSVolumes"] {
            if let Some(children) = value[field].as_array() {
                for child in children {
                    mounts(child, paths);
                }
            }
        }
    }
    let mut result = Vec::new();
    for node in value["AllDisksAndPartitions"]
        .as_array()
        .ok_or("Invalid diskutil response")?
    {
        let Some(id) = node["DeviceIdentifier"].as_str() else {
            continue;
        };
        if !id.starts_with("disk") || !id[4..].bytes().all(|b| b.is_ascii_digit()) {
            continue;
        }
        let info = Command::new("/usr/sbin/diskutil")
            .args(["info", "-plist", id])
            .output()
            .map_err(|e| e.to_string())?;
        let info: Value = plist::from_bytes(&info.stdout).map_err(|e| e.to_string())?;
        let mut mounted = Vec::new();
        mounts(node, &mut mounted);
        mounts(&info, &mut mounted);
        result.push(Device {
            id: format!("/dev/{id}"),
            label: info["MediaName"].as_str().unwrap_or(id).into(),
            serial: info["DiskUUID"]
                .as_str()
                .or_else(|| info["DeviceTreePath"].as_str())
                .unwrap_or("")
                .into(),
            size: info["TotalSize"].as_u64().unwrap_or(0),
            external: info["Internal"].as_bool() == Some(false),
            system: info["Internal"].as_bool().unwrap_or(true),
            read_only: info["ReadOnlyMedia"].as_bool().unwrap_or(false),
            mounted,
            ..Device::default()
        });
    }
    for disk in &mut result {
        if system_ids.contains(&disk.id) {
            disk.system = true;
        }
    }
    if !result.iter().any(|d| system_ids.contains(&d.id)) {
        for disk in &mut result {
            disk.system = true;
        }
    }
    protect(&mut result);
    Ok(result)
}
#[cfg(target_os = "windows")]
pub fn devices() -> Result<Vec<Device>, String> {
    let script = r#"$ErrorActionPreference='Stop'; @(Get-Disk | ForEach-Object { $d=$_; $p=@(Get-Partition -DiskNumber $d.Number -ErrorAction SilentlyContinue); [pscustomobject]@{id=('PhysicalDrive'+$d.Number);label=$d.FriendlyName;serial=$d.SerialNumber;size=[uint64]$d.Size;external=([string]$d.BusType -in @('USB','SD','MMC'));system=($d.IsBoot -or $d.IsSystem);read_only=$d.IsReadOnly;mounted=@($p | Where-Object DriveLetter | ForEach-Object { [string]$_.DriveLetter+':\' });volumes=@($p | ForEach-Object AccessPaths | Where-Object { $_.StartsWith('\\?\Volume{') }) } }) | ConvertTo-Json -Depth 5 -Compress"#;
    let json = command(
        "powershell.exe",
        &["-NoProfile", "-NonInteractive", "-Command", script],
    )?;
    let value: Value = serde_json::from_str(&json).map_err(|e| e.to_string())?;
    let values = if let Some(array) = value.as_array() {
        array.clone()
    } else if value.is_object() {
        vec![value]
    } else {
        vec![]
    };
    let mut result = values
        .into_iter()
        .map(serde_json::from_value)
        .collect::<Result<Vec<Device>, _>>()
        .map_err(|e| e.to_string())?;
    protect(&mut result);
    Ok(result)
}
pub fn eligible(
    source: &Device,
    target: &Device,
    protected_root: Option<&str>,
) -> Result<(), String> {
    if source.id == target.id {
        return Err("Source and destination must be different physical disks".into());
    }
    for disk in [source, target] {
        if !disk.blocked_reason.is_empty() || !disk.external || disk.system || disk.size == 0 {
            return Err(format!("{} is protected or unavailable", disk.id));
        }
    }
    if target.read_only {
        return Err("Destination disk is read-only".into());
    }
    if target.size < source.size {
        return Err(
            "Raw clones need a destination at least as large as the entire source disk".into(),
        );
    }
    if protected_root.is_some_and(|root| {
        target
            .mounted
            .iter()
            .any(|mount| Path::new(root).starts_with(mount))
    }) {
        return Err("The selected Library content drive cannot be erased".into());
    }
    Ok(())
}
impl Cloner {
    pub fn status(&self) -> Progress {
        self.progress.lock().unwrap().clone()
    }
    pub fn busy(&self) -> bool {
        self.progress.lock().unwrap().status == "running"
    }
    pub fn scan(&self) -> Result<Scan, String> {
        if self.busy() {
            return Err("Cloning is already running".into());
        }
        let devices = devices()?;
        let random = tempfile::NamedTempFile::new().map_err(|e| e.to_string())?;
        let token = format!(
            "{:x}",
            Sha256::digest(random.path().to_string_lossy().as_bytes())
        );
        *self.offer.lock().unwrap() = Some(Offered {
            token: token.clone(),
            devices: devices.clone(),
            at: Instant::now(),
        });
        Ok(Scan { token, devices })
    }
    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::SeqCst);
    }
    pub fn start(
        &self,
        token: String,
        source: String,
        target: String,
        confirmation: String,
        protected_root: Option<String>,
        finished: impl FnOnce() + Send + 'static,
    ) -> Result<(), String> {
        if self.busy() {
            return Err("Cloning is already running".into());
        }
        let offer = self
            .offer
            .lock()
            .unwrap()
            .take()
            .ok_or("Scan disks before cloning")?;
        if token != offer.token || offer.at.elapsed() > Duration::from_secs(300) {
            return Err("Disk scan expired; scan again".into());
        }
        let source = offer
            .devices
            .iter()
            .find(|d| d.id == source)
            .ok_or("Unknown source disk")?
            .clone();
        let destination = offer
            .devices
            .iter()
            .find(|d| d.id == target)
            .ok_or("Unknown destination disk")?
            .clone();
        if confirmation != format!("ERASE {}", destination.id) {
            return Err("Type ERASE followed by the exact destination ID".into());
        }
        eligible(&source, &destination, protected_root.as_deref())?;
        let listener = TcpListener::bind(("127.0.0.1", 0)).map_err(|e| e.to_string())?;
        listener.set_nonblocking(true).map_err(|e| e.to_string())?;
        let temp = tempfile::tempdir().map_err(|e| e.to_string())?;
        let request = Request {
            source: source.clone(),
            destination: destination.clone(),
            protected_root,
            port: listener.local_addr().map_err(|e| e.to_string())?.port(),
            secret: offer.token,
        };
        let path = temp.path().join("clone-request.json");
        fs::write(
            &path,
            serde_json::to_vec(&request).map_err(|e| e.to_string())?,
        )
        .map_err(|e| e.to_string())?;
        *self.progress.lock().unwrap() = Progress {
            status: "running".into(),
            phase: "authorization".into(),
            total: source.size,
            source: source.id,
            destination: destination.id,
            message: "Waiting for administrator approval. No disk has been changed.".into(),
            ..Progress::default()
        };
        self.cancel.store(false, Ordering::SeqCst);
        let cloner = self.clone();
        std::thread::spawn(move || {
            let _temp = temp;
            let result = cloner.launch(&path, listener, &request.secret);
            if let Err(error) = result {
                let mut state = cloner.progress.lock().unwrap();
                state.status = "failed".into();
                state.message = error;
            }
            finished();
        });
        Ok(())
    }
    fn launch(&self, path: &Path, listener: TcpListener, secret: &str) -> Result<(), String> {
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        #[cfg(target_os = "linux")]
        let mut child = {
            let image = std::env::var_os("APPIMAGE")
                .map(PathBuf::from)
                .filter(|p| p.is_file());
            let mut command = Command::new(if Path::new("/usr/bin/pkexec").exists() {
                "/usr/bin/pkexec"
            } else {
                "/bin/pkexec"
            });
            command.arg(image.as_ref().unwrap_or(&exe));
            // Re-enter through AppRun so the elevated helper can find the image's
            // bundled libraries even though pkexec clears LD_LIBRARY_PATH.
            if image.is_some() {
                command.arg("--appimage-extract-and-run");
            }
            command
                .arg("--library-clone-helper")
                .arg(path)
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .map_err(|e| format!("Administrator helper needs PolicyKit/pkexec: {e}"))?
        };
        #[cfg(target_os = "macos")]
        let mut child = {
            let quote = |s: &str| format!("'{}'", s.replace('\'', "'\\''"));
            let shell = format!(
                "{} --library-clone-helper {}",
                quote(&exe.to_string_lossy()),
                quote(&path.to_string_lossy())
            );
            let script = format!(
                "do shell script {} with administrator privileges",
                serde_json::to_string(&shell).map_err(|e| e.to_string())?
            );
            Command::new("/usr/bin/osascript")
                .args(["-e", &script])
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .map_err(|e| e.to_string())?
        };
        #[cfg(target_os = "windows")]
        let mut child = {
            let quote = |s: &str| format!("'{}'", s.replace('\'', "''"));
            let args = format!("--library-clone-helper \"{}\"", path.to_string_lossy());
            let script=format!("$p=Start-Process -FilePath {} -ArgumentList {} -Verb RunAs -Wait -PassThru; exit $p.ExitCode",quote(&exe.to_string_lossy()),quote(&args));
            Command::new(powershell()?)
                .args(["-NoProfile", "-NonInteractive", "-Command", &script])
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .map_err(|e| e.to_string())?
        };
        let mut connection: Option<BufReader<TcpStream>> = None;
        let mut line = String::new();
        let mut sent_cancel = false;
        let mut authenticated = false;
        let mut exited: Option<Instant> = None;
        let deadline = Instant::now() + Duration::from_secs(300);
        loop {
            if connection.is_none() {
                match listener.accept() {
                    Ok((stream, _)) => {
                        stream
                            .set_read_timeout(Some(Duration::from_millis(100)))
                            .map_err(|e| e.to_string())?;
                        connection = Some(BufReader::new(stream));
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {}
                    Err(e) => return Err(e.to_string()),
                }
            }
            if let Some(reader) = &mut connection {
                if self.cancel.load(Ordering::SeqCst) && !sent_cancel {
                    reader
                        .get_mut()
                        .write_all(b"C")
                        .map_err(|e| e.to_string())?;
                    sent_cancel = true;
                }
                match reader.read_line(&mut line) {
                    Ok(0) => {}
                    Ok(_) => {
                        if line.ends_with('\n') {
                            let event: Event =
                                serde_json::from_str(&line).map_err(|e| e.to_string())?;
                            line.clear();
                            if event.secret != secret {
                                return Err("Unrecognized clone helper connection".into());
                            }
                            if !authenticated {
                                reader
                                    .get_mut()
                                    .write_all(b"A")
                                    .map_err(|e| e.to_string())?;
                                authenticated = true;
                            }
                            *self.progress.lock().unwrap() = event.progress;
                        }
                    }
                    Err(e)
                        if [std::io::ErrorKind::WouldBlock, std::io::ErrorKind::TimedOut]
                            .contains(&e.kind()) => {}
                    Err(e) => return Err(e.to_string()),
                }
                if line.len() > 65536 {
                    return Err("Invalid clone progress message".into());
                }
            }
            if let Some(status) = child.try_wait().map_err(|e| e.to_string())? {
                let state = self.status();
                if status.success() && state.status == "complete" {
                    return Ok(());
                }
                if state.status == "failed" || state.status == "cancelled" {
                    return Ok(());
                }
                if exited.get_or_insert_with(Instant::now).elapsed() > Duration::from_secs(3) {
                    return Err("Administrator helper exited or approval was cancelled. The destination may be incomplete if copying had started.".into());
                }
            }
            if connection.is_none() && Instant::now() > deadline {
                let _ = child.kill();
                return Err("Administrator approval timed out; scan disks again".into());
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }
}

#[cfg(target_os = "windows")]
fn unmount(disks: &[&Device]) -> Result<Vec<File>, String> {
    use std::os::windows::io::AsRawHandle;
    #[link(name = "kernel32")]
    extern "system" {
        fn DeviceIoControl(
            device: *mut std::ffi::c_void,
            code: u32,
            input: *mut std::ffi::c_void,
            input_size: u32,
            output: *mut std::ffi::c_void,
            output_size: u32,
            returned: *mut u32,
            overlapped: *mut std::ffi::c_void,
        ) -> i32;
    }
    let mut handles = Vec::new();
    for disk in disks {
        for volume in &disk.volumes {
            let file = OpenOptions::new()
                .read(true)
                .write(true)
                .open(volume.trim_end_matches('\\'))
                .map_err(|e| format!("Close programs using {volume}: {e}"))?;
            for code in [0x00090018, 0x00090020] {
                let mut returned = 0;
                let success = unsafe {
                    DeviceIoControl(
                        file.as_raw_handle(),
                        code,
                        std::ptr::null_mut(),
                        0,
                        std::ptr::null_mut(),
                        0,
                        &mut returned,
                        std::ptr::null_mut(),
                    )
                };
                if success == 0 {
                    return Err(format!(
                        "Cannot safely lock/dismount {volume}: {}",
                        std::io::Error::last_os_error()
                    ));
                }
            }
            handles.push(file);
        }
    }
    Ok(handles)
}
#[cfg(not(target_os = "windows"))]
fn unmount(disks: &[&Device]) -> Result<Vec<File>, String> {
    for disk in disks {
        #[cfg(target_os = "macos")]
        command("/usr/sbin/diskutil", &["unmountDisk", &disk.id])?;
        #[cfg(target_os = "linux")]
        {
            let mut paths = disk.mounted.clone();
            paths.sort_by_key(|p| std::cmp::Reverse(p.len()));
            paths.dedup();
            for path in paths {
                command("umount", &["--", &path])?;
            }
        }
    }
    Ok(vec![])
}
fn raw_path(disk: &Device) -> PathBuf {
    #[cfg(target_os = "windows")]
    {
        PathBuf::from(format!("\\\\.\\{}", disk.id))
    }
    #[cfg(target_os = "macos")]
    {
        PathBuf::from(disk.id.replacen("/dev/disk", "/dev/rdisk", 1))
    }
    #[cfg(target_os = "linux")]
    {
        PathBuf::from(&disk.id)
    }
}
fn copy_device(request: &Request, stream: &mut TcpStream) -> Result<(), String> {
    let fresh = devices()?;
    let source = fresh
        .iter()
        .find(|d| d.id == request.source.id)
        .ok_or("Source disk disappeared")?;
    let target = fresh
        .iter()
        .find(|d| d.id == request.destination.id)
        .ok_or("Destination disk disappeared")?;
    for (old, new) in [(&request.source, source), (&request.destination, target)] {
        if old.size != new.size || old.serial != new.serial || old.label != new.label {
            return Err("Disk identity changed; scan and confirm again".into());
        }
    }
    eligible(source, target, request.protected_root.as_deref())?;
    let _volumes = unmount(&[source, target])?;
    let after = devices()?;
    for expected in [source, target] {
        let current = after
            .iter()
            .find(|d| d.id == expected.id)
            .ok_or("Disk disappeared while unmounting")?;
        if current.system
            || !current.external
            || (current.id == target.id && current.read_only)
            || current.serial != expected.serial
            || current.size != expected.size
            || current.label != expected.label
        {
            return Err("Disk identity changed while unmounting; no clone started".into());
        }
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::FileTypeExt;
        for disk in [source, target] {
            let kind = fs::metadata(raw_path(disk))
                .map_err(|e| e.to_string())?
                .file_type();
            if !(kind.is_block_device() || cfg!(target_os = "macos") && kind.is_char_device()) {
                return Err("Clone helper only accepts real device nodes".into());
            }
        }
    }
    let mut input = File::open(raw_path(source)).map_err(|e| e.to_string())?;
    let mut output = OpenOptions::new()
        .read(true)
        .write(true)
        .open(raw_path(target))
        .map_err(|e| e.to_string())?;
    let mut progress = Progress {
        status: "running".into(),
        phase: "copying".into(),
        total: source.size,
        source: source.id.clone(),
        destination: target.id.clone(),
        message: "Keep both drives connected. Cancelling leaves an incomplete destination.".into(),
        ..Progress::default()
    };
    let emit = |stream: &mut TcpStream, progress: &Progress| -> Result<(), String> {
        let mut line = serde_json::to_vec(&Event {
            secret: request.secret.clone(),
            progress: progress.clone(),
        })
        .map_err(|e| e.to_string())?;
        line.push(b'\n');
        stream.set_nonblocking(false).map_err(|e|e.to_string())?;stream.set_write_timeout(Some(Duration::from_secs(5))).map_err(|e|e.to_string())?;stream.write_all(&line).map_err(|e| e.to_string())?;stream.set_nonblocking(true).map_err(|e|e.to_string())
    };
    let check = |stream: &mut TcpStream| -> Result<(), String> {
        let mut byte = [0];
        match stream.read(&mut byte) {
            Ok(0) => Err("Application disconnected; clone stopped".into()),
            Ok(_) => Err("Clone cancelled; destination is incomplete".into()),
            Err(e)
                if [std::io::ErrorKind::WouldBlock, std::io::ErrorKind::TimedOut]
                    .contains(&e.kind()) =>
            {
                Ok(())
            }
            Err(e) => Err(e.to_string()),
        }
    };
    stream.set_nonblocking(true).map_err(|e| e.to_string())?;
    let mut last=Instant::now();
    emit(stream,&progress)?;
    copy_and_verify(&mut input,&mut output,source.size,|phase,bytes|{
        check(stream)?;
        let changed=progress.phase!=phase;
        progress.phase=phase.into();progress.bytes=bytes;
        if changed||last.elapsed()>Duration::from_millis(500){emit(stream,&progress)?;last=Instant::now();}Ok(())
    })?;
    progress.status = "complete".into();
    progress.phase = "complete".into();
    progress.message="Clone verified. Safely eject both drives. Keep duplicate Library drives apart when booting the Library.".into();
    stream.set_nonblocking(false).map_err(|e| e.to_string())?;
    emit(stream, &progress)
}
// Accepts already-open handles. Device discovery, identity and protection checks
// remain mandatory in copy_device; tests use ordinary temporary files only.
fn copy_and_verify(input:&mut File,output:&mut File,total:u64,mut tick:impl FnMut(&str,u64)->Result<(),String>)->Result<String,String>{
    input.seek(SeekFrom::Start(0)).map_err(|e|e.to_string())?;output.seek(SeekFrom::Start(0)).map_err(|e|e.to_string())?;
    let mut buffer=vec![0u8;1024*1024];let mut sha=Sha256::new();let mut copied=0;
    tick("copying",0)?;
    while copied<total {tick("copying",copied)?;let size=buffer.len().min((total-copied)as usize);input.read_exact(&mut buffer[..size]).map_err(|e|e.to_string())?;tick("copying",copied)?;output.write_all(&buffer[..size]).map_err(|e|e.to_string())?;sha.update(&buffer[..size]);copied+=size as u64;tick("copying",copied)?;}
    output.sync_all().map_err(|e|e.to_string())?;output.seek(SeekFrom::Start(0)).map_err(|e|e.to_string())?;
    let expected=sha.finalize();let mut actual=Sha256::new();let mut verified=0;tick("verifying",0)?;
    while verified<total {tick("verifying",verified)?;let size=buffer.len().min((total-verified)as usize);output.read_exact(&mut buffer[..size]).map_err(|e|e.to_string())?;actual.update(&buffer[..size]);verified+=size as u64;tick("verifying",verified)?;}
    if expected!=actual.finalize(){return Err("Cloned drive failed SHA-256 verification".into());}Ok(format!("{expected:x}"))
}

pub fn helper(path: &Path) -> Result<(), String> {
    let metadata = fs::symlink_metadata(path).map_err(|e| e.to_string())?;
    if !metadata.is_file() || metadata.file_type().is_symlink() || metadata.len() > 65536 {
        return Err("Invalid clone request".into());
    }
    let mut bytes = Vec::new();
    File::open(path)
        .map_err(|e| e.to_string())?
        .take(65537)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() > 65536 {
        return Err("Invalid clone request length".into());
    }
    let request: Request = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
    let mut stream = TcpStream::connect(("127.0.0.1", request.port)).map_err(|e| e.to_string())?;
    stream
        .set_read_timeout(Some(Duration::from_secs(30)))
        .map_err(|e| e.to_string())?;
    let hello = Event {
        secret: request.secret.clone(),
        progress: Progress {
            status: "running".into(),
            phase: "validation".into(),
            source: request.source.id.clone(),
            destination: request.destination.id.clone(),
            total: request.source.size,
            message: "Checking disk identities and safely unmounting volumes".into(),
            ..Progress::default()
        },
    };
    let mut line = serde_json::to_vec(&hello).map_err(|e| e.to_string())?;
    line.push(b'\n');
    stream.write_all(&line).map_err(|e| e.to_string())?;
    let mut ack = [0];
    stream.read_exact(&mut ack).map_err(|e| e.to_string())?;
    if ack != *b"A" {
        return Err("Clone authorization channel was cancelled".into());
    }
    let result = copy_device(&request, &mut stream);
    if let Err(error) = &result {
        let progress = Progress {
            status: if error.starts_with("Clone cancelled") {
                "cancelled"
            } else {
                "failed"
            }
            .into(),
            message: error.clone(),
            ..Progress::default()
        };
        let mut line = serde_json::to_vec(&Event {
            secret: request.secret,
            progress,
        })
        .map_err(|e| e.to_string())?;
        line.push(b'\n');
        let _ = stream.set_nonblocking(false);
        let _ = stream.write_all(&line);
    }
    result
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn clone_bytes_are_verified_and_larger_target_is_not_truncated(){
        let mut input=tempfile::tempfile().unwrap();input.write_all(b"source bytes").unwrap();let mut output=tempfile::tempfile().unwrap();output.write_all(&[0u8;64]).unwrap();
        let digest=copy_and_verify(&mut input,&mut output,12,|_,_|Ok(())).unwrap();assert_eq!(digest,format!("{:x}",Sha256::digest(b"source bytes")));assert_eq!(output.metadata().unwrap().len(),64);output.seek(SeekFrom::Start(0)).unwrap();let mut bytes=[0;12];output.read_exact(&mut bytes).unwrap();assert_eq!(&bytes,b"source bytes");
    }
    #[test]
    fn clone_cancellation_and_readback_corruption_never_report_success(){
        let mut input=tempfile::tempfile().unwrap();input.write_all(b"source bytes").unwrap();let mut output=tempfile::NamedTempFile::new().unwrap();
        assert!(copy_and_verify(&mut input,output.as_file_mut(),12,|_,_|Err("cancelled".into())).is_err());assert_eq!(output.as_file().metadata().unwrap().len(),0);
        let path=output.path().to_path_buf();let mut changed=false;
        let error=copy_and_verify(&mut input,output.as_file_mut(),12,|phase,_|{if phase=="verifying"&&!changed{changed=true;let mut file=OpenOptions::new().write(true).open(&path).unwrap();file.write_all(b"X").unwrap();}Ok(())}).unwrap_err();assert!(error.contains("SHA-256"));
    }
    #[test]
    fn expired_and_unconfirmed_offers_never_launch_a_helper() {
        let cloner = Cloner::default();
        let source = Device {
            id: "source".into(),
            external: true,
            size: 100,
            ..Device::default()
        };
        let destination = Device {
            id: "destination".into(),
            external: true,
            size: 200,
            ..Device::default()
        };
        *cloner.offer.lock().unwrap() = Some(Offered {
            token: "token".into(),
            devices: vec![source.clone(), destination.clone()],
            at: Instant::now(),
        });
        assert!(cloner
            .start(
                "token".into(),
                "source".into(),
                "destination".into(),
                "wrong".into(),
                None,
                || panic!("helper must not launch")
            )
            .is_err());
        assert!(!cloner.busy());
        *cloner.offer.lock().unwrap() = Some(Offered {
            token: "token".into(),
            devices: vec![source, destination],
            at: Instant::now() - Duration::from_secs(301),
        });
        assert!(cloner
            .start(
                "token".into(),
                "source".into(),
                "destination".into(),
                "ERASE destination".into(),
                None,
                || panic!("helper must not launch")
            )
            .is_err());
        assert!(!cloner.busy());
    }
    #[test]
    fn clone_guards_reject_system_identical_small_and_selected_destinations() {
        let source = Device {
            id: "source".into(),
            external: true,
            size: 200,
            ..Device::default()
        };
        let target = Device {
            id: "target".into(),
            external: true,
            size: 300,
            ..Device::default()
        };
        assert!(eligible(&source, &target, None).is_ok());
        assert!(eligible(&source, &source, None).is_err());
        let mut protected = target.clone();
        protected.system = true;
        assert!(eligible(&source, &protected, None).is_err());
        protected = target.clone();
        protected.size = 100;
        assert!(eligible(&source, &protected, None).is_err());
        protected = target;
        protected.mounted.push("/media/Library_USB".into());
        assert!(eligible(&source, &protected, Some("/media/Library_USB")).is_err());
    }
}
