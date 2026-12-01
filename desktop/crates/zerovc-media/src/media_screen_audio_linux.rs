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

    let accum = Rc::new(RefCell::new(Vec::<i16>::with_capacity(SAMPLES_PER_CHUNK * 4)));
    let accum_cb = Rc::clone(&accum);
    let tx_cb = tx.clone();
    let stop_cb = Arc::clone(stop);

    let _stream_listener = stream
        .add_local_listener_with_user_data(())
        .process(move |stream, _| {
            let Some(mut buffer) = stream.dequeue_buffer() else {
                return;
            };
            let datas = buffer.datas_mut();
            if datas.is_empty() {
                return;
            }
            let chunk_size = datas[0].chunk().size() as usize;
            let chunk_offset = datas[0].chunk().offset() as usize;
            if let Some(slice) = datas[0].data() {
                let end = (chunk_offset + chunk_size).min(slice.len());
                if end > chunk_offset {
                    let pcm_bytes = &slice[chunk_offset..end];
                    let mut acc = accum_cb.borrow_mut();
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
            pw::stream::StreamFlags::MAP_BUFFERS | pw::stream::StreamFlags::RT_PROCESS,
            &mut params,
        )
        .map_err(|e| format!("PipeWire stream connect failed: {e}"))?;

    let external_nodes = Rc::new(RefCell::new(HashSet::<u32>::new()));
    let our_in_ports = Rc::new(RefCell::new(HashMap::<String, u32>::new()));
    let active_links = Rc::new(RefCell::new(Vec::<pw::link::Link>::new()));

    let ext_nodes_reg = Rc::clone(&external_nodes);
    let in_ports_reg = Rc::clone(&our_in_ports);
    let links_reg = Rc::clone(&active_links);
    let node_name_reg = node_name.clone();
    let core_reg = core.clone();
    let our_node_id = Rc::new(RefCell::new(None::<u32>));
    let our_node_id_reg = Rc::clone(&our_node_id);

    let _reg_listener = registry
        .add_listener_local()
        .global(move |global| {
            let Some(props) = global.props else {
                return;
            };
            if global.type_ == pw::types::ObjectType::Node {
                if props.get("node.name") == Some(node_name_reg.as_str()) {
                    *our_node_id_reg.borrow_mut() = Some(global.id);
                    return;
                }
                if props.get("media.class") != Some("Stream/Output/Audio") {
                    return;
                }
                let pid = props
                    .get("application.process.id")
                    .and_then(|s| s.parse::<u32>().ok())
                    .unwrap_or(0);
                if pid != 0 && is_in_process_tree(pid, self_pid) {
                    return;
                }
                ext_nodes_reg.borrow_mut().insert(global.id);
            } else if global.type_ == pw::types::ObjectType::Port {
                let Some(node_id) = props.get("node.id").and_then(|s| s.parse::<u32>().ok()) else {
                    return;
                };
                let direction = props.get("port.direction").unwrap_or("");
                let channel = props.get("audio.channel").unwrap_or("MONO").to_string();

                if Some(node_id) == *our_node_id_reg.borrow() && direction == "in" {
                    in_ports_reg.borrow_mut().insert(channel, global.id);
                } else if direction == "out" && ext_nodes_reg.borrow().contains(&node_id) {
                    let target_port = {
                        let ports = in_ports_reg.borrow();
                        ports
                            .get(&channel)
                            .or_else(|| ports.get("FL"))
                            .copied()
                    };
                    if let (Some(in_node), Some(in_port)) = (*our_node_id_reg.borrow(), target_port)
                    {
                        let link_props = pw::properties::properties! {
                            "link.output.node" => node_id.to_string(),
                            "link.output.port" => global.id.to_string(),
                            "link.input.node" => in_node.to_string(),
                            "link.input.port" => in_port.to_string(),
                        };
                        if let Ok(link) =
                            core_reg.create_object::<pw::link::Link>("link-factory", &link_props)
                        {
                            links_reg.borrow_mut().push(link);
                        }
                    }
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
