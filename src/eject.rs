//! [Claude] 1.0.24: Hanap's own Eject for USB sticks and disks and memory cards.
//!
//! Windows' Eject gives up at once when anything touches the drive, also when that is only the
//! virus scanner or a thumbnail for a moment, and asks "in use, continue?" without saying who.
//! This one keeps trying quietly for a few seconds. It first asks Windows to remove the whole
//! device ("Safely Remove Hardware"), which also takes the drive letter away. If that is refused
//! but the drive can be locked, nothing has a file open on it, and it is ejected like a card.
//! Discs and mounted disk images are left to Windows (shell_menu.rs).

use std::ffi::c_void;
use std::time::{Duration, Instant};

/// How long Eject keeps trying before it says the drive is in use.
const PATIENCE: Duration = Duration::from_secs(8);
const PATIENCE_FORCED: Duration = Duration::from_secs(4);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EjectError {
    /// Something still has the drive open: the programs, as far as Windows names them.
    Busy(Vec<String>),
    /// Hanap's way does not work for this device.
    UseWindows,
}

type Handle = *mut c_void;
type DevNode = u32;

#[repr(C)]
struct Guid(u32, u16, u16, [u8; 8]);

#[repr(C)]
struct PropKey(Guid, u32);

const DISK_INTERFACE: Guid = Guid(0x53f56307, 0xb6bf, 0x11d0, [0x94, 0xf2, 0x00, 0xa0, 0xc9, 0x1e, 0xfb, 0x8b]);
const INSTANCE_ID: PropKey =
    PropKey(Guid(0x78c34fc8, 0x104a, 0x4aca, [0x9e, 0xa4, 0x52, 0x4d, 0x52, 0x99, 0x6e, 0x57]), 256);

#[link(name = "kernel32")]
extern "system" {
    fn CreateFileW(
        name: *const u16, access: u32, share: u32, security: *const c_void, create: u32, flags: u32,
        template: Handle,
    ) -> Handle;
    fn DeviceIoControl(
        device: Handle, code: u32, input: *const c_void, in_size: u32, output: *mut c_void,
        out_size: u32, returned: *mut u32, overlapped: *mut c_void,
    ) -> i32;
    fn FlushFileBuffers(h: Handle) -> i32;
    fn CloseHandle(h: Handle) -> i32;
    fn GetLogicalDrives() -> u32;
}

#[link(name = "cfgmgr32")]
extern "system" {
    fn CM_Get_Device_Interface_List_SizeW(len: *mut u32, class: *const Guid, id: *const u16, flags: u32) -> u32;
    fn CM_Get_Device_Interface_ListW(
        class: *const Guid, id: *const u16, buf: *mut u16, len: u32, flags: u32,
    ) -> u32;
    fn CM_Get_Device_Interface_PropertyW(
        path: *const u16, key: *const PropKey, kind: *mut u32, buf: *mut u8, size: *mut u32, flags: u32,
    ) -> u32;
    fn CM_Locate_DevNodeW(node: *mut DevNode, id: *const u16, flags: u32) -> u32;
    fn CM_Get_Parent(parent: *mut DevNode, node: DevNode, flags: u32) -> u32;
    fn CM_Get_Child(child: *mut DevNode, node: DevNode, flags: u32) -> u32;
    fn CM_Get_Sibling(next: *mut DevNode, node: DevNode, flags: u32) -> u32;
    fn CM_Get_DevNode_Registry_PropertyW(
        node: DevNode, property: u32, kind: *mut u32, buf: *mut c_void, len: *mut u32, flags: u32,
    ) -> u32;
    fn CM_Request_Device_EjectW(
        node: DevNode, veto: *mut i32, name: *mut u16, len: u32, flags: u32,
    ) -> u32;
}

