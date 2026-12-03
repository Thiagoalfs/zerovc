use livekit::webrtc::audio_frame::AudioFrame;
use livekit::webrtc::audio_source::native::NativeAudioSource;
use std::borrow::Cow;
use std::ffi::c_void;
use std::mem::{size_of, ManuallyDrop};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;
use tokio::sync::mpsc;
use windows::core::{IUnknown, Interface, GUID, HRESULT, PCWSTR};
use windows::Win32::Foundation::{CloseHandle, E_NOINTERFACE, E_POINTER, HANDLE, HWND, S_OK};
use windows::Win32::Media::Audio::{
    eConsole, eRender, ActivateAudioInterfaceAsync, IActivateAudioInterfaceAsyncOperation,
    IActivateAudioInterfaceCompletionHandler, IActivateAudioInterfaceCompletionHandler_Vtbl,
    IAudioCaptureClient, IAudioClient, IMMDeviceEnumerator, MMDeviceEnumerator,
    AUDCLNT_BUFFERFLAGS_SILENT, AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM,
    AUDCLNT_STREAMFLAGS_EVENTCALLBACK, AUDCLNT_STREAMFLAGS_LOOPBACK,
    AUDIOCLIENT_ACTIVATION_PARAMS, AUDIOCLIENT_ACTIVATION_PARAMS_0,
    AUDIOCLIENT_ACTIVATION_TYPE_PROCESS_LOOPBACK, AUDIOCLIENT_PROCESS_LOOPBACK_PARAMS,
    PROCESS_LOOPBACK_MODE, PROCESS_LOOPBACK_MODE_EXCLUDE_TARGET_PROCESS_TREE,
    PROCESS_LOOPBACK_MODE_INCLUDE_TARGET_PROCESS_TREE, VIRTUAL_AUDIO_DEVICE_PROCESS_LOOPBACK,
    WAVEFORMATEX, WAVEFORMATEXTENSIBLE,
};
use windows::Win32::Media::KernelStreaming::WAVE_FORMAT_EXTENSIBLE;
use windows::Win32::Media::Multimedia::WAVE_FORMAT_IEEE_FLOAT;
use windows::Win32::System::Com::StructuredStorage::{
    PROPVARIANT, PROPVARIANT_0, PROPVARIANT_0_0, PROPVARIANT_0_0_0,
};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, IAgileObject, BLOB,
    CLSCTX_ALL, COINIT_MULTITHREADED,
};
use windows::Win32::System::Threading::{CreateEventW, SetEvent, WaitForSingleObject};
use windows::Win32::System::Variant::VT_BLOB;
use windows::Win32::UI::WindowsAndMessaging::{FindWindowExW, GetWindowThreadProcessId};

/// 10ms @ 48kHz stereo = 480 samples per channel, 960 i16 samples total
const TARGET_SAMPLE_RATE: u32 = 48_000;
const CHANNELS: u32 = 2;
const FRAMES_PER_CHUNK: usize = 480;
const SAMPLES_PER_CHUNK: usize = FRAMES_PER_CHUNK * CHANNELS as usize;

/// KSDATAFORMAT_SUBTYPE_IEEE_FLOAT: {00000003-0000-0010-8000-00aa00389b71}
const KSDATAFORMAT_SUBTYPE_IEEE_FLOAT: GUID =
    GUID::from_u128(0x0000_0003_0000_0010_8000_00aa_0038_9b71);

#[derive(Debug, Clone, Copy)]
struct AudioFormatSpec {
    sample_rate: u32,
    channels: usize,
    bits_per_sample: u16,
    bytes_per_frame: usize,
    is_float: bool,
}

