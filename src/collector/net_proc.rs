//! Network bytes per process, from the events the Windows kernel publishes through ETW.
//! Needs admin rights; without them the numbers are simply not available.

use std::collections::HashMap;

use parking_lot::Mutex;

/// Bytes sent and received by PID since the last `take_bytes_by_pid`; None while no trace runs.
static BYTES: Mutex<Option<HashMap<u32, u64>>> = Mutex::new(None);

pub struct NetMonitor(());

impl NetMonitor {
    pub fn start() -> Option<Self> {
        *BYTES.lock() = Some(HashMap::new());
        etw::start().then_some(Self(()))
    }

    pub fn take_bytes_by_pid(&self) -> Option<HashMap<u32, u64>> {
        BYTES.lock().as_mut().map(std::mem::take)
    }
}

/// End the trace. Windows keeps it running after the process ends, so call this on exit.
pub fn stop() {
    etw::stop();
}

/// PID and size of a TCP/UDP send or receive event; None for other events and local traffic.
/// All of them start with: PID u32, size u32, remote address (4 or 16 bytes).
fn parse_event(id: u16, data: &[u8]) -> Option<(u32, u32)> {
    let local = match id {
        // TCP and UDP over IPv4: sent, received
        10 | 11 | 42 | 43 => *data.get(8..12)?.first()? == 127,
        // ... over IPv6
        26 | 27 | 58 | 59 => u128::from_be_bytes(data.get(8..24)?.try_into().ok()?) == 1,
        _ => return None,
    };
    let word = |at: usize| Some(u32::from_le_bytes(data.get(at..at + 4)?.try_into().ok()?));
    if local {
        return None;
    }
    Some((word(0)?, word(4)?))
}

#[cfg(windows)]
mod etw {
    use super::{parse_event, BYTES};
    use windows::core::{w, GUID, PCWSTR, PWSTR};
    use windows::Win32::Foundation::ERROR_SUCCESS;
    use windows::Win32::System::Diagnostics::Etw::*;

    const SESSION: PCWSTR = w!("PCPerformance-Network");
    /// Microsoft-Windows-Kernel-Network
    const PROVIDER: GUID = GUID::from_u128(0x7dd42a49_5329_4832_8dfd_43d979153a88);
    const KEYWORDS_IPV4_IPV6: u64 = 0x30;

    /// The API wants room for the session name right behind the structure.
    #[repr(C)]
    struct Properties {
        base: EVENT_TRACE_PROPERTIES,
        name: [u16; 64],
    }

    impl Properties {
        fn new() -> Self {
            let mut base = EVENT_TRACE_PROPERTIES::default();
            base.Wnode.BufferSize = std::mem::size_of::<Self>() as u32;
            base.Wnode.Flags = WNODE_FLAG_TRACED_GUID;
            base.Wnode.ClientContext = 1; // time stamps from the performance counter
            base.LogFileMode = EVENT_TRACE_REAL_TIME_MODE;
            base.FlushTimer = 1; // seconds
            base.LoggerNameOffset = std::mem::offset_of!(Self, name) as u32;
            Self { base, name: [0; 64] }
        }
    }

    pub fn stop() {
        let mut props = Properties::new();
        unsafe {
            let _ = ControlTraceW(CONTROLTRACE_HANDLE::default(), SESSION, &mut props.base, EVENT_TRACE_CONTROL_STOP);
        }
    }

    pub fn start() -> bool {
        // A trace left behind by a crash would block a new one with the same name.
        stop();
        let mut session = CONTROLTRACE_HANDLE::default();
        let mut props = Properties::new();
        unsafe {
            if StartTraceW(&mut session, SESSION, &mut props.base) != ERROR_SUCCESS {
                return false;
            }
            let enabled = EnableTraceEx2(
                session,
                &PROVIDER,
                EVENT_CONTROL_CODE_ENABLE_PROVIDER.0,
                TRACE_LEVEL_INFORMATION as u8,
                KEYWORDS_IPV4_IPV6,
                0,
                0,
                None,
            );
            if enabled != ERROR_SUCCESS {
                stop();
                return false;
            }
            let mut log = EVENT_TRACE_LOGFILEW { LoggerName: PWSTR(SESSION.0.cast_mut()), ..Default::default() };
            log.Anonymous1.ProcessTraceMode = PROCESS_TRACE_MODE_REAL_TIME | PROCESS_TRACE_MODE_EVENT_RECORD;
            log.Anonymous2.EventRecordCallback = Some(on_event);
            let trace = OpenTraceW(&mut log);
            if trace.Value == u64::MAX {
                stop();
                return false;
            }
            // Delivers events until the session is stopped.
            std::thread::spawn(move || {
                let _ = ProcessTrace(&[trace], None, None);
                let _ = CloseTrace(trace);
                *BYTES.lock() = None; // ended from outside: "not measured", not "no traffic"
            });
        }
        true
    }

    unsafe extern "system" fn on_event(record: *mut EVENT_RECORD) {
        let Some(record) = record.as_ref() else {
            return;
        };
        if record.EventHeader.ProviderId != PROVIDER || record.UserData.is_null() {
            return;
        }
        let data = std::slice::from_raw_parts(record.UserData.cast::<u8>(), record.UserDataLength as usize);
        if let Some((pid, size)) = parse_event(record.EventHeader.EventDescriptor.Id, data) {
            if let Some(bytes) = BYTES.lock().as_mut() {
                *bytes.entry(pid).or_default() += u64::from(size);
            }
        }
    }
}

#[cfg(not(windows))]
mod etw {
    pub fn start() -> bool {
        false
    }

    pub fn stop() {}
}

#[cfg(test)]
mod tests {
    use super::*;

    fn event(pid: u32, size: u32, remote: &[u8]) -> Vec<u8> {
        [&pid.to_le_bytes()[..], &size.to_le_bytes(), remote, &[0; 12]].concat()
    }

    #[test]
    fn reads_pid_and_size() {
        assert_eq!(parse_event(10, &event(42, 1500, &[8, 8, 8, 8])), Some((42, 1500)));
        assert_eq!(parse_event(59, &event(7, 90, &[0x20; 16])), Some((7, 90)));
    }

    #[test]
    fn ignores_local_traffic_other_events_and_short_data() {
        let mut v6_loopback = [0u8; 16];
        v6_loopback[15] = 1;
        assert_eq!(parse_event(11, &event(42, 1500, &[127, 0, 0, 1])), None);
        assert_eq!(parse_event(26, &event(42, 1500, &v6_loopback)), None);
        assert_eq!(parse_event(12, &event(42, 1500, &[8, 8, 8, 8])), None);
        assert_eq!(parse_event(10, &[1, 2, 3]), None);
    }
}
