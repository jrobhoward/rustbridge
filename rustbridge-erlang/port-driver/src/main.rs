//! Erlang port driver for rustbridge plugins.
//!
//! This binary is spawned by an Erlang port and communicates via stdin/stdout
//! using `{packet, 4}` framing (4-byte big-endian length prefix, JSON payload).
//!
//! It loads a single rustbridge plugin and dispatches commands to it.

mod error;
mod handler;
mod plugin_slot;
mod protocol;

use handler::Handler;
use plugin_slot::PluginSlot;
use protocol::{Command, LogMessage, MAX_FRAME_LEN};

use std::io::{BufWriter, Read, Write};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};

/// Read a 4-byte big-endian length prefix, then that many bytes.
fn read_frame(reader: &mut impl Read) -> Result<Option<Vec<u8>>, std::io::Error> {
    let mut len_buf = [0u8; 4];
    match reader.read_exact(&mut len_buf) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => return Ok(None),
        Err(e) => return Err(e),
    }

    let len = u32::from_be_bytes(len_buf) as usize;
    let mut buf = vec![0u8; len];
    reader.read_exact(&mut buf)?;
    Ok(Some(buf))
}

/// Write a frame, of at most [`MAX_FRAME_LEN`] bytes, with 4-byte big-endian length prefix.
fn write_frame(writer: &Arc<Mutex<BufWriter<std::io::Stdout>>>, data: &[u8]) {
    #[allow(clippy::unwrap_used)] // Fatal: if stdout is broken, we must exit
    let mut w = writer.lock().unwrap();
    let len = data.len() as u32;
    // Ignore write errors - if stdout is closed, the port is shutting down
    let _ = w.write_all(&len.to_be_bytes());
    let _ = w.write_all(data);
    let _ = w.flush();
}

/// Spawn a thread that drains log messages and writes them to stdout.
fn spawn_log_writer(
    rx: mpsc::Receiver<LogMessage>,
    writer: Arc<Mutex<BufWriter<std::io::Stdout>>>,
) -> std::thread::JoinHandle<()> {
    std::thread::spawn(move || {
        for log_msg in rx {
            if let Some(frame) = log_msg.to_frame(MAX_FRAME_LEN) {
                write_frame(&writer, &frame);
            }
        }
    })
}

/// Spawn a thread that reads frames from stdin until Erlang closes the port, and then ends the
/// process.
///
/// It reads ahead while a request is running. Otherwise requests could fill the pipe, which
/// makes Erlang wait, and nothing would notice that the port was closed.
fn spawn_frame_reader(
    tx: mpsc::Sender<Vec<u8>>,
    plugin: Arc<PluginSlot>,
) -> std::thread::JoinHandle<()> {
    std::thread::spawn(move || {
        let mut stdin = std::io::stdin().lock();
        // A read error ends the process in the same way
        while let Ok(Some(frame)) = read_frame(&mut stdin) {
            if tx.send(frame).is_err() {
                break;
            }
        }
        plugin.close();
        std::process::exit(0);
    })
}

fn main() {
    let (log_tx, log_rx) = mpsc::channel::<LogMessage>();
    let stdout = Arc::new(Mutex::new(BufWriter::new(std::io::stdout())));

    let _log_thread = spawn_log_writer(log_rx, stdout.clone());

    let plugin = Arc::new(PluginSlot::default());
    let handler = Handler::new(log_tx, plugin.clone());
    let (frame_tx, frame_rx) = mpsc::channel();
    let _reader_thread = spawn_frame_reader(frame_tx, plugin);

    for frame in frame_rx {
        let response = match serde_json::from_slice::<Command>(&frame) {
            Ok(command) => handler.dispatch(command),
            Err(e) => {
                // Answer the caller's id so its request does not wait for a timeout
                let id = protocol::frame_id(&frame).unwrap_or(0);
                protocol::Response::error(
                    id,
                    error::CODE_PROTOCOL_ERROR,
                    format!("failed to parse command: {e}"),
                )
            }
        };

        if let Some(frame) = response.to_frame(MAX_FRAME_LEN) {
            write_frame(&stdout, &frame);
        }
    }
}
