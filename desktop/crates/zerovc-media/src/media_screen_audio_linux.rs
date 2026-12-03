use livekit::webrtc::audio_frame::AudioFrame;
use livekit::webrtc::audio_source::native::NativeAudioSource;
use pipewire as pw;
use pw::spa::param::audio::{AudioFormat, AudioInfoRaw};
use pw::spa::pod::Pod;
use pw::spa::utils::Direction;
use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use tokio::sync::mpsc;

const TARGET_SAMPLE_RATE: u32 = 48_000;
const CHANNELS: u32 = 2;
const FRAMES_PER_CHUNK: usize = 480;
const SAMPLES_PER_CHUNK: usize = FRAMES_PER_CHUNK * CHANNELS as usize;

/// Checks `/proc/<pid>/stat` ancestry to determine whether `pid` belongs to `root_pid`'s process tree.
pub(crate) fn is_in_process_tree(pid: u32, root_pid: u32) -> bool {
    if pid == 0 || root_pid == 0 {
        return false;
    }
    let mut cur = pid;
    for _ in 0..32 {
        if cur == root_pid {
            return true;
        }
        if cur <= 1 {
            return false;
        }
        let Ok(stat) = std::fs::read_to_string(format!("/proc/{cur}/stat")) else {
            return false;
        };
        let Some(rparen) = stat.rfind(')') else {
            return false;
        };
        let Some(ppid_str) = stat[rparen + 1..].split_whitespace().nth(1) else {
            return false;
        };
        match ppid_str.parse::<u32>() {
            Ok(ppid) if ppid != cur => cur = ppid,
            _ => return false,
        }
    }
    false
}

pub async fn run_audio_capture(
    source: NativeAudioSource,
    stop: Arc<AtomicBool>,
) -> Result<(), String> {
    let self_pid = std::process::id();
    let (tx, mut rx) = mpsc::channel::<Vec<i16>>(8);
    let t_stop = Arc::clone(&stop);

    let pw_thread = std::thread::Builder::new()
        .name("pw-audio-capture".to_string())
        .spawn(move || {
            if let Err(err) = run_pipewire_audio_loop(self_pid, &t_stop, tx) {
                eprintln!("[PipeWire Audio] Native capture exited with error: {err}");
            }
        })
        .map_err(|e| format!("Failed to spawn PipeWire audio thread: {e}"))?;

    while !stop.load(Ordering::Relaxed) {
        let Some(chunk) = rx.recv().await else {
            break;
        };
        let frame = AudioFrame {
            data: Cow::Borrowed(&chunk),
            sample_rate: TARGET_SAMPLE_RATE,
            num_channels: CHANNELS,
            samples_per_channel: FRAMES_PER_CHUNK as u32,
        };
        if source.capture_frame(&frame).await.is_err() {
            break;
        }
    }

    stop.store(true, Ordering::Relaxed);
    drop(rx);
    let _ = tokio::task::spawn_blocking(move || {
        let _ = pw_thread.join();
    })
    .await;
    Ok(())
}