#[link(name = "ntdll")]
extern "system" {
    fn NtQueryInformationFile(h: Handle, io: *mut [usize; 2], out: *mut c_void, len: u32, class: i32) -> i32;
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// An open drive or disk that closes itself.
struct Device(Handle);

impl Device {
    const QUERY: u32 = 0;
    const READ_WRITE: u32 = 0xC000_0000;

    fn open(path: &[u16], access: u32) -> Option<Self> {
        const SHARE_READ_WRITE: u32 = 3;
        const OPEN_EXISTING: u32 = 3;
        let h = unsafe {
            CreateFileW(
                path.as_ptr(), access, SHARE_READ_WRITE, std::ptr::null(), OPEN_EXISTING, 0,
                std::ptr::null_mut(),
            )
        };
        (h as isize != -1).then_some(Self(h))
    }

    fn volume(letter: char, access: u32) -> Option<Self> {
        Self::open(&wide(&format!(r"\\.\{letter}:")), access)
    }

    fn control(&self, code: u32, input: &[u8], output: &mut [u32]) -> bool {
        let mut got = 0;
        unsafe {
            DeviceIoControl(
                self.0,
                code,
                input.as_ptr() as *const c_void,
                input.len() as u32,
                output.as_mut_ptr() as *mut c_void,
                std::mem::size_of_val(output) as u32,
                &mut got,
                std::ptr::null_mut(),
            ) != 0
        }
    }

    /// The disk's number in Windows, to match a drive letter with its device.
    fn number(&self) -> Option<(u32, u32)> {
        const IOCTL_STORAGE_GET_DEVICE_NUMBER: u32 = 0x002D_1080;
        let mut out = [0u32; 3];
        self.control(IOCTL_STORAGE_GET_DEVICE_NUMBER, &[], &mut out).then_some((out[0], out[1]))
    }
}

impl Drop for Device {
    fn drop(&mut self) {
        unsafe { CloseHandle(self.0) };
    }
}

/// True when the drive is there but holds no card or stick content any more: an empty card
/// reader, or a stick that was ejected and is still plugged in.
pub fn has_no_media(letter: char) -> bool {
    const IOCTL_STORAGE_CHECK_VERIFY2: u32 = 0x002D_0800;
    const ERROR_NOT_READY: i32 = 21;
    const ERROR_NO_MEDIA_IN_DRIVE: i32 = 1112;
    let Some(volume) = Device::volume(letter, Device::QUERY) else { return false };
    !volume.control(IOCTL_STORAGE_CHECK_VERIFY2, &[], &mut [])
        && matches!(
            std::io::Error::last_os_error().raw_os_error(),
            Some(ERROR_NOT_READY | ERROR_NO_MEDIA_IN_DRIVE)
        )
}

/// True for drives this module ejects: USB, FireWire and memory cards.
pub fn handles(root: &str) -> bool {
    const FIREWIRE: u32 = 4;
    const USB: u32 = 7;
    const SD: u32 = 12;
    const MMC: u32 = 13;
    crate::win_fs::drive_letter(root)
        .filter(|l| !crate::win_fs::is_optical(*l))
        .and_then(crate::win_fs::disk_bus)
        .is_some_and(|bus| [FIREWIRE, USB, SD, MMC].contains(&bus))
}

/// Ejects a drive and returns once it is safe to unplug. `force` cuts off programs that still
/// have files open on it.
pub fn eject(root: &str, force: bool) -> Result<(), EjectError> {
    let letter = crate::win_fs::drive_letter(root).ok_or(EjectError::UseWindows)?;
    let device = disk_node(letter).and_then(device_to_remove);
    let patience = if force { PATIENCE_FORCED } else { PATIENCE };
    eject_from(letter, device, patience, force)
}

fn eject_from(
    letter: char,
    device: Option<DevNode>,
    patience: Duration,
    force: bool,
) -> Result<(), EjectError> {
    let mut started = Instant::now();
    let mut force = force;
    // Ejecting the card under one letter would take other letters on the same disk with it.
    let alone = letters_on_same_disk(letter) == 1;
    if device.is_none() && !alone {
        return Err(EjectError::UseWindows);
    }
    let mut refused = false;
    loop {
        if force {
            cut_off(letter);
        }
        if let Some(node) = device {
            match remove_device(node) {
                Removal::Done => return Ok(()),
                Removal::Refused => refused = true,
                Removal::Impossible => {}
            }
        }
        if alone {
            match eject_media(letter) {
                Removal::Done => return Ok(()),
                Removal::Refused => refused = true,
                Removal::Impossible => {}
            }
        }
        if !refused {
            return Err(EjectError::UseWindows);
        }
        if started.elapsed() >= patience {
            let users = who_uses(letter);
            if force || !users.only_windows() {
                return Err(EjectError::Busy(users.programs));
            }
            // Nobody but Windows' own background programs, with nothing being written: they are
            // not worth a question.
            force = true;
            started = Instant::now();
        }
        std::thread::sleep(Duration::from_millis(400));
    }
}

#[derive(Debug, PartialEq)]
enum Removal {
    Done,
    /// In use; may work in a moment.
    Refused,
    /// This way does not work for this device.
    Impossible,
}

/// "Safely Remove Hardware": Windows writes everything out, checks nothing is open and lets the
/// whole device go, drive letter included.
fn remove_device(node: DevNode) -> Removal {
    const CR_SUCCESS: u32 = 0;
    const CR_REMOVE_VETOED: u32 = 0x17;
    let mut veto = 0;
    // With room for a name, Windows shows no message of its own.
    let mut name = [0u16; 260];
    let answer = unsafe { CM_Request_Device_EjectW(node, &mut veto, name.as_mut_ptr(), 260, 0) };
    match answer {
        CR_SUCCESS if veto == 0 => Removal::Done,
        CR_SUCCESS | CR_REMOVE_VETOED => Removal::Refused,
        _ => Removal::Impossible,
    }
}

/// Locks the drive, which only works when nothing has a file open on it, and ejects its media.
fn eject_media(letter: char) -> Removal {
    const FSCTL_LOCK_VOLUME: u32 = 0x0009_0018;
    const FSCTL_DISMOUNT_VOLUME: u32 = 0x0009_0020;
    const IOCTL_STORAGE_MEDIA_REMOVAL: u32 = 0x002D_4804;
    const IOCTL_STORAGE_EJECT_MEDIA: u32 = 0x002D_4808;
    let Some(volume) = Device::volume(letter, Device::READ_WRITE) else { return Removal::Impossible };
    unsafe { FlushFileBuffers(volume.0) };
    if !volume.control(FSCTL_LOCK_VOLUME, &[], &mut []) {
        return Removal::Refused;
    }
    if !volume.control(FSCTL_DISMOUNT_VOLUME, &[], &mut []) {
        return Removal::Refused;
    }
    volume.control(IOCTL_STORAGE_MEDIA_REMOVAL, &[0], &mut []);
    if volume.control(IOCTL_STORAGE_EJECT_MEDIA, &[], &mut []) {
        Removal::Done
    } else {
        Removal::Impossible
    }
}

/// Eject anyway: writes out what Windows still holds, then closes every file on the drive.
fn cut_off(letter: char) {
    const FSCTL_DISMOUNT_VOLUME: u32 = 0x0009_0020;
    if let Some(volume) = Device::volume(letter, Device::READ_WRITE) {
        unsafe { FlushFileBuffers(volume.0) };
        volume.control(FSCTL_DISMOUNT_VOLUME, &[], &mut []);
    }
}

fn letters_on_same_disk(letter: char) -> usize {
    let number = |l: char| Device::volume(l, Device::QUERY).and_then(|d| d.number());
    let Some(mine) = number(letter) else { return 0 };
    let mask = unsafe { GetLogicalDrives() };
    (0..26u8).filter(|i| mask & (1 << i) != 0 && number((b'A' + i) as char) == Some(mine)).count()
}

/// The disk a drive letter is on.
fn disk_node(letter: char) -> Option<DevNode> {
    let mine = Device::volume(letter, Device::QUERY)?.number()?;
    let mut len = 0;
    let mut list = Vec::new();
    unsafe {
        if CM_Get_Device_Interface_List_SizeW(&mut len, &DISK_INTERFACE, std::ptr::null(), 0) != 0 {
            return None;
        }
        list.resize(len as usize, 0u16);
        if CM_Get_Device_Interface_ListW(&DISK_INTERFACE, std::ptr::null(), list.as_mut_ptr(), len, 0) != 0 {
            return None;
        }
    }
    list.split(|c| *c == 0).filter(|p| !p.is_empty()).find_map(|path| {
        let path: Vec<u16> = path.iter().copied().chain(std::iter::once(0)).collect();
        if Device::open(&path, Device::QUERY)?.number()? != mine {
            return None;
        }
        let mut id = [0u16; 512];
        let mut size = std::mem::size_of_val(&id) as u32;
        let (mut kind, mut node) = (0, 0);
        unsafe {
            let found = CM_Get_Device_Interface_PropertyW(
                path.as_ptr(), &INSTANCE_ID, &mut kind, id.as_mut_ptr() as *mut u8, &mut size, 0,
            ) == 0
                && CM_Locate_DevNodeW(&mut node, id.as_ptr(), 0) == 0;
            found.then_some(node)
        }
    })
}

/// The plug-in device a disk belongs to. None when something else hangs on it too, such as a
/// card reader with several slots: ejecting one card must not remove the others.
fn device_to_remove(disk: DevNode) -> Option<DevNode> {
    const CAPABILITIES: u32 = 0x10;
    const REMOVABLE: u32 = 4;
    let mut node = disk;
    for _ in 0..3 {
        let (mut parent, mut child, mut next) = (0, 0, 0);
        unsafe {
            if CM_Get_Parent(&mut parent, node, 0) != 0
                || CM_Get_Child(&mut child, parent, 0) != 0
                || CM_Get_Sibling(&mut next, child, 0) == 0
            {
                return None;
            }
            let (mut can, mut kind, mut len) = (0u32, 0u32, 4u32);
            let known = CM_Get_DevNode_Registry_PropertyW(
                parent, CAPABILITIES, &mut kind, &mut can as *mut u32 as *mut c_void, &mut len, 0,
            ) == 0;
            if known && can & REMOVABLE != 0 {
                return Some(parent);
            }
        }
        node = parent;
    }
    None
}

#[derive(Debug, Default)]
struct Users {
    /// Programs a person would want to know about.
    programs: Vec<String>,
    /// Explorer looking at a folder, Windows Search and Defender reading: nothing is lost when
    /// these are cut off.
    background: bool,
    /// Every folder was looked at; false when the drive holds too much for that.
    complete: bool,
}

impl Users {
    fn only_windows(&self) -> bool {
        self.complete && self.background && self.programs.is_empty()
    }

    fn add(&mut self, name: String, folder: bool) {
        // Explorer with a file open is copying it.
        if matches!(name.as_str(), SEARCH | DEFENDER) || (name == EXPLORER && folder) {
            self.background = true;
        } else if !self.programs.contains(&name) {
            self.programs.push(name);
        }
    }
}

/// Programs that have something open on the drive. Windows can only be asked per file, so this
/// goes through the folders from the top for a few seconds at most.
fn who_uses(letter: char) -> Users {
    const TIME: Duration = Duration::from_secs(3);
    let started = Instant::now();
    let names = program_names();
    let mut users = Users { complete: true, ..Default::default() };
    let mut look = |path: &std::path::Path, folder: bool| {
        for name in users_of(path).iter().filter_map(|pid| names.get(pid)) {
            users.add(shown_name(name), folder);
        }
    };
    let mut complete = true;
    let mut folders = std::collections::VecDeque::from([std::path::PathBuf::from(format!("{letter}:\\"))]);
    while let Some(folder) = folders.pop_front() {
        look(&folder, true);
        // "System Volume Information" may not be read; only Windows writes there.
        for entry in std::fs::read_dir(&folder).into_iter().flatten().flatten() {
            if started.elapsed() > TIME {
                complete = false;
                folders.clear();
                break;
            }
            // Links are not followed: they can lead to other drives.
            match entry.file_type() {
                Ok(t) if t.is_dir() => folders.push_back(entry.path()),
                Ok(t) if t.is_file() => look(&entry.path(), false),
                _ => {}
            }
        }
    }
    users.complete = complete;
    users
}

/// Process numbers that have this file or folder open.
fn users_of(path: &std::path::Path) -> Vec<u32> {
    use std::os::windows::ffi::OsStrExt;
    const FILE_PROCESS_IDS_USING_FILE: i32 = 47;
    let path: Vec<u16> = path.as_os_str().encode_wide().chain(std::iter::once(0)).collect();
    let Some(file) = Device::open(&path, Device::QUERY) else { return Vec::new() };
    let mut out = [0usize; 256];
    let mut io = [0usize; 2];
    let status = unsafe {
        NtQueryInformationFile(
            file.0, &mut io, out.as_mut_ptr() as *mut c_void, std::mem::size_of_val(&out) as u32,
            FILE_PROCESS_IDS_USING_FILE,
        )
    };
    if status != 0 {
        return Vec::new();
    }
    let count = out[0] as u32 as usize;
    out[1..].iter().take(count).map(|pid| *pid as u32).collect()
}

/// Every running program's file name by its process number.
fn program_names() -> std::collections::HashMap<u32, String> {
    #[repr(C)]
    struct Entry {
        size: u32,
        usage: u32,
        pid: u32,
        heap: usize,
        module: u32,
        threads: u32,
        parent: u32,
        priority: i32,
        flags: u32,
        file: [u16; 260],
    }
    #[link(name = "kernel32")]
    extern "system" {
        fn CreateToolhelp32Snapshot(flags: u32, pid: u32) -> Handle;
        fn Process32FirstW(h: Handle, e: *mut Entry) -> i32;
        fn Process32NextW(h: Handle, e: *mut Entry) -> i32;
    }
    const PROCESSES: u32 = 2;
    let mut names = std::collections::HashMap::new();
    unsafe {
        let list = CreateToolhelp32Snapshot(PROCESSES, 0);
        if list as isize == -1 {
            return names;
        }
        let mut e: Entry = std::mem::zeroed();
        e.size = std::mem::size_of::<Entry>() as u32;
        let mut more = Process32FirstW(list, &mut e);
        while more != 0 {
            let end = e.file.iter().position(|c| *c == 0).unwrap_or(260);
            names.insert(e.pid, String::from_utf16_lossy(&e.file[..end]));
            more = Process32NextW(list, &mut e);
        }
        CloseHandle(list);
    }
    names
}

const EXPLORER: &str = "Windows Explorer";
const SEARCH: &str = "Windows Search";
const DEFENDER: &str = "Microsoft Defender";

fn shown_name(file: &str) -> String {
    let lower = file.to_ascii_lowercase();
    let name = if lower.ends_with(".exe") { &file[..file.len() - 4] } else { file };
    match lower.trim_end_matches(".exe") {
        "system" => "Windows itself",
        "svchost" => "a Windows service",
        "explorer" => EXPLORER,
        "searchindexer" | "searchprotocolhost" => SEARCH,
        "msmpeng" => DEFENDER,
        "hanap" => "Hanap",
        _ => name,
    }
    .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_program_with_a_file_open_is_named() {
        let file = std::env::temp_dir().join(format!("hanap-held-{}.txt", std::process::id()));
        std::fs::write(&file, "made up").unwrap();
        assert!(!users_of(&file).contains(&std::process::id()), "asking does not count as using");
        let open = std::fs::File::open(&file).unwrap();
        assert!(users_of(&file).contains(&std::process::id()));
        assert!(program_names()[&std::process::id()].to_ascii_lowercase().contains("hanap"));
        drop(open);
        let _ = std::fs::remove_file(&file);
        assert_eq!(shown_name("VLC.exe"), "VLC");
        assert_eq!(shown_name("Explorer.EXE"), EXPLORER);
        assert_eq!(shown_name("System"), "Windows itself");
    }

    #[test]
    fn only_windows_background_programs_are_cut_off_without_asking() {
        let users = |list: &[(&str, bool)], complete: bool| {
            let mut u = Users { complete, ..Default::default() };
            list.iter().for_each(|(n, folder)| u.add(n.to_string(), *folder));
            u
        };
        assert!(users(&[(EXPLORER, true), (SEARCH, false), (DEFENDER, false)], true).only_windows());
        // Explorer is copying a file.
        let copying = users(&[(EXPLORER, true), (EXPLORER, false)], true);
        assert!(!copying.only_windows() && copying.programs == [EXPLORER]);
        assert!(!users(&[(SEARCH, true), ("vlc", false)], true).only_windows());
        assert!(!users(&[(EXPLORER, true)], false).only_windows(), "not everything was looked at");
        assert!(!users(&[], true).only_windows(), "in use, but unknown by what");
    }

    #[test]
    fn disks_inside_the_pc_are_left_alone() {
        assert!(!handles("C:\\") || !crate::win_fs::is_windows_drive("C:\\"));
        assert!(!handles(r"\\server\share"));
        assert!(!has_no_media('C'));
    }

    /// Another program with a file open on the drive for some seconds.
    fn holder(file: &std::path::Path, seconds: u32) -> std::process::Child {
        let script = format!(
            "$f=[IO.File]::Open('{}','Open','Read','ReadWrite'); 'open'; Start-Sleep {seconds}; $f.Close()",
            file.display()
        );
        let mut child = std::process::Command::new("powershell")
            .args(["-NoProfile", "-Command", &script])
            .stdout(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        let mut said = [0u8; 4];
        std::io::Read::read_exact(child.stdout.as_mut().unwrap(), &mut said).unwrap();
        child
    }

    /// Really ejects. HANAP_EJECT_DRIVE is the letter with a colon, HANAP_EJECT_BYTES its exact
    /// size, so another drive under the same letter is refused. HANAP_EJECT_FILE is a made-up file
    /// already on it. A virtual disk labelled HANAPTEST is ejected as a disk, by force.
    #[test]
    #[ignore]
    fn throwaway_drive_ejects_when_let_go() {
        let var = |n: &str| std::env::var(n).unwrap_or_else(|_| panic!("set {n}"));
        let root = format!("{}\\", var("HANAP_EJECT_DRIVE"));
        let letter = crate::win_fs::drive_letter(&root).unwrap();
        let find = || crate::win_fs::list_system_drives().into_iter().find(|d| d.root_path == root);
        let info = find().expect("drive is there");
        assert_eq!(info.total_bytes.to_string(), var("HANAP_EJECT_BYTES"), "another drive");
        let file = std::path::PathBuf::from(var("HANAP_EJECT_FILE"));
        let virtual_disk = info.volume_name == "HANAPTEST";
        assert!(virtual_disk || handles(&root), "not a stick");
        let disk = disk_node(letter).expect("its disk");
        let device = if virtual_disk { Some(disk) } else { device_to_remove(disk) };
        println!("whole device can go: {}, letters on it: {}", device.is_some(), letters_on_same_disk(letter));

        // As Hanap does it: open Hanap windows let go first.
        crate::drive_release::ask_all_windows(&root, Duration::from_secs(40));
        let mut other = holder(&file, 60);
        let started = Instant::now();
        let refused = eject_from(letter, device, Duration::from_secs(3), false);
        println!("held open: {refused:?} after {:.1} s", started.elapsed().as_secs_f32());
        let Err(EjectError::Busy(programs)) = refused else { panic!("{refused:?}") };
        assert!(programs.iter().any(|p| p.eq_ignore_ascii_case("powershell")), "{programs:?}");
        assert!(file.exists(), "still there after a refusal");

        if !virtual_disk {
            let _ = other.kill();
            let _ = other.wait();
            // Like a virus scanner: busy at first, free a moment later.
            other = holder(&file, 3);
        }
        let started = Instant::now();
        let done = eject_from(letter, device, PATIENCE, virtual_disk);
        println!("ejected: {done:?} after {:.1} s", started.elapsed().as_secs_f32());
        let _ = other.kill();
        let _ = other.wait();
        assert_eq!(done, Ok(()));
        std::thread::sleep(Duration::from_secs(1));
        println!("now shown as: {:?}", find().map(|d| d.empty_text()));
        // A virtual disk keeps its letter until it is detached.
        assert!(virtual_disk || find().map_or(true, |d| d.no_media));
    }
}
