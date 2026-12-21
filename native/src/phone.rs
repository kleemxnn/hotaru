//! A phone as our microphone (PROTOCOL.md: Phone as a microphone).
//!
//! The window shows a code; the phone app types it in. Both turn the code into the same private
//! room (`link`), where the phone joins voice like anywhere else. We're there too, in a room of
//! our own (`Options::phone_link`), and the phone's voice isn't played: it's decoded (`feed`)
//! into the microphone (`source`), so every room we're in hears it as our own voice, through
//! the same volume, noise suppression, mute and push-to-talk. Nobody else needs to know.

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use anyhow::{Context, Result};
use base64::Engine;
use gstreamer as gst;
use gstreamer::prelude::*;
use gstreamer_app as gst_app;
use sha2::{Digest, Sha256};

/// No 0/O or 1/I to mix up: 32 characters, 5 bits each, 8 of them.
const ALPHABET: &[u8] = b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789";
const RAW: &str = "audio/x-raw,format=S16LE,layout=interleaved,rate=48000,channels=1";

/// A phone is connected: the microphone is the phone (until it goes).
static LINKED: AtomicBool = AtomicBool::new(false);
/// The microphone's input from the phone, while a microphone is open on it.
static INPUT: Mutex<Option<gst_app::AppSrc>> = Mutex::new(None);
/// Who's feeding it (one phone at a time).
static FEEDER: Mutex<Option<String>> = Mutex::new(None);

/// A new code, as shown: "K7QF-M2XA".
pub fn new_code() -> String {
    let mut bytes = [0u8; 8];
    getrandom::fill(&mut bytes).expect("random numbers");
    let chars: String = bytes.iter().map(|b| ALPHABET[(b & 31) as usize] as char).collect();
    format!("{}-{}", &chars[..4], &chars[4..])
}

/// The code as typed, the way both sides read it ("k7qf m2xa" → "K7QFM2XA"); None if it can't be one.
pub fn normalize(code: &str) -> Option<String> {
    let c: String = code.chars().filter(|c| c.is_ascii_alphanumeric()).map(|c| c.to_ascii_uppercase()).collect();
    (c.len() == 8 && c.bytes().all(|b| ALPHABET.contains(&b))).then_some(c)
}

/// The code's room on this server: "phone-mic." and a key made from the code (the same on the phone).
pub fn link(server: &str, code: &str) -> Option<String> {
    let code = normalize(code)?;
    let hash = Sha256::digest(format!("hotaru phone mic {code}").as_bytes());
    let secret = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(&hash[..16]);
    Some(format!("{}/#phone-mic.{secret}", server.trim_end_matches('/')))
}

/// Is the microphone the phone now?
pub fn linked() -> bool {
    LINKED.load(Ordering::SeqCst)
}

pub fn set_linked(on: bool) {
    LINKED.store(on, Ordering::SeqCst);
    if !on {
        *FEEDER.lock().unwrap() = None;
    }
}

/// The microphone, when it's the phone: its voice, over silence (so the sound keeps going, and
/// the meters with it, when the phone is quiet or drops out for a moment).
pub fn source() -> Result<gst::Element> {
    let bin = gst::parse::bin_from_description(
        &format!(
            "audiomixer name=phonemix latency=60000000 ! audioconvert name=phoneout \
             audiotestsrc is-live=true wave=silence ! {RAW} ! phonemix. \
             appsrc name=phonein is-live=true do-timestamp=true format=time caps={RAW} ! queue max-size-time=200000000 leaky=downstream ! phonemix."
        ),
        false,
    )
    .context("can't set up the phone's sound (missing GStreamer plugins?)")?;
    let out = bin.by_name("phoneout").context("phoneout missing")?.static_pad("src").context("no src pad")?;
    bin.add_pad(&gst::GhostPad::with_target(&out)?)?;
    let input = bin.by_name("phonein").context("appsrc missing")?.downcast::<gst_app::AppSrc>().map_err(|_| anyhow::anyhow!("not an appsrc"))?;
    *INPUT.lock().unwrap() = Some(input);
    Ok(bin.upcast())
}

/// The phone's voice, coming in on the phone's room: decoded and handed to the microphone
/// instead of the speakers. A second phone in the room (someone else with the code) goes nowhere.
pub fn feed(pipeline: &gst::Pipeline, pad: &gst::Pad, who: &str) -> Result<crate::incoming::Branch> {
    {
        let mut feeder = FEEDER.lock().unwrap();
        if feeder.as_deref().is_some_and(|f| f != who) {
            anyhow::bail!("another phone is already the microphone");
        }
        *feeder = Some(who.to_string());
    }
    let sink = gst::ElementFactory::make("appsink").property("sync", false).property("async", false).build()?;
    let appsink = sink.clone().downcast::<gst_app::AppSink>().map_err(|_| anyhow::anyhow!("not an appsink"))?;
    appsink.set_caps(Some(&RAW.parse::<gst::Caps>()?));
    appsink.set_callbacks(
        gst_app::AppSinkCallbacks::builder()
            .new_sample(|sink| {
                let sample = sink.pull_sample().map_err(|_| gst::FlowError::Eos)?;
                if let (true, Some(buffer)) = (linked(), sample.buffer_owned())
                    && let Some(input) = INPUT.lock().unwrap().as_ref() {
                        let mut buffer = buffer;
                        let b = buffer.make_mut();
                        b.set_pts(gst::ClockTime::NONE); // the microphone stamps it (do-timestamp)
                        b.set_dts(gst::ClockTime::NONE);
                        let _ = input.push_buffer(buffer);
                    }
                Ok(gst::FlowSuccess::Ok)
            })
            .build(),
    );
    crate::incoming::decode_audio(pipeline, pad, sink)
}

/// The phone went (left its room): someone else may feed it next.
pub fn gone(who: &str) {
    let mut feeder = FEEDER.lock().unwrap();
    if feeder.as_deref() == Some(who) {
        *feeder = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_read_the_same_however_typed() {
        let code = new_code();
        assert_eq!(code.len(), 9);
        assert!(normalize(&code).is_some());
        assert_eq!(normalize("k7qf m2xa").as_deref(), Some("K7QFM2XA"));
        assert_eq!(normalize("K7QF-M2X"), None); // too short
        assert_eq!(normalize("K7QF-M2X0"), None); // no 0 in codes
    }

    #[test]
    fn the_link_is_the_same_on_both_sides() {
        // the phone app (Phone.kt) makes this same link from the same code
        let link = link("https://hotaru-1.onrender.com/", "k7qf-m2xa").unwrap();
        assert_eq!(link, "https://hotaru-1.onrender.com/#phone-mic.X5qQovfJ5_yRfbl3Jojxhw");
        assert!(crate::crypto::Room::from_link(&link).is_ok());
        assert_eq!(link, super::link("https://hotaru-1.onrender.com", "K7QFM2XA").unwrap());
    }
}
