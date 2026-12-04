//! Native serial-port transport and CAMM-1 connection settings.

use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serial2::{CharSize, FlowControl, Parity, SerialPort, Settings, StopBits};

use crate::transport::Transport;

/// Parity setting for a serial connection.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum SerialParity {
    /// No parity bit.
    None,
    /// Even parity.
    Even,
    /// Odd parity.
    Odd,
}

/// Flow-control setting for a serial connection.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum SerialFlowControl {
    /// No flow control.
    None,
    /// XON/XOFF software flow control.
    XonXoff,
    /// RTS/CTS hardware flow control.
    RtsCts,
}

/// Serial settings used to open a cutter connection.
///
/// The native transport always uses 8 data bits; the baud rate, parity, stop
/// bits, flow control, and write timeout are configurable.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SerialConfig {
    /// Baud rate in bits per second.
    pub baud_rate: u32,
    /// Parity mode.
    pub parity: SerialParity,
    /// Number of stop bits, one or two.
    pub stop_bits: u8,
    /// Flow-control mode.
    pub flow_control: SerialFlowControl,
    /// Upper bound for one serial write. This bounds a stalled write; a flush
    /// can still wait for the operating system's output buffer.
    pub write_timeout: Duration,
}

/// Shared serial defaults for the built-in CAMM-1 profiles.
///
/// Source: the Roland CAMM-1 CM-12/CM-24 User's Manual R3, section 3-2, sets
/// all factory DIP switches to OFF: 9600 baud, no parity, 8 data bits, and one
/// stop bit. The GX-24 Reference Guide's serial menu defaults are the same
/// 9600/8/1/NONE values with H-WIRE handshaking. RTS/CTS is the hardware
/// flow-control mode used for the manuals' hardwire handshake.
pub const CM24_SERIAL_CONFIG: SerialConfig = SerialConfig {
    baud_rate: 9600,
    parity: SerialParity::None,
    stop_bits: 1,
    flow_control: SerialFlowControl::RtsCts,
    write_timeout: Duration::from_secs(2),
};

impl Default for SerialConfig {
    fn default() -> Self {
        CM24_SERIAL_CONFIG
    }
}

/// A native serial port that implements [`Transport`].
pub struct SerialTransport {
    port: SerialPort,
}

impl SerialTransport {
    /// Opens and configures a serial port.
    ///
    /// The port is configured from `config`, including raw 8-bit operation and
    /// the requested parity, stop bits, and flow control. The write timeout is
    /// applied after opening so a stalled write cannot block indefinitely.
    pub fn open(path: impl AsRef<Path>, config: SerialConfig) -> io::Result<Self> {
        config.validate()?;

        let stop_bits = match config.stop_bits {
            1 => StopBits::One,
            2 => StopBits::Two,
            _ => unreachable!("validated stop bits"),
        };
        let parity = match config.parity {
            SerialParity::None => Parity::None,
            SerialParity::Even => Parity::Even,
            SerialParity::Odd => Parity::Odd,
        };
        let flow_control = match config.flow_control {
            SerialFlowControl::None => FlowControl::None,
            SerialFlowControl::XonXoff => FlowControl::XonXoff,
            SerialFlowControl::RtsCts => FlowControl::RtsCts,
        };

        let mut port = SerialPort::open(path, move |mut settings: Settings| {
            settings.set_raw();
            settings.set_baud_rate(config.baud_rate)?;
            settings.set_char_size(CharSize::Bits8);
            settings.set_stop_bits(stop_bits);
            settings.set_parity(parity);
            settings.set_flow_control(flow_control);
            Ok(settings)
        })?;
        port.set_write_timeout(config.write_timeout)?;

        Ok(Self { port })
    }
}

impl SerialConfig {
    fn validate(self) -> io::Result<()> {
        if self.baud_rate == 0 {
            return Err(invalid_input("serial baud rate must be greater than zero"));
        }
        if !(1..=2).contains(&self.stop_bits) {
            return Err(invalid_input("serial stop bits must be one or two"));
        }
        Ok(())
    }
}

/// Returns the serial ports currently reported by the operating system.
pub fn available_ports() -> io::Result<Vec<PathBuf>> {
    SerialPort::available_ports()
}

impl Transport for SerialTransport {
    type Error = io::Error;

    fn write_all(&mut self, bytes: &[u8]) -> io::Result<()> {
        self.port.write_all(bytes)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.port.flush()
    }
}

fn invalid_input(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cm24_defaults_are_9600_8n1_with_hardware_flow() {
        assert_eq!(CM24_SERIAL_CONFIG.baud_rate, 9600);
        assert_eq!(CM24_SERIAL_CONFIG.parity, SerialParity::None);
        assert_eq!(CM24_SERIAL_CONFIG.stop_bits, 1);
        assert_eq!(CM24_SERIAL_CONFIG.flow_control, SerialFlowControl::RtsCts);
        assert_eq!(SerialConfig::default(), CM24_SERIAL_CONFIG);
    }

    #[test]
    fn open_rejects_invalid_stop_bits_before_opening_the_port() {
        let config = SerialConfig {
            stop_bits: 3,
            ..CM24_SERIAL_CONFIG
        };

        let error = SerialTransport::open("definitely-not-a-serial-port", config)
            .err()
            .expect("invalid config should fail");

        assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
    }

    #[test]
    fn serial_transport_can_move_to_a_worker_thread() {
        fn assert_send<T: Send>() {}

        assert_send::<SerialTransport>();
    }
}