impl AudioFormatSpec {
    unsafe fn from_waveformatex(pwfx: *const WAVEFORMATEX) -> Self {
        let wfx = &*pwfx;
        let sample_rate = wfx.nSamplesPerSec.max(1);
        let channels = (wfx.nChannels as usize).max(1);
        let bits_per_sample = wfx.wBitsPerSample;
        let bytes_per_frame = (wfx.nBlockAlign as usize).max(1);
        let w_tag = wfx.wFormatTag as u32;

        let is_float = if w_tag == WAVE_FORMAT_IEEE_FLOAT {
            true
        } else if w_tag == WAVE_FORMAT_EXTENSIBLE
            && (wfx.cbSize as usize)
                >= size_of::<WAVEFORMATEXTENSIBLE>() - size_of::<WAVEFORMATEX>()
        {
            let ext = &*(pwfx as *const WAVEFORMATEXTENSIBLE);
            let sub_format: GUID = ext.SubFormat;
            sub_format == KSDATAFORMAT_SUBTYPE_IEEE_FLOAT
        } else {
            false
        };

        Self {
            sample_rate,
            channels,
            bits_per_sample,
            bytes_per_frame,
            is_float,
        }
    }
}

struct AudioFormatConverter {
    spec: AudioFormatSpec,
    step: f64,
    phase: f64,
    input_stereo: Vec<f32>,
    output_accum: Vec<i16>,
}

impl AudioFormatConverter {
    fn new(spec: AudioFormatSpec) -> Self {
        Self {
            step: spec.sample_rate as f64 / TARGET_SAMPLE_RATE as f64,
            phase: 0.0,
            spec,
            input_stereo: Vec::with_capacity(2048),
            output_accum: Vec::with_capacity(SAMPLES_PER_CHUNK * 4),
        }
    }

    fn process_frames<F>(
        &mut self,
        data: Option<&[u8]>,
        num_frames: usize,
        silent: bool,
        mut on_chunk: F,
    ) where
        F: FnMut(Vec<i16>),
    {
        if num_frames == 0 {
            return;
        }

        self.input_stereo.resize(num_frames * 2, 0.0);

        if silent || data.is_none() {
            self.input_stereo.fill(0.0);
        } else if let Some(bytes) = data {
            let bytes_per_sample = (self.spec.bits_per_sample / 8) as usize;
            let ch = self.spec.channels;
            let bpf = self.spec.bytes_per_frame;

            for i in 0..num_frames {
                let frame_start = i * bpf;
                if frame_start + bpf > bytes.len() {
                    self.input_stereo[i * 2] = 0.0;
                    self.input_stereo[i * 2 + 1] = 0.0;
                    continue;
                }
                let frame = &bytes[frame_start..frame_start + bpf];
                let (left, right) =
                    decode_stereo_frame(frame, ch, bytes_per_sample, self.spec.is_float);
                self.input_stereo[i * 2] = left.clamp(-1.0, 1.0);
                self.input_stereo[i * 2 + 1] = right.clamp(-1.0, 1.0);
            }
        }

        while self.phase < num_frames as f64 {
            let idx = self.phase as usize;
            let frac = (self.phase - idx as f64) as f32;

            let cur_l = self.input_stereo[idx * 2];
            let cur_r = self.input_stereo[idx * 2 + 1];
            let next_idx = if idx + 1 < num_frames { idx + 1 } else { idx };
            let next_l = self.input_stereo[next_idx * 2];
            let next_r = self.input_stereo[next_idx * 2 + 1];

            let out_l = cur_l + frac * (next_l - cur_l);
            let out_r = cur_r + frac * (next_r - cur_r);

            self.output_accum
                .push((out_l.clamp(-1.0, 1.0) * 32767.0) as i16);
            self.output_accum
                .push((out_r.clamp(-1.0, 1.0) * 32767.0) as i16);

            self.phase += self.step;
        }

        self.phase -= num_frames as f64;

        while self.output_accum.len() >= SAMPLES_PER_CHUNK {
            let chunk: Vec<i16> = self.output_accum.drain(..SAMPLES_PER_CHUNK).collect();
            on_chunk(chunk);
        }
    }
}

#[inline]
fn read_f32_le(frame: &[u8], ch_idx: usize) -> f32 {
    let off = ch_idx * 4;
    if off + 4 <= frame.len() {
        f32::from_le_bytes([frame[off], frame[off + 1], frame[off + 2], frame[off + 3]])
    } else {
        0.0
    }
}

#[inline]
fn read_i16_le(frame: &[u8], ch_idx: usize) -> f32 {
    let off = ch_idx * 2;
    if off + 2 <= frame.len() {
        i16::from_le_bytes([frame[off], frame[off + 1]]) as f32 / 32768.0
    } else {
        0.0
    }
}