fn run_pipewire_audio_loop(
    self_pid: u32,
    stop: &Arc<AtomicBool>,
    tx: mpsc::Sender<Vec<i16>>,
) -> Result<(), String> {
    pw::init();

    let mainloop = pw::main_loop::MainLoopRc::new(None)
        .map_err(|e| format!("PipeWire MainLoopRc init failed: {e}"))?;
    let context = pw::context::ContextRc::new(&mainloop, None)
        .map_err(|e| format!("PipeWire ContextRc init failed: {e}"))?;
    let core = context
        .connect_rc(None)
        .map_err(|e| format!("PipeWire Core connect_rc failed: {e}"))?;
    let registry = core
        .get_registry_rc()
        .map_err(|e| format!("PipeWire get_registry_rc failed: {e}"))?;

    let node_name = format!("zerovc-screenshare-audio-{self_pid}");
    let props = pw::properties::properties! {
        *pw::keys::MEDIA_TYPE => "Audio",
        *pw::keys::MEDIA_CATEGORY => "Capture",
        *pw::keys::MEDIA_ROLE => "Screen",
        *pw::keys::NODE_NAME => node_name.as_str(),
        *pw::keys::NODE_AUTOCONNECT => "false",
        "stream.capture.sink" => "false",
    };

    let stream = pw::stream::StreamBox::new(&core, "zerovc-screen-audio", props)
        .map_err(|e| format!("PipeWire StreamBox::new failed: {e}"))?;

    let tx_cb = tx.clone();
    let stop_cb = Arc::clone(stop);

    let _stream_listener = stream
        .add_local_listener_with_user_data(Vec::<i16>::with_capacity(SAMPLES_PER_CHUNK * 4))
        .process(move |stream, acc| {
            let Some(mut buffer) = stream.dequeue_buffer() else {
                return;
            };
            let datas = buffer.datas_mut();
            if datas.is_empty() {
                return;
            }
            let chunk = datas[0].chunk();
            if chunk.flags().contains(pw::spa::buffer::ChunkFlags::CORRUPTED) || chunk.size() == 0
            {
                return;
            }
            let chunk_size = chunk.size() as usize;
            let chunk_offset = chunk.offset() as usize;
            if let Some(slice) = datas[0].data() {
                let end = chunk_offset.saturating_add(chunk_size).min(slice.len());
                if end > chunk_offset {
                    let pcm_bytes = &slice[chunk_offset..end];
                    for pair in pcm_bytes.chunks_exact(2) {
                        acc.push(i16::from_le_bytes([pair[0], pair[1]]));
                    }
                    while acc.len() >= SAMPLES_PER_CHUNK {
                        let out: Vec<i16> = acc.drain(..SAMPLES_PER_CHUNK).collect();
                        if let Err(tokio::sync::mpsc::error::TrySendError::Closed(_)) =
                            tx_cb.try_send(out)
                        {
                            stop_cb.store(true, Ordering::Relaxed);
                            break;
                        }
                    }
                }
            }
        })
        .register()
        .map_err(|e| format!("PipeWire stream listener register failed: {e}"))?;

    let mut audio_info = AudioInfoRaw::new();
    audio_info.set_format(AudioFormat::S16LE);
    audio_info.set_rate(TARGET_SAMPLE_RATE);
    audio_info.set_channels(CHANNELS);

    let obj = pw::spa::pod::Object {
        type_: pw::spa::utils::SpaTypes::ObjectParamFormat.as_raw(),
        id: pw::spa::param::ParamType::EnumFormat.as_raw(),
        properties: audio_info.into(),
    };
    let pod_bytes: Vec<u8> = pw::spa::pod::serialize::PodSerializer::serialize(
        std::io::Cursor::new(Vec::new()),
        &pw::spa::pod::Value::Object(obj),
    )
    .map_err(|e| format!("Failed to serialize PipeWire audio format pod: {e}"))?
    .0
    .into_inner();
    let mut params = [Pod::from_bytes(&pod_bytes).ok_or("Invalid PipeWire audio pod")?];

    stream
        .connect(
            Direction::Input,
            None,
            pw::stream::StreamFlags::MAP_BUFFERS,
            &mut params,
        )
        .map_err(|e| format!("PipeWire stream connect failed: {e}"))?;

    #[derive(Default)]
    struct LinkState {
        our_node_id: Option<u32>,
        our_in_ports: HashMap<String, u32>,
        ext_nodes: HashSet<u32>,
        seen_nodes: HashSet<u32>,
        ext_out_ports: HashMap<u32, (u32, String)>,
        pending_ports: HashMap<u32, Vec<(u32, String, String)>>,
        linked_pairs: HashSet<(u32, u32)>,
        active_links: HashMap<(u32, u32), pw::link::Link>,
    }

    fn resolve_target_in_port(our_in_ports: &HashMap<String, u32>, channel: &str) -> Option<u32> {
        if let Some(&port_id) = our_in_ports.get(channel) {
            return Some(port_id);
        }
        // Wait until all capture channels are registered before falling back (e.g., MONO -> FL)
        // so an external FR port does not prematurely bind to FL before our FR port appears.
        if our_in_ports.len() >= CHANNELS as usize {
            return our_in_ports.get("FL").copied();
        }
        None
    }

    fn try_link_external_ports(core: &pw::core::CoreRc, state: &mut LinkState) {
        let Some(in_node) = state.our_node_id else {
            return;
        };
        if state.our_in_ports.is_empty() {
            return;
        }

        let mut pending = Vec::new();
        for (&ext_port_id, &(ext_node_id, ref channel)) in &state.ext_out_ports {
            let Some(in_port_id) = resolve_target_in_port(&state.our_in_ports, channel) else {
                continue;
            };
            if state.linked_pairs.contains(&(ext_port_id, in_port_id)) {
                continue;
            }
            pending.push((ext_node_id, ext_port_id, in_port_id));
        }

        for (ext_node_id, ext_port_id, in_port_id) in pending {
            let link_props = pw::properties::properties! {
                "link.output.node" => ext_node_id.to_string(),
                "link.output.port" => ext_port_id.to_string(),
                "link.input.node" => in_node.to_string(),
                "link.input.port" => in_port_id.to_string(),
            };
            if let Ok(link) = core.create_object::<pw::link::Link>("link-factory", &link_props) {
                state.linked_pairs.insert((ext_port_id, in_port_id));
                state.active_links.insert((ext_port_id, in_port_id), link);
            }
        }
    }

    let link_state = Rc::new(RefCell::new(LinkState::default()));
    let state_global = Rc::clone(&link_state);
    let state_remove = Rc::clone(&link_state);
    let node_name_reg = node_name.clone();
    let core_reg = core.clone();

    let _reg_listener = registry
        .add_listener_local()
        .global(move |global| {
            let Some(props) = global.props else {
                return;
            };
            let mut state = state_global.borrow_mut();
            if global.type_ == pw::types::ObjectType::Node {
                state.seen_nodes.insert(global.id);
                let pending = state.pending_ports.remove(&global.id).unwrap_or_default();

                if props.get("node.name") == Some(node_name_reg.as_str()) {
                    state.our_node_id = Some(global.id);
                    for (port_id, direction, channel) in pending {
                        if direction == "in" {
                            state.our_in_ports.insert(channel, port_id);
                        }
                    }
                    try_link_external_ports(&core_reg, &mut state);
                    return;
                }
                if props.get("media.class") != Some("Stream/Output/Audio") {
                    return;
                }
                let pid = props
                    .get("application.process.id")
                    .and_then(|s| s.parse::<u32>().ok())
                    .unwrap_or(0);
                // Never capture ZeroVC's own audio or any child process audio.
                if pid != 0 && is_in_process_tree(pid, self_pid) {
                    return;
                }
                state.ext_nodes.insert(global.id);
                for (port_id, direction, channel) in pending {
                    if direction == "out" {
                        state.ext_out_ports.insert(port_id, (global.id, channel));
                    }
                }
                try_link_external_ports(&core_reg, &mut state);
            } else if global.type_ == pw::types::ObjectType::Port {
                let Some(node_id) = props.get("node.id").and_then(|s| s.parse::<u32>().ok()) else {
                    return;
                };
                let direction = props.get("port.direction").unwrap_or("");
                let channel = props.get("audio.channel").unwrap_or("MONO").to_string();

                if Some(node_id) == state.our_node_id {
                    if direction == "in" {
                        state.our_in_ports.insert(channel, global.id);
                        try_link_external_ports(&core_reg, &mut state);
                    }
                } else if state.ext_nodes.contains(&node_id) {
                    if direction == "out" {
                        state.ext_out_ports.insert(global.id, (node_id, channel));
                        try_link_external_ports(&core_reg, &mut state);
                    }
                } else if !state.seen_nodes.contains(&node_id) {
                    state
                        .pending_ports
                        .entry(node_id)
                        .or_default()
                        .push((global.id, direction.to_string(), channel));
                }
            }
        })
        .global_remove(move |id| {
            let mut state = state_remove.borrow_mut();
            state.seen_nodes.remove(&id);
            state.pending_ports.remove(&id);

            if state.ext_nodes.remove(&id) {
                let removed_ports: Vec<u32> = state
                    .ext_out_ports
                    .iter()
                    .filter(|(_, (node_id, _))| *node_id == id)
                    .map(|(&port_id, _)| port_id)
                    .collect();
                for port_id in removed_ports {
                    state.ext_out_ports.remove(&port_id);
                    state.linked_pairs.retain(|&(ext_p, _)| ext_p != port_id);
                    state.active_links.retain(|&(ext_p, _), _| ext_p != port_id);
                }
            } else if state.ext_out_ports.remove(&id).is_some() {
                state.linked_pairs.retain(|&(ext_p, _)| ext_p != id);
                state.active_links.retain(|&(ext_p, _), _| ext_p != id);
            } else {
                let was_our_port = state.our_in_ports.values().any(|&p| p == id);
                if was_our_port {
                    state.our_in_ports.retain(|_, &mut p| p != id);
                    state.linked_pairs.retain(|&(_, in_p)| in_p != id);
                    state.active_links.retain(|&(_, in_p), _| in_p != id);
                }
            }
        })
        .register();

    let stop_timer = Arc::clone(stop);
    let ml_quit = mainloop.downgrade();
    let _timer = mainloop.loop_().add_timer(move |_| {
        if stop_timer.load(Ordering::Relaxed) {
            if let Some(ml) = ml_quit.upgrade() {
                ml.quit();
            }
        }
    });
    let _ = _timer.update_timer(
        Some(std::time::Duration::from_millis(50)),
        Some(std::time::Duration::from_millis(50)),
    );

    eprintln!("[PipeWire Audio] Started native capture loop -> 48000Hz Stereo i16");
    mainloop.run();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_is_in_process_tree() {
        let self_pid = std::process::id();
        assert!(is_in_process_tree(self_pid, self_pid));
        assert!(!is_in_process_tree(0, self_pid));
        assert!(!is_in_process_tree(self_pid, 0));
        if self_pid != 1 {
            assert!(!is_in_process_tree(1, self_pid));
        }
    }

    #[test]
    fn test_pipewire_audio_loop_starts_and_stops_cleanly() {
        let stop = Arc::new(AtomicBool::new(false));
        let stop_helper = Arc::clone(&stop);
        let (tx, _rx) = mpsc::channel::<Vec<i16>>(8);
        let (done_tx, done_rx) = std::sync::mpsc::channel::<Result<(), String>>();
        let self_pid = std::process::id();

        let loop_thread = std::thread::spawn(move || {
            let res = run_pipewire_audio_loop(self_pid, &stop, tx);
            let _ = done_tx.send(res);
        });

        let helper = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(150));
            stop_helper.store(true, Ordering::Relaxed);
        });

        let res = done_rx
            .recv_timeout(std::time::Duration::from_secs(5))
            .expect("run_pipewire_audio_loop timed out instead of stopping cleanly");
        let _ = helper.join();
        let _ = loop_thread.join();

        match res {
            Ok(()) => {}
            Err(err)
                if err.contains("PipeWire ContextRc init failed")
                    || err.contains("PipeWire Core connect_rc failed") =>
            {
                eprintln!("[test] Skipping live PipeWire assertion (unavailable): {err}");
            }
            Err(err) => panic!("unexpected PipeWire audio loop error: {err}"),
        }
    }
}
