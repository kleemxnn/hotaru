//! The H.264 encoder for sharing: the best one installed (the GPU's when there is one), set up
//! for live streaming.

use anyhow::{Result, anyhow};
use gstreamer as gst;

use crate::util::set_if_supported;

/// Encoders in order of preference. The first two use the NVIDIA GPU, the last one the CPU.
#[cfg(not(target_os = "windows"))]
const ENCODERS: &[&str] = &["nvautogpuh264enc", "nvh264enc", "x264enc"];
/// Windows: NVIDIA, Intel (Quick Sync), AMD, then whatever Media Foundation offers, then the CPU.
/// All but x264 take the captured D3D11 textures directly.
#[cfg(target_os = "windows")]
const ENCODERS: &[&str] = &["nvd3d11h264enc", "qsvh264enc", "amfh264enc", "mfh264enc", "x264enc"];

/// Whether this encoder takes frames straight from GPU memory (the capture's OpenGL textures on
/// Linux, D3D11 textures on Windows), so they never have to be copied to the CPU.
pub fn takes_gpu_frames(encoder_name: &str) -> bool {
    if cfg!(target_os = "windows") { encoder_name != "x264enc" } else { encoder_name.starts_with("nv") }
}

/// The H.264 profile every browser can decode (Firefox needs constrained baseline).
/// Media Foundation only names it "baseline".
pub fn webrtc_profile(encoder_name: &str) -> &'static str {
    if encoder_name == "mfh264enc" { "baseline" } else { "constrained-baseline" }
}

/// The one that worked, once found (testing takes a moment: once per run).
static PICKED: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

/// The given encoder, or the best one that works. Installed isn't enough: GStreamer remembers
/// the GPU's encoders from when its driver could run them (another driver since, like nouveau
/// instead of NVIDIA's, or a driver update), and such an encoder makes nothing at all, so
/// nobody would see the share. Each is tried on a few frames first.
pub fn pick_encoder(explicit: Option<&str>) -> Result<String> {
    if let Some(name) = explicit {
        return Ok(name.to_string());
    }
    let mut picked = PICKED.lock().unwrap();
    if let Some(name) = picked.as_ref() {
        return Ok(name.clone());
    }
    for name in ENCODERS.iter().filter(|name| gst::ElementFactory::find(name).is_some()) {
        match works(name) {
            Ok(()) => {
                eprintln!("[media] encoder: {name}");
                *picked = Some(name.to_string());
                return Ok(name.to_string());
            }
            Err(e) => eprintln!("[media] the {name} encoder doesn't work here, trying the next: {e:#}"),
        }
    }
    Err(anyhow!("no working H.264 encoder found (install gst-plugins-ugly for x264)"))
}

/// Can this encoder actually make H.264 here? A few small test frames through it.
fn works(name: &str) -> Result<()> {
    use gstreamer::prelude::*;
    if name == "x264enc" {
        return Ok(()); // the CPU's: nothing to go wrong
    }
    let pipeline = gst::parse::launch(&format!(
        "videotestsrc num-buffers=5 ! video/x-raw,width=320,height=240,framerate=30/1 ! videoconvert ! {name} ! h264parse ! fakesink"
    ))?
    .downcast::<gst::Pipeline>()
    .map_err(|_| anyhow!("not a pipeline"))?;
    pipeline.set_state(gst::State::Playing)?;
    let bus = pipeline.bus().ok_or_else(|| anyhow!("no bus"))?;
    let result = match bus.timed_pop_filtered(gst::ClockTime::from_seconds(5), &[gst::MessageType::Eos, gst::MessageType::Error]) {
        Some(msg) => match msg.view() {
            gst::MessageView::Eos(_) => Ok(()),
            gst::MessageView::Error(e) => Err(anyhow!("{}", e.error())),
            _ => unreachable!(),
        },
        None => Err(anyhow!("made nothing in 5 s")),
    };
    let _ = pipeline.set_state(gst::State::Null);
    result
}

/// Low-latency settings for live sharing: constant bitrate, no B-frames, a keyframe every 2 s.
pub fn configure_encoder(enc: &gst::Element, encoder_name: &str, bitrate_kbps: u32) {
    let kbps = bitrate_kbps.to_string();
    let settings: &[(&str, &str)] = match encoder_name {
        // new NVIDIA elements (GStreamer ≥ 1.22)
        "nvautogpuh264enc" | "nvcudah264enc" | "nvd3d11h264enc" => &[
            ("bitrate", &kbps), ("rc-mode", "cbr"), ("preset", "p4"), ("tune", "ultra-low-latency"),
            ("bframes", "0"), ("gop-size", "120"), ("zerolatency", "true"),
        ],
        "nvh264enc" => &[
            ("bitrate", &kbps), ("rc-mode", "cbr"), ("preset", "low-latency-hq"), ("zerolatency", "true"),
            ("bframes", "0"), ("gop-size", "120"),
        ],
        "x264enc" => &[("bitrate", &kbps), ("tune", "zerolatency"), ("speed-preset", "veryfast"), ("key-int-max", "120")],
        // Intel Quick Sync (Windows)
        "qsvh264enc" => &[("bitrate", &kbps), ("rate-control", "cbr"), ("gop-size", "120"), ("b-frames", "0")],
        // AMD (Windows)
        "amfh264enc" => &[("bitrate", &kbps), ("rate-control", "cbr"), ("usage", "low-latency"), ("gop-size", "120")],
        // Media Foundation: whatever GPU encoder Windows has
        "mfh264enc" => &[("bitrate", &kbps), ("rc-mode", "cbr"), ("low-latency", "true"), ("bframes", "0"), ("gop-size", "120")],
        _ => &[],
    };
    for (name, value) in settings {
        set_if_supported(enc, name, value);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_encoders_that_make_something_are_picked() {
        gst::init().unwrap();
        assert!(works("x264enc").is_ok());
        assert!(works("nosuchh264enc").is_err()); // (stands in for one that can't run here)
        assert!(works("identity").is_err()); // runs, but makes no H.264
        let name = pick_encoder(None).unwrap();
        assert!(ENCODERS.contains(&name.as_str()));
    }
}