#[inline]
fn read_i24_le(frame: &[u8], ch_idx: usize) -> f32 {
    let off = ch_idx * 3;
    if off + 3 <= frame.len() {
        let mut val = (frame[off] as i32)
            | ((frame[off + 1] as i32) << 8)
            | ((frame[off + 2] as i32) << 16);
        if (val & 0x800000) != 0 {
            val |= !0x00FF_FFFF;
        }
        val as f32 / 8_388_608.0
    } else {
        0.0
    }
}

#[inline]
fn read_i32_le(frame: &[u8], ch_idx: usize) -> f32 {
    let off = ch_idx * 4;
    if off + 4 <= frame.len() {
        i32::from_le_bytes([frame[off], frame[off + 1], frame[off + 2], frame[off + 3]]) as f32
            / 2_147_483_648.0
    } else {
        0.0
    }
}

fn decode_stereo_frame(
    frame: &[u8],
    channels: usize,
    bytes_per_sample: usize,
    is_float: bool,
) -> (f32, f32) {
    if is_float && bytes_per_sample == 4 {
        match channels {
            1 => {
                let s = read_f32_le(frame, 0);
                (s, s)
            }
            2 => (read_f32_le(frame, 0), read_f32_le(frame, 1)),
            3 => {
                let c = 0.707 * read_f32_le(frame, 2);
                (read_f32_le(frame, 0) + c, read_f32_le(frame, 1) + c)
            }
            4 | 5 => (
                read_f32_le(frame, 0) + 0.707 * read_f32_le(frame, 2),
                read_f32_le(frame, 1) + 0.707 * read_f32_le(frame, 3),
            ),
            _ => {
                let c = 0.707 * read_f32_le(frame, 2);
                (
                    read_f32_le(frame, 0) + c + 0.707 * read_f32_le(frame, 4),
                    read_f32_le(frame, 1) + c + 0.707 * read_f32_le(frame, 5),
                )
            }
        }
    } else if !is_float && bytes_per_sample == 2 {
        if channels == 1 {
            let s = read_i16_le(frame, 0);
            (s, s)
        } else {
            (read_i16_le(frame, 0), read_i16_le(frame, 1))
        }
    } else if !is_float && bytes_per_sample == 3 {
        if channels == 1 {
            let s = read_i24_le(frame, 0);
            (s, s)
        } else {
            (read_i24_le(frame, 0), read_i24_le(frame, 1))
        }
    } else if !is_float && bytes_per_sample == 4 {
        if channels == 1 {
            let s = read_i32_le(frame, 0);
            (s, s)
        } else {
            (read_i32_le(frame, 0), read_i32_le(frame, 1))
        }
    } else {
        (0.0, 0.0)
    }
}

#[repr(C)]
struct AudioLoopbackActivator {
    vtable: *const IActivateAudioInterfaceCompletionHandler_Vtbl,
    ref_count: AtomicU32,
    event: HANDLE,
    result: Arc<Mutex<Option<Result<IAudioClient, HRESULT>>>>,
}

impl AudioLoopbackActivator {
    const VTABLE: IActivateAudioInterfaceCompletionHandler_Vtbl =
        IActivateAudioInterfaceCompletionHandler_Vtbl {
            base__: windows::core::IUnknown_Vtbl {
                QueryInterface: Self::query_interface,
                AddRef: Self::add_ref,
                Release: Self::release,
            },
            ActivateCompleted: Self::activate_completed,
        };

    unsafe fn new_handler(
        event: HANDLE,
    ) -> (
        IActivateAudioInterfaceCompletionHandler,
        Arc<Mutex<Option<Result<IAudioClient, HRESULT>>>>,
    ) {
        let result = Arc::new(Mutex::new(None));
        let raw = Box::into_raw(Box::new(Self {
            vtable: &Self::VTABLE,
            ref_count: AtomicU32::new(1),
            event,
            result: Arc::clone(&result),
        }));
        let handler = IActivateAudioInterfaceCompletionHandler::from_raw(raw as *mut c_void);
        (handler, result)
    }

