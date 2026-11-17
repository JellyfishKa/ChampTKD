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
    let mut names: Vec<_> = serialport::available_ports()
        .unwrap_or_default()
        .into_iter()
        .map(|port| port.port_name)
        .collect();
    names.sort_unstable();
    names.dedup();
    names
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
        let selected = self
            .0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        selected.map_or_else(|| SerialPorts.candidates(), |port| vec![port])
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
        let ports = serialport::available_ports().unwrap_or_default();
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
        Ok(Box::new(SerialLine(port)))
    }
}

struct SerialLine(Box<dyn SerialPort>);

impl Port for SerialLine {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        io::Read::read(&mut self.0, buf)
    }

    fn write_all(&mut self, bytes: &[u8]) -> io::Result<()> {
        self.0
            .set_timeout(Duration::from_millis(WRITE_TIMEOUT_MS))?;
        let written = io::Write::write_all(&mut self.0, bytes);
        self.0.set_timeout(Duration::from_millis(READ_TIMEOUT_MS))?;
        written
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
