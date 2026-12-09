//! The sidebar's friends: the list (online first), requests to answer, ours waiting, the + (a
//! friend code), "Add friend" on someone in the room, and the connection that keeps it all up to
//! date (crate::friends).

use super::*;
use crate::friends::{Ask, Card, Heard, normalize_code};

#[derive(Default)]
pub(super) struct FriendsView {
    tx: Option<mpsc::UnboundedSender<Ask>>,
    connected: bool,
    /// friends online now: code → the name they go by
    online: HashMap<String, String>,
    /// who asks to be our friend (until we answer, or they go offline and ask again later)
    incoming: Vec<Card>,
    /// friend codes people in the room told us: their name → code
    pub(super) peer_codes: HashMap<String, String>,
}

impl View {
    /// The connection to the friends server, for as long as the app runs.
    pub(super) fn start_friends(&mut self, runtime: &tokio::runtime::Handle) {
        let (tx, rx) = mpsc::unbounded_channel();
        self.friends.tx = Some(tx);
        let me = self.settings.identity.clone();
        runtime.spawn(crate::friends::run(crate::friends::server_url(), me, rx, |heard| {
            let _ = slint::invoke_from_event_loop(move || {
                if let Some(view) = VIEW.with(|v| v.borrow().clone()) {
                    view.borrow_mut().friend_heard(heard);
                }
            });
        }));
        self.tell_friends();
        if let Some(ui) = self.ui.upgrade() {
            ui.set_friend_code(self.settings.identity.code().into());
        }
        self.show_friends();
    }

    /// The server's view of us: our friends (whom to see online, and be seen by), and our name.
    pub(super) fn tell_friends(&self) {
        let codes = self.settings.friends.iter().map(|f| f.code.clone()).collect();
        self.ask(Ask::Friends(codes, self.settings.name.clone()));
    }

    fn ask(&self, ask: Ask) {
        if let Some(tx) = &self.friends.tx {
            let _ = tx.send(ask);
        }
    }

    fn friend_heard(&mut self, heard: Heard) {
        match heard {
            Heard::Connected(on) => {
                self.friends.connected = on;
                if !on {
                    self.friends.online.clear();
                }
            }
            Heard::Online { code, online, name } => {
                if online {
                    // the name they go by now, kept for when they're offline
                    if let Some(f) = self.settings.friends.iter_mut().find(|f| f.code == code)
                        && !name.is_empty() && f.name != name {
                            f.name = name.clone();
                            self.settings.save();
                        }
                    self.friends.online.insert(code, name);
                } else {
                    self.friends.online.remove(&code);
                }
            }
            Heard::Request(card) => {
                // already friends (they set hotaru up again), or we asked them too: yes
                if self.settings.friends.iter().any(|f| f.code == card.code) || self.settings.asked.contains(&card.code) {
                    self.ask(Ask::Accept(card.code.clone()));
                    self.befriend(card);
                } else if !self.friends.incoming.iter().any(|c| c.code == card.code) {
                    self.notice(&format!("{} wants to be friends (Rooms, the bookmark)", display(&card)));
                    self.friends.incoming.push(card);
                }
            }
            Heard::Accepted(card) => {
                self.notice(&format!("{} and you are friends now", display(&card)));
                self.befriend(card);
            }
            Heard::Declined(code) => {
                self.settings.asked.retain(|c| *c != code);
                self.settings.save();
            }
        }
        self.show_friends();
        self.refresh(); // the person menu's "Add friend"
    }

    /// A friend from now on (both said yes): saved, and the server told.
    fn befriend(&mut self, card: Card) {
        self.settings.asked.retain(|c| *c != card.code);
        self.friends.incoming.retain(|c| c.code != card.code);
        self.settings.friends.retain(|f| f.code != card.code);
        self.settings.friends.push(card);
        self.settings.save();
        self.tell_friends();
    }

