//! MIDI controller input through `midir`: every input port found at startup
//! plays the voice. Messages go straight to the audio thread, where
//! [`MidiPlayer`](synthie_trombone::midi::MidiPlayer) plays them.

use crate::audio::Cmd;
use crossbeam_channel::Sender;
use midir::{Ignore, MidiInput, MidiInputConnection};

/// Client name the ports are opened under.
const CLIENT: &str = "synthie-trombone";

/// Open MIDI input connections; dropping them closes the ports.
pub struct MidiInputs {
    /// Kept alive so the ports stay open.
    _connections: Vec<MidiInputConnection<()>>,
    /// Names of the connected ports, for the status line.
    pub port_names: Vec<String>,
}

/// Connect to every MIDI input port and send its messages to the audio
/// thread through `cmd`.
///
/// Ports that fail to open are skipped; without MIDI the set is empty.
pub fn connect(cmd: &Sender<Cmd>) -> MidiInputs {
    let mut connections = Vec::new();
    let mut port_names = Vec::new();
    if let Ok(probe) = MidiInput::new(CLIENT) {
        for port in probe.ports() {
            let Ok(name) = probe.port_name(&port) else {
                continue;
            };
            // ALSA's loopback port, which a player never sends through.
            if name.starts_with("Midi Through") {
                continue;
            }
            // `connect` consumes the `MidiInput`, so each port needs its own.
            let Ok(mut input) = MidiInput::new(CLIENT) else {
                continue;
            };
            input.ignore(Ignore::All);
            let tx = cmd.clone();
            let forward = move |_: u64, message: &[u8], (): &mut ()| {
                // Everything the player reads is three bytes long.
                if let &[status, data1, data2] = message {
                    let _ = tx.try_send(Cmd::Midi([status, data1, data2]));
                }
            };
            if let Ok(connection) = input.connect(&port, "synthie-trombone-in", forward, ()) {
                connections.push(connection);
                port_names.push(name);
            }
        }
    }
    MidiInputs {
        _connections: connections,
        port_names,
    }
}
