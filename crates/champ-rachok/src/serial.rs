//! The one user of `serialport`. No test opens real hardware; this is exercised by the bring-up.

use std::io;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use serialport::{DataBits, FlowControl, Parity, SerialPort, SerialPortType, StopBits};

use crate::frame::LINE_BAUD;
use crate::link::{Port, Ports, FTDI_USB_IDS, READ_TIMEOUT_MS};

/// A setup frame takes 35 ms on the line. On Windows the port's one timeout also bounds a write, so the
/// read timeout would cut the frame short; this is a bound for a stuck driver only.
const WRITE_TIMEOUT_MS: u64 = 1_000;

#[derive(Debug, Clone, Copy, Default)]
pub struct SerialPorts;

/// All serial ports for the explicit override; automatic detection still uses FTDI candidates.
pub fn port_names() -> Vec<String> {
    let mut names: Vec<_> = available_ports()
        .into_iter()
        .map(|port| port.port_name)
        .collect();
    names.sort_unstable();
    names.dedup();
    names
}

fn available_ports() -> Vec<serialport::SerialPortInfo> {
    serialport::available_ports().unwrap_or_else(|e| {
        tracing::warn!(kind = ?e.kind(), "panel port enumeration failed");
        Vec::new()
    })
}

/// The override is shared with the equipment check and read at each discovery pass.
#[derive(Debug, Clone, Default)]
pub struct SelectedPorts(Arc<Mutex<Option<String>>>);

impl SelectedPorts {
    pub fn new(port: Option<String>) -> Self {
        Self(Arc::new(Mutex::new(port)))
    }

    pub fn select(&self, port: Option<String>) {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) = port;
    }
}

impl Ports for SelectedPorts {
    fn candidates(&self) -> Vec<String> {
        self.selected()
            .map_or_else(|| SerialPorts.candidates(), |port| vec![port])
    }

    fn selected(&self) -> Option<String> {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    fn open(&self, name: &str) -> io::Result<Box<dyn Port>> {
        SerialPorts.open(name)
    }
}

/// Detect the hardware ID without relying on the language or console encoding of field names.
pub fn pnputil_lists_ftdi(output: &str) -> bool {
    output
        .as_bytes()
        .windows(b"VID_0403&".len())
        .any(|id| id.eq_ignore_ascii_case(b"VID_0403&"))
}

/// The adapter is plugged in but its serial driver did not expose an FTDI port.
#[cfg(windows)]
pub fn ftdi_connected_without_port() -> bool {
    use std::os::windows::process::CommandExt;
    use std::path::PathBuf;
    use std::process::Command;

    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    if !SerialPorts.candidates().is_empty() {
        return false;
    }
    let Some(root) = std::env::var_os("SystemRoot").map(PathBuf::from) else {
        return false;
    };
    // Sysnative lets the 32-bit build reach the real System32 on 64-bit Windows.
    let executable = root.join("Sysnative").join("pnputil.exe");
    let executable = if executable.is_file() {
        executable
    } else {
        root.join("System32").join("pnputil.exe")
    };
    let Ok(output) = Command::new(executable)
        .args(["/enum-devices", "/connected"])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
    else {
        return false;
    };
    if !output.status.success() {
        return false;
    }
    if let Some(bytes) = output.stdout.strip_prefix(&[0xff, 0xfe]) {
        let (pairs, _) = bytes.as_chunks::<2>();
        let words: Vec<_> = pairs.iter().copied().map(u16::from_le_bytes).collect();
        pnputil_lists_ftdi(&String::from_utf16_lossy(&words))
    } else {
        pnputil_lists_ftdi(&String::from_utf8_lossy(&output.stdout))
    }
}

#[cfg(not(windows))]
pub fn ftdi_connected_without_port() -> bool {
    false
}

impl Ports for SerialPorts {
    fn candidates(&self) -> Vec<String> {
        let ports = available_ports();
        ports
            .into_iter()
            .filter(|port| match &port.port_type {
                SerialPortType::UsbPort(usb) => FTDI_USB_IDS.contains(&(usb.vid, usb.pid)),
                _ => false,
            })
            .map(|port| port.port_name)
            .collect()
    }