    unsafe extern "system" fn query_interface(
        this: *mut c_void,
        iid: *const GUID,
        interface: *mut *mut c_void,
    ) -> HRESULT {
        if interface.is_null() {
            return E_POINTER;
        }
        if iid.is_null() {
            *interface = std::ptr::null_mut();
            return E_NOINTERFACE;
        }
        let target = *iid;
        if target == IUnknown::IID
            || target == IActivateAudioInterfaceCompletionHandler::IID
            || target == IAgileObject::IID
        {
            Self::add_ref(this);
            *interface = this;
            S_OK
        } else {
            *interface = std::ptr::null_mut();
            E_NOINTERFACE
        }
    }

    unsafe extern "system" fn add_ref(this: *mut c_void) -> u32 {
        let obj = &*(this as *const Self);
        obj.ref_count.fetch_add(1, Ordering::Relaxed) + 1
    }

    unsafe extern "system" fn release(this: *mut c_void) -> u32 {
        let obj = &*(this as *const Self);
        let prev = obj.ref_count.fetch_sub(1, Ordering::Release);
        if prev == 1 {
            std::sync::atomic::fence(Ordering::Acquire);
            let boxed = Box::from_raw(this as *mut Self);
            if !boxed.event.is_invalid() {
                let _ = CloseHandle(boxed.event);
            }
            drop(boxed);
        }
        prev.saturating_sub(1)
    }

    unsafe extern "system" fn activate_completed(
        this: *mut c_void,
        activate_op: *mut c_void,
    ) -> HRESULT {
        let obj = &*(this as *const Self);
        let res = if activate_op.is_null() {
            Err(HRESULT(-1))
        } else {
            let op = ManuallyDrop::new(IActivateAudioInterfaceAsyncOperation::from_raw(activate_op));
            let mut hr_activate = HRESULT(0);
            let mut iface: Option<IUnknown> = None;
            if let Err(err) = op.GetActivateResult(&mut hr_activate, &mut iface) {
                Err(err.code())
            } else if hr_activate.is_err() {
                Err(hr_activate)
            } else if let Some(unk) = iface {
                unk.cast::<IAudioClient>().map_err(|e| e.code())
            } else {
                Err(HRESULT(-1))
            }
        };

        if let Ok(mut guard) = obj.result.lock() {
            *guard = Some(res);
        }
        let _ = SetEvent(obj.event);
        S_OK
    }
}

fn get_real_process_id_from_window(hwnd_val: usize) -> u32 {
    if hwnd_val == 0 {
        return 0;
    }
    let hwnd = HWND(hwnd_val as *mut c_void);
    let mut pid = 0u32;
    unsafe {
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        if pid == 0 {
            return 0;
        }
        let class_name: Vec<u16> = "Windows.UI.Core.CoreWindow\0".encode_utf16().collect();
        if let Ok(child) = FindWindowExW(Some(hwnd), None, PCWSTR(class_name.as_ptr()), None) {
            if !child.0.is_null() {
                let mut child_pid = 0u32;
                GetWindowThreadProcessId(child, Some(&mut child_pid));
                if child_pid != 0 {
                    return child_pid;
                }
            }
        }
    }
    pid
}

unsafe fn get_default_device_mix_format() -> Option<*mut WAVEFORMATEX> {
    let enumerator: IMMDeviceEnumerator =
        CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).ok()?;
    let device = enumerator.GetDefaultAudioEndpoint(eRender, eConsole).ok()?;
    let client: IAudioClient = device.Activate(CLSCTX_ALL, None).ok()?;
    client.GetMixFormat().ok()
}

fn fallback_stereo_f32_format() -> WAVEFORMATEX {
    let n_channels = 2u16;
    let w_bits_per_sample = 32u16;
    let n_block_align = (n_channels * w_bits_per_sample) / 8;
    WAVEFORMATEX {
        wFormatTag: WAVE_FORMAT_IEEE_FLOAT as u16,
        nChannels: n_channels,
        nSamplesPerSec: TARGET_SAMPLE_RATE,
        nAvgBytesPerSec: TARGET_SAMPLE_RATE * n_block_align as u32,
        nBlockAlign: n_block_align,
        wBitsPerSample: w_bits_per_sample,
        cbSize: 0,
    }
}

