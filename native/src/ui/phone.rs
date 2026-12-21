//! A phone as our microphone (phone.rs), in the window: Settings → Audio shows a code, the phone
//! types it in, and from then on the phone is the microphone in every room (until it goes, or
//! Disconnect). The code is remembered, so the next start waits for the phone again.

use super::*;

/// The phone's room, while we have one open: its engine, the code, and the phone (once there).
pub(super) struct PhoneLink {
    commands: mpsc::UnboundedSender<Command>,
    pub(super) code: String,
    /// the phone, once it's connected (its name)
    pub(super) name: Option<String>,
    session: u64,
}

/// The phone's room, as the window hears it (only who's there and whether we hear them).
struct PhoneFront {
    session: u64,
}

impl Frontend for PhoneFront {
    fn event(&self, event: Event) {
        let session = self.session;
        let _ = slint::invoke_from_event_loop(move || with_view(|v| v.phone_event(session, event)));
    }
}

static PHONE_SESSIONS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

impl View {
    /// Wait for the phone in the code's room (a new code, or the one we had).
    pub(super) fn start_phone(&mut self, handle: &tokio::runtime::Handle, code: Option<String>) {
        self.stop_phone(false);
        let code = code.unwrap_or_else(crate::phone::new_code);
        let server = std::env::var("HOTARU_SERVER").unwrap_or_else(|_| DEFAULT_SERVER.to_string());
        let Some(link) = crate::phone::link(&server, &code) else { return };
        let (commands, rx) = mpsc::unbounded_channel();
        let session = PHONE_SESSIONS.fetch_add(1, Ordering::SeqCst) + 1;
        let opts = Options {
            link,
            name: if self.settings.name.is_empty() { "computer".into() } else { self.settings.name.clone() },
            bitrate_kbps: None,
            media: self.settings.media.clone(),
            history: None,
            friend_code: String::new(),
            phone_link: true,
        };
        let front = Arc::new(PhoneFront { session });
        handle.spawn(async move {
            if let Err(e) = run(opts, front.clone(), rx).await {
                front.event(Event::Closed { reason: format!("{e:#}") });
            }
        });
        self.settings.phone_mic = code.clone();
        self.settings.save();
        self.phone = Some(PhoneLink { commands, code, name: None, session });
        self.show_phone();
    }

    /// Done with the phone (Disconnect): out of its room, and back to the computer's microphone.
    /// `forget`: and don't wait for it next time.
    pub(super) fn stop_phone(&mut self, forget: bool) {
        if let Some(phone) = self.phone.take() {
            let _ = phone.commands.send(Command::Leave);
        }
        if forget {
            self.settings.phone_mic.clear();
            self.settings.save();
        }
        self.phone_linked(false);
        self.show_phone();
    }

    fn phone_event(&mut self, session: u64, event: Event) {
        let Some(phone) = self.phone.as_mut().filter(|p| p.session == session) else { return };
        match event {
            Event::Peer { change: PeerChange::Connected, name, .. } => {
                phone.name = Some(name);
                self.show_phone();
            }
            // its voice is coming in: the microphone, from now on
            Event::Hearing { name } => {
                phone.name = Some(name);
                self.phone_linked(true);
                self.show_phone();
            }
            Event::Peer { change: PeerChange::Left, id, .. } => {
                crate::phone::gone(&id);
                phone.name = None;
                self.phone_linked(false);
                self.show_phone();
            }
            Event::Closed { reason } => {
                eprintln!("[phone] {reason}");
                self.phone = None;
                self.phone_linked(false);
                self.show_phone();
            }
            _ => {}
        }
    }

    /// The microphone is the phone now (or not any more): every room we're in voice in switches.
    fn phone_linked(&mut self, on: bool) {
        if crate::phone::linked() == on {
            return;
        }
        crate::phone::set_linked(on);
        self.command(Command::SwitchMic);
        if let Some(call) = &self.call {
            let _ = call.commands.send(Command::SwitchMic);
        }
    }

    /// Settings → Audio: nothing, the code to type, or the phone that's the microphone.
    pub(super) fn show_phone(&self) {
        let Some(ui) = self.ui.upgrade() else { return };
        let (state, code, name) = match &self.phone {
            None => (0, String::new(), String::new()),
            Some(p) if crate::phone::linked() => (2, p.code.clone(), p.name.clone().unwrap_or_default()),
            Some(p) => (1, p.code.clone(), p.name.clone().unwrap_or_default()),
        };
        ui.set_phone_state(state);
        ui.set_phone_code(code.into());
        ui.set_phone_name(name.into());
    }
}