    /// 14400 8N1, no flow control, DTR and RTS off, as the old program.
    fn open(&self, name: &str) -> io::Result<Box<dyn Port>> {
        let mut port = serialport::new(name, LINE_BAUD)
            .data_bits(DataBits::Eight)
            .parity(Parity::None)
            .stop_bits(StopBits::One)
            .flow_control(FlowControl::None)
            .dtr_on_open(false)
            .timeout(Duration::from_millis(READ_TIMEOUT_MS))
            .open()?;
        port.write_request_to_send(false)?;
        Ok(Box::new(SerialLine {
            port,
            reset_error: None,
        }))
    }
}

struct SerialLine {
    port: Box<dyn SerialPort>,
    reset_error: Option<io::Error>,
}

/// Keep the driver's write error even if restoring the read timeout also fails.
/// A completed write followed by a reset failure must not trigger a repeat.
fn timed_write<W: io::Write>(
    line: &mut W,
    mut bytes: &[u8],
    mut timeout: impl FnMut(&mut W, u64) -> io::Result<()>,
) -> (io::Result<()>, Option<io::Error>) {
    if let Err(e) = timeout(line, WRITE_TIMEOUT_MS) {
        tracing::error!(kind = ?e.kind(), os_code = ?e.raw_os_error(),
            timeout_ms = WRITE_TIMEOUT_MS, "panel write timeout setup failed");
        return (Err(e), None);
    }
    let len = bytes.len();
    let result = loop {
        if bytes.is_empty() {
            break Ok(());
        }
        match line.write(bytes) {
            Ok(0) => break Err(io::Error::from(io::ErrorKind::WriteZero)),
            Ok(n) => bytes = &bytes[n..],
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => break Err(e),
        }
    };
    if let Err(e) = &result {
        tracing::error!(written = len - bytes.len(), len, kind = ?e.kind(),
            os_code = ?e.raw_os_error(), "panel driver write interrupted");
    }
    let reset_error = timeout(line, READ_TIMEOUT_MS).err();
    if let Some(e) = &reset_error {
        tracing::error!(kind = ?e.kind(), os_code = ?e.raw_os_error(),
            timeout_ms = READ_TIMEOUT_MS, "panel read timeout reset failed, reopening");
    }
    (result, reset_error)
}

impl Port for SerialLine {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.reset_error.is_some() {
            return Err(io::ErrorKind::BrokenPipe.into());
        }
        io::Read::read(&mut self.port, buf)
    }

    fn write_all(&mut self, bytes: &[u8]) -> io::Result<()> {
        if self.reset_error.is_some() {
            return Err(io::ErrorKind::BrokenPipe.into());
        }
        let (written, reset_error) = timed_write(&mut self.port, bytes, |port, ms| {
            port.set_timeout(Duration::from_millis(ms))
                .map_err(io::Error::from)
        });
        self.reset_error = reset_error;
        written
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn partial_write_error_survives_timeout_reset_failure() {
        let mut buf = [0; 2];
        let (written, reset_error) = timed_write(&mut &mut buf[..], &[1, 2, 3], |_, ms| {
            if ms == READ_TIMEOUT_MS {
                Err(io::Error::from_raw_os_error(5))
            } else {
                Ok(())
            }
        });
        assert_eq!(written.unwrap_err().kind(), io::ErrorKind::WriteZero);
        assert_eq!(buf, [1, 2]);
        assert_eq!(reset_error.unwrap().raw_os_error(), Some(5));
    }

    #[test]
    fn timeout_failure_before_and_after_a_write_have_different_results() {
        let mut output = Vec::new();
        let (before, _) = timed_write(
            &mut output,
            &[1, 2],
            |_, _| Err(io::ErrorKind::Other.into()),
        );
        assert!(before.is_err());
        assert!(output.is_empty());
        let (after, reset) = timed_write(&mut output, &[1, 2], |_, ms| {
            if ms == READ_TIMEOUT_MS {
                Err(io::ErrorKind::Other.into())
            } else {
                Ok(())
            }
        });
        after.unwrap();
        assert!(reset.is_some());
        assert_eq!(output, [1, 2]);
    }

    #[test]
    fn pnputil_finds_ftdi() {
        assert!(pnputil_lists_ftdi(
            "Instance ID: USB\\VID_0403&PID_6001\\RACHOK\r\nStatus: Problem"
        ));
    }

    #[test]
    fn pnputil_ignores_other_devices() {
        assert!(!pnputil_lists_ftdi(
            "Instance ID: USB\\VID_04E8&PID_6001\\PHONE\r\nDescription: VID_04030"
        ));
    }

    #[test]
    fn pnputil_works_on_russian_output() {
        assert!(pnputil_lists_ftdi(
            "ИД экземпляра: usb\\vid_0403&pid_6015\\ftdi\r\nСостояние: Проблема"
        ));
    }

    #[test]
    fn selected_port_is_the_only_candidate() {
        let ports = SelectedPorts::new(Some("COM7".to_string()));
        let discover = ports.clone();
        assert_eq!(discover.candidates(), ["COM7"]);
        ports.select(Some("COM8".to_string()));
        assert_eq!(discover.candidates(), ["COM8"]);
    }
}