unsafe fn run_capture_loop(
    client: &IAudioClient,
    event: HANDLE,
    pwfx: *const WAVEFORMATEX,
    stop: &Arc<AtomicBool>,
    tx: &mpsc::Sender<Vec<i16>>,
) -> Result<(), String> {
    let capture_client: IAudioCaptureClient = client
        .GetService()
        .map_err(|e| format!("GetService IAudioCaptureClient failed: {e}"))?;

    let spec = AudioFormatSpec::from_waveformatex(pwfx);
    let mut converter = AudioFormatConverter::new(spec);

    client
        .Start()
        .map_err(|e| format!("AudioClient Start failed: {e}"))?;

    eprintln!("[WASAPI Capture] Started capture loop -> 48000Hz Stereo i16");

    let mut last_active = Instant::now();
    let mut send_chunk = |chunk: Vec<i16>| {
        if let Err(tokio::sync::mpsc::error::TrySendError::Closed(_)) = tx.try_send(chunk) {
            stop.store(true, Ordering::Relaxed);
        }
    };

    while !stop.load(Ordering::Relaxed) {
        WaitForSingleObject(event, 15);

        let mut had_packets = false;
        while let Ok(packet_len) = capture_client.GetNextPacketSize() {
            if packet_len == 0 {
                break;
            }
            let mut data_ptr: *mut u8 = std::ptr::null_mut();
            let mut num_frames = 0u32;
            let mut flags = 0u32;
            if capture_client
                .GetBuffer(&mut data_ptr, &mut num_frames, &mut flags, None, None)
                .is_ok()
            {
                let silent =
                    (flags & (AUDCLNT_BUFFERFLAGS_SILENT.0 as u32)) != 0 || data_ptr.is_null();
                let byte_len = (num_frames as usize).saturating_mul(spec.bytes_per_frame);
                let slice = if !silent && byte_len > 0 {
                    Some(std::slice::from_raw_parts(data_ptr, byte_len))
                } else {
                    None
                };
                converter.process_frames(slice, num_frames as usize, silent, &mut send_chunk);
                let _ = capture_client.ReleaseBuffer(num_frames);
                had_packets = true;
                last_active = Instant::now();
            } else {
                break;
            }
        }

        if !had_packets && last_active.elapsed().as_millis() >= 20 {
            send_chunk(vec![0i16; SAMPLES_PER_CHUNK]);
            last_active = Instant::now();
        }
    }

    let _ = client.Stop();
    Ok(())
}

