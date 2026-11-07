//! The one user of `serialport`. No test opens real hardware; this is exercised by the bring-up.

use std::io;
use std::time::Duration;

use serialport::{DataBits, FlowControl, Parity, SerialPort, SerialPortType, StopBits};

use crate::frame::LINE_BAUD;
use crate::link::{Port, Ports, FTDI_USB_IDS, READ_TIMEOUT_MS};

/// A setup frame takes 35 ms on the line. On Windows the port's one timeout also bounds a write, so the
/// read timeout would cut the frame short; this is a bound for a stuck driver only.
const WRITE_TIMEOUT_MS: u64 = 1_000;

#[derive(Debug, Clone, Copy, Default)]
pub struct SerialPorts;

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