    /// The + under Friends (a typed friend code), or "Add friend" on someone in the room.
    pub(super) fn add_friend(&mut self, text: &str) -> Result<(), String> {
        let code = normalize_code(text).ok_or("That's not a friend code: it looks like XXXX-XXXX-XXXX-XXXX.")?;
        if code == self.settings.identity.code() {
            return Err("That's your own friend code.".into());
        }
        if self.settings.friends.iter().any(|f| f.code == code) {
            return Err("You're friends already.".into());
        }
        // they asked us first: that's a yes
        if let Some(card) = self.friends.incoming.iter().find(|c| c.code == code).cloned() {
            self.ask(Ask::Accept(code));
            self.befriend(card);
            return Ok(());
        }
        if !self.settings.asked.contains(&code) {
            self.settings.asked.push(code.clone());
            self.settings.save();
        }
        self.ask(Ask::Request(code));
        self.show_friends();
        self.refresh();
        Ok(())
    }

    /// The rows, in order: requests to us, then friends (online first, by name), then ours waiting.
    fn friend_rows(&self) -> Vec<FriendRow> {
        let mut friends: Vec<&Card> = self.settings.friends.iter().collect();
        friends.sort_by_key(|f| (!self.friends.online.contains_key(&f.code), f.name.to_lowercase()));
        let mut rows: Vec<FriendRow> =
            self.friends.incoming.iter().map(|c| FriendRow { name: c.name.clone().into(), code: c.code.clone().into(), kind: 1, online: true }).collect();
        rows.extend(friends.into_iter().map(|f| FriendRow {
            name: f.name.clone().into(),
            code: f.code.clone().into(),
            kind: 0,
            online: self.friends.online.contains_key(&f.code),
        }));
        rows.extend(self.settings.asked.iter().map(|code| {
            // someone in the room we asked: their name, not just the code
            let name = self.friends.peer_codes.iter().find(|(_, c)| *c == code).map(|(n, _)| n.clone()).unwrap_or_default();
            FriendRow { name: name.into(), code: code.clone().into(), kind: 2, online: false }
        }));
        rows
    }

    pub(super) fn show_friends(&self) {
        if let Some(ui) = self.ui.upgrade() {
            ui.set_friend_rows(ModelRc::new(VecModel::from(self.friend_rows())));
            ui.set_friends_online(self.friends.connected);
        }
    }

    /// ✓ on a row: accept that request.
    pub(super) fn friend_yes(&mut self, index: i32) {
        let rows = self.friend_rows();
        let Some(row) = usize::try_from(index).ok().and_then(|i| rows.get(i)) else { return };
        if row.kind != 1 {
            return;
        }
        if let Some(card) = self.friends.incoming.iter().find(|c| c.code == row.code.as_str()).cloned() {
            self.ask(Ask::Accept(card.code.clone()));
            self.befriend(card);
            self.show_friends();
        }
    }

    /// ✗ on a row: decline that request, take ours back, or (right-click) remove that friend.
    pub(super) fn friend_no(&mut self, index: i32) {
        let rows = self.friend_rows();
        let Some(row) = usize::try_from(index).ok().and_then(|i| rows.get(i)) else { return };
        let code = row.code.to_string();
        match row.kind {
            1 => {
                self.ask(Ask::Decline(code.clone()));
                self.friends.incoming.retain(|c| c.code != code);
            }
            2 => {
                self.settings.asked.retain(|c| *c != code);
                self.settings.save();
            }
            _ => {
                self.settings.friends.retain(|f| f.code != code);
                self.friends.online.remove(&code);
                self.settings.save();
                self.tell_friends();
            }
        }
        self.show_friends();
        self.refresh();
    }

    /// The person menu's friend button: 0 no code from them, 1 can add, 2 asked, 3 friends.
    pub(super) fn friend_state(&self, name: &str) -> i32 {
        let Some(code) = self.friends.peer_codes.get(name) else { return 0 };
        if self.settings.friends.iter().any(|f| f.code == *code) {
            3
        } else if self.settings.asked.contains(code) {
            2
        } else {
            1
        }
    }

    pub(super) fn copy_friend_code(&mut self) -> bool {
        if self.clipboard.is_none() {
            self.clipboard = arboard::Clipboard::new().ok();
        }
        let code = self.settings.identity.code();
        matches!(self.clipboard.as_mut().map(|c| c.set_text(code)), Some(Ok(())))
    }
}

fn display(card: &Card) -> String {
    if card.name.is_empty() { card.code.clone() } else { card.name.clone() }
}