unsafe fn start_process_loopback(
    target_pid: u32,
    loopback_mode: PROCESS_LOOPBACK_MODE,
    stop: &Arc<AtomicBool>,
    tx: &mpsc::Sender<Vec<i16>>,
) -> Result<(), String> {
    let completed_event = CreateEventW(None, false, false, None)
        .map_err(|e| format!("CreateEventW failed: {e}"))?;

    let mut params = AUDIOCLIENT_ACTIVATION_PARAMS {
        ActivationType: AUDIOCLIENT_ACTIVATION_TYPE_PROCESS_LOOPBACK,
        Anonymous: AUDIOCLIENT_ACTIVATION_PARAMS_0 {
            ProcessLoopbackParams: AUDIOCLIENT_PROCESS_LOOPBACK_PARAMS {
                TargetProcessId: target_pid,
                ProcessLoopbackMode: loopback_mode,
            },
        },
    };

    // Wrap PROPVARIANT in ManuallyDrop so PropVariantClear never CoTaskMemFrees our stack buffer.
    let activate_params = ManuallyDrop::new(PROPVARIANT {
        Anonymous: PROPVARIANT_0 {
            Anonymous: ManuallyDrop::new(PROPVARIANT_0_0 {
                vt: VT_BLOB,
                wReserved1: 0,
                wReserved2: 0,
                wReserved3: 0,
                Anonymous: PROPVARIANT_0_0_0 {
                    blob: BLOB {
                        cbSize: size_of::<AUDIOCLIENT_ACTIVATION_PARAMS>() as u32,
                        pBlobData: (&mut params as *mut AUDIOCLIENT_ACTIVATION_PARAMS) as *mut u8,
                    },
                },
            }),
        },
    });

    let (handler, activator_result) = AudioLoopbackActivator::new_handler(completed_event);

    let op_res = ActivateAudioInterfaceAsync(
        VIRTUAL_AUDIO_DEVICE_PROCESS_LOOPBACK,
        &IAudioClient::IID,
        Some(&*activate_params as *const PROPVARIANT),
        &handler,
    );

    if let Err(err) = op_res {
        return Err(format!("ActivateAudioInterfaceAsync failed: {err}"));
    }
    let _op = op_res.unwrap();

    WaitForSingleObject(completed_event, 3000);

    let client = match activator_result.lock().ok().and_then(|mut g| g.take()) {
        Some(Ok(c)) => c,
        Some(Err(hr)) => return Err(format!("Process loopback activation failed: {hr:?}")),
        None => return Err("Process loopback activation timed out".to_string()),
    };

    let mix_format = client
        .GetMixFormat()
        .ok()
        .or_else(|| get_default_device_mix_format());
    let fallback_fmt = fallback_stereo_f32_format();
    let hns_buffer_duration: i64 = 200_000;

    let mut active_format: Option<*const WAVEFORMATEX> = None;

    if let Some(pf) = mix_format {
        let ok = client
            .Initialize(
                AUDCLNT_SHAREMODE_SHARED,
                AUDCLNT_STREAMFLAGS_LOOPBACK | AUDCLNT_STREAMFLAGS_EVENTCALLBACK,
                hns_buffer_duration,
                0,
                pf,
                None,
            )
            .is_ok()
            || client
                .Initialize(
                    AUDCLNT_SHAREMODE_SHARED,
                    AUDCLNT_STREAMFLAGS_LOOPBACK
                        | AUDCLNT_STREAMFLAGS_EVENTCALLBACK
                        | AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM,
                    hns_buffer_duration,
                    0,
                    pf,
                    None,
                )
                .is_ok();
        if ok {
            active_format = Some(pf as *const WAVEFORMATEX);
        }
    }

    if active_format.is_none() {
        let init_fallback = client.Initialize(
            AUDCLNT_SHAREMODE_SHARED,
            AUDCLNT_STREAMFLAGS_LOOPBACK
                | AUDCLNT_STREAMFLAGS_EVENTCALLBACK
                | AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM,
            hns_buffer_duration,
            0,
            &fallback_fmt,
            None,
        );
        if init_fallback.is_ok() {
            active_format = Some(&fallback_fmt as *const WAVEFORMATEX);
        } else if let Err(err) = init_fallback {
            if let Some(pf) = mix_format {
                CoTaskMemFree(Some(pf as *const c_void));
            }
            return Err(format!("IAudioClient Initialize failed: {err}"));
        }
    }

    let samples_event = match CreateEventW(None, false, false, None) {
        Ok(ev) => ev,
        Err(e) => {
            if let Some(pf) = mix_format {
                CoTaskMemFree(Some(pf as *const c_void));
            }
            return Err(format!("CreateEventW samples failed: {e}"));
        }
    };
    let _ = client.SetEventHandle(samples_event);

    let loop_res = run_capture_loop(&client, samples_event, active_format.unwrap(), stop, tx);

    let _ = CloseHandle(samples_event);
    if let Some(pf) = mix_format {
        CoTaskMemFree(Some(pf as *const c_void));
    }
    loop_res
}

