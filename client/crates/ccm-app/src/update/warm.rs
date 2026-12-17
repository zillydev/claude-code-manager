use ccm_core::persist::ConfigDir;
use std::{
    fs::File,
    io::{self, Read},
    os::fd::AsRawFd,
    path::{Path, PathBuf},
    sync::mpsc,
    thread,
    time::Duration,
};

#[link(name = "Metal", kind = "framework")]
unsafe extern "C" {
    fn MTLCreateSystemDefaultDevice() -> *mut libc::c_void;
}

pub(super) fn stage() {
    println!("ccm-app {}", env!("CARGO_PKG_VERSION"));
    const LIMIT: Duration = Duration::from_secs(3);
    // Device discovery and the call into Rune can themselves stall before the completion receiver runs.
    let (_guard, stop) = mpsc::channel::<()>();
    thread::spawn(move || {
        if matches!(stop.recv_timeout(LIMIT), Err(mpsc::RecvTimeoutError::Timeout)) {
            unsafe { libc::_exit(0) }
        }
    });
    if unsafe { MTLCreateSystemDefaultDevice().is_null() } {
        return;
    }
    let (tx, rx) = mpsc::sync_channel(1);
    rune::prewarm_gpu_with(move |_| {
        let _ = tx.send(());
    });
    let _ = rx.recv_timeout(LIMIT);
}

const MIB: u64 = 1 << 20;
type Segment = (u64, u64);

fn parse_macho_segments(mut input: impl Read) -> Option<Vec<Segment>> {
    let mut header = [0; 32];
    input.read_exact(&mut header).ok()?;
    let word = |b: &[u8]| Some(u32::from_le_bytes(b.try_into().ok()?));
    if word(&header[..4])? != 0xfeedfacf {
        return None;
    }
    let size = word(&header[20..24])? as usize;
    if size > MIB as usize {
        return None;
    }
    let mut commands = vec![0; size];
    input.read_exact(&mut commands).ok()?;
    let mut remaining = commands.as_slice();
    let mut segments = vec![];
    for _ in 0..word(&header[16..20])? {
        let size = word(remaining.get(4..8)?)? as usize;
        if size < 8 {
            return None;
        }
        let (cmd, rest) = remaining.split_at_checked(size)?;
        remaining = rest;
        if word(&cmd[..4])? != 0x19 {
            continue;
        }
        let name = cmd.get(8..24)?.split(|b| *b == 0).next()?;
        let offset = u64::from_le_bytes(cmd.get(40..48)?.try_into().ok()?);
        let length = u64::from_le_bytes(cmd.get(48..56)?.try_into().ok()?);
        match name {
            b"__TEXT" => segments.push((offset, length.min(32 * MIB))),
            b"__DATA_CONST" => segments.push((offset, length)),
            _ => {}
        }
    }
    Some(segments)
}

fn advise(file: &File, (offset, len): Segment, budget: &mut u64) -> io::Result<()> {
    let count = len.min(*budget).min(file.metadata()?.len().saturating_sub(offset));
    if count == 0 {
        return Ok(());
    }
    *budget -= count;
    let request = libc::radvisory { ra_offset: offset as i64, ra_count: count as i32 };
    if unsafe { libc::fcntl(file.as_raw_fd(), libc::F_RDADVISE, &request) } < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

pub(super) fn spawn_page_cache_warm(exe: PathBuf, config: PathBuf) {
    let _ = thread::Builder::new().name("update-prefetch".into()).spawn(move || {
        let mut budget = 64 * MIB;
        if let Ok(file) = File::open(&exe)
            && let Some(segments) = parse_macho_segments(&file)
        {
            for segment in segments {
                let _ = advise(&file, segment, &mut budget);
            }
        }
        let config = ConfigDir::new(config);
        let mut warm = |path: &Path, cap| {
            if budget > 0
                && let Ok(file) = File::open(path)
            {
                let _ = advise(&file, (0, cap), &mut budget);
            }
        };
        warm(&exe.with_file_name("ccm"), 16 * MIB);
        for path in [
            config.config_json(),
            config.composer_json(),
            config.meta_json(),
            config.pending_json(),
            config.returned_json(),
            config.rune_chat_info_json(),
            config.status_json(false),
        ] {
            warm(&path, 4 * MIB);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_native_segments_and_advises_real_text() -> io::Result<()> {
        let file = File::open(std::env::current_exe()?)?;
        let segments = parse_macho_segments(&file).ok_or_else(|| io::Error::other("missing 64-bit Mach-O"))?;
        assert!(segments.iter().any(|&(off, len)| off == 0 && len > 0 && len <= 32 * MIB));
        let mut budget = 4096;
        advise(&file, segments[0], &mut budget)?;
        assert_eq!(budget, 0);
        Ok(())
    }

    #[test]
    fn clips_text_and_rejects_short_commands() {
        let mut data = [0u8; 32 + 144];
        data[..4].copy_from_slice(&0xfeedfacfu32.to_le_bytes());
        data[16] = 2;
        data[20] = 144;
        for (index, name) in [b"__TEXT".as_slice(), b"__DATA_CONST"].iter().enumerate() {
            let cmd = &mut data[32 + index * 72..];
            cmd[0] = 0x19;
            cmd[4] = 72;
            cmd[8..8 + name.len()].copy_from_slice(name);
            cmd[40..48].copy_from_slice(&(index as u64 * 48 * MIB).to_le_bytes());
            cmd[48..56].copy_from_slice(&(48 * MIB).to_le_bytes());
        }
        assert_eq!(parse_macho_segments(&data[..]), Some(vec![(0, 32 * MIB), (48 * MIB, 48 * MIB)]));
        assert!(parse_macho_segments(&data[..100]).is_none());
        data[36] = 0;
        assert!(parse_macho_segments(&data[..]).is_none());
    }
}