unsafe fn start_classic_default_endpoint_loopback(
    stop: &Arc<AtomicBool>,
    tx: &mpsc::Sender<Vec<i16>>,
) -> Result<(), String> {
    // Non-fatal fallback diagnostic; stream readiness is confirmed by Started capture loop below.
    eprintln!("[WASAPI Capture] Mode: FULL SCREEN DEFAULT ENDPOINT LOOPBACK (Fallback)");

    let enumerator: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)
        .map_err(|e| format!("CoCreateInstance MMDeviceEnumerator failed: {e}"))?;
    let device = enumerator
        .GetDefaultAudioEndpoint(eRender, eConsole)
        .map_err(|e| format!("GetDefaultAudioEndpoint failed: {e}"))?;
    let client: IAudioClient = device
        .Activate(CLSCTX_ALL, None)
        .map_err(|e| format!("Device Activate IAudioClient failed: {e}"))?;

    let mix_format = client
        .GetMixFormat()
        .map_err(|e| format!("GetMixFormat failed: {e}"))?;

    let hns_buffer_duration: i64 = 200_000;
    let init_res = client
        .Initialize(
            AUDCLNT_SHAREMODE_SHARED,
            AUDCLNT_STREAMFLAGS_LOOPBACK | AUDCLNT_STREAMFLAGS_EVENTCALLBACK,
            hns_buffer_duration,
            0,
            mix_format,
            None,
        )
        .or_else(|_| {
            client.Initialize(
                AUDCLNT_SHAREMODE_SHARED,
                AUDCLNT_STREAMFLAGS_LOOPBACK
                    | AUDCLNT_STREAMFLAGS_EVENTCALLBACK
                    | AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM,
                hns_buffer_duration,
                0,
                mix_format,
                None,
            )
        });

    if let Err(err) = init_res {
        CoTaskMemFree(Some(mix_format as *const c_void));
        return Err(format!("Initialize classic loopback failed: {err}"));
    }

    let samples_event = match CreateEventW(None, false, false, None) {
        Ok(ev) => ev,
        Err(e) => {
            CoTaskMemFree(Some(mix_format as *const c_void));
            return Err(format!("CreateEventW samples failed: {e}"));
        }
    };
    let _ = client.SetEventHandle(samples_event);

    let loop_res = run_capture_loop(&client, samples_event, mix_format, stop, tx);

    let _ = CloseHandle(samples_event);
    CoTaskMemFree(Some(mix_format as *const c_void));
    loop_res
}

fn parse_window_hwnd(source_id: &str) -> Option<usize> {
    let rest = source_id.strip_prefix("window:")?;
    let hwnd_str = rest.split(':').next()?;
    if let Some(hex) = hwnd_str
        .strip_prefix("0x")
        .or_else(|| hwnd_str.strip_prefix("0X"))
    {
        usize::from_str_radix(hex, 16).ok()
    } else {
        hwnd_str.parse::<usize>().ok()
    }
}

pub async fn run_audio_capture(
    source_id: String,
    source: NativeAudioSource,
    stop: Arc<AtomicBool>,
) -> Result<(), String> {
    let self_pid = std::process::id();
    let (tx, mut rx) = mpsc::channel::<Vec<i16>>(8);
    let t_stop = Arc::clone(&stop);

    let capture_thread = std::thread::Builder::new()
        .name("wasapi-loopback".to_string())
        .spawn(move || unsafe {
            let hr = CoInitializeEx(None, COINIT_MULTITHREADED);
            let com_initialized = hr.is_ok();

            let target_pid = parse_window_hwnd(&source_id)
                .map(get_real_process_id_from_window)
                .unwrap_or(0);

            let res = if source_id.starts_with("window:") && target_pid != 0 {
                eprintln!("[WASAPI Capture] Mode: INCLUDE Target Process PID: {target_pid}");
                match start_process_loopback(
                    target_pid,
                    PROCESS_LOOPBACK_MODE_INCLUDE_TARGET_PROCESS_TREE,
                    &t_stop,
                    &tx,
                ) {
                    Ok(()) => Ok(()),
                    Err(err) => {
                        eprintln!(
                            "[WASAPI Capture] Window process loopback failed ({err}), falling back to full screen exclude mode."
                        );
                        match start_process_loopback(
                            self_pid,
                            PROCESS_LOOPBACK_MODE_EXCLUDE_TARGET_PROCESS_TREE,
                            &t_stop,
                            &tx,
                        ) {
                            Ok(()) => Ok(()),
                            Err(err2) => {
                                eprintln!(
                                    "[WASAPI Capture] Process loopback EXCLUDE failed ({err2}), falling back to classic loopback."
                                );
                                start_classic_default_endpoint_loopback(&t_stop, &tx)
                            }
                        }
                    }
                }
            } else {
                eprintln!("[WASAPI Capture] Mode: EXCLUDE ZeroVC Root PID: {self_pid}");
                match start_process_loopback(
                    self_pid,
                    PROCESS_LOOPBACK_MODE_EXCLUDE_TARGET_PROCESS_TREE,
                    &t_stop,
                    &tx,
                ) {
                    Ok(()) => Ok(()),
                    Err(err) => {
                        eprintln!(
                            "[WASAPI Capture] Process loopback EXCLUDE failed ({err}), falling back to classic loopback."
                        );
                        start_classic_default_endpoint_loopback(&t_stop, &tx)
                    }
                }
            };

            if let Err(err) = res {
                eprintln!("[WASAPI Capture] Capture thread exited with error: {err}");
            }

            if com_initialized {
                CoUninitialize();
            }
        })
        .map_err(|e| format!("Failed to spawn WASAPI loopback thread: {e}"))?;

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
        let _ = capture_thread.join();
    })
    .await;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decode_stereo_frame_handles_multichannel_float_and_pcm() {
        let quad: Vec<u8> = [0.5_f32, -0.5_f32, 0.2_f32, -0.2_f32]
            .iter()
            .flat_map(|f| f.to_le_bytes())
            .collect();
        let (l, r) = decode_stereo_frame(&quad, 4, 4, true);
        assert!((l - (0.5 + 0.707 * 0.2)).abs() < 1e-5);
        assert!((r - (-0.5 - 0.707 * 0.2)).abs() < 1e-5);

        let i24_bytes = [0x00u8, 0x00, 0x40, 0x00, 0x00, 0xC0];
        let (l24, r24) = decode_stereo_frame(&i24_bytes, 2, 3, false);
        assert!((l24 - 0.5).abs() < 1e-4);
        assert!((r24 + 0.5).abs() < 1e-4);
    }

    #[test]
    fn converter_resamples_44100_to_48000_in_10ms_chunks() {
        let spec = AudioFormatSpec {
            sample_rate: 44_100,
            channels: 2,
            bits_per_sample: 32,
            bytes_per_frame: 8,
            is_float: true,
        };
        let mut conv = AudioFormatConverter::new(spec);
        let mut raw = Vec::with_capacity(441 * 8);
        for _ in 0..441 {
            raw.extend_from_slice(&0.5_f32.to_le_bytes());
            raw.extend_from_slice(&(-0.5_f32).to_le_bytes());
        }
        let mut chunks = Vec::new();
        conv.process_frames(Some(&raw), 441, false, |c| chunks.push(c));
        assert_eq!(chunks.len(), 1);
        assert_eq!(chunks[0].len(), SAMPLES_PER_CHUNK);
    }

    #[test]
    fn parse_window_hwnd_supports_decimal_and_hex() {
        assert_eq!(parse_window_hwnd("window:12345:0"), Some(12345));
        assert_eq!(parse_window_hwnd("window:0x1A2B:0"), Some(0x1A2B));
        assert_eq!(parse_window_hwnd("screen:0:0"), None);
    }

    #[test]
    #[ignore = "Requires live Windows audio endpoint (run locally with -- --ignored)"]
    fn live_wasapi_process_loopback_exclude_streams_10ms_chunks() {
        let stop = Arc::new(AtomicBool::new(false));
        let stop_bg = Arc::clone(&stop);
        let (tx, mut rx) = mpsc::channel::<Vec<i16>>(16);
        let self_pid = std::process::id();

        let handle = std::thread::spawn(move || unsafe {
            let hr = CoInitializeEx(None, COINIT_MULTITHREADED);
            let res = start_process_loopback(
                self_pid,
                PROCESS_LOOPBACK_MODE_EXCLUDE_TARGET_PROCESS_TREE,
                &stop_bg,
                &tx,
            );
            if hr.is_ok() {
                CoUninitialize();
            }
            res
        });

        let mut received = 0usize;
        let deadline = Instant::now() + std::time::Duration::from_millis(800);
        while Instant::now() < deadline && received < 3 {
            if let Ok(chunk) = rx.try_recv() {
                assert_eq!(chunk.len(), SAMPLES_PER_CHUNK);
                received += 1;
            } else {
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
        }

        stop.store(true, Ordering::Relaxed);
        let res = handle.join().expect("wasapi thread panicked");
        assert!(res.is_ok(), "WASAPI process loopback failed: {res:?}");
        assert!(received >= 1, "Expected at least 1 10ms PCM chunk, got {received}");
    }
}
