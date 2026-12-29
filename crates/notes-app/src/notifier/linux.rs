use async_channel::Sender;
use notify_rust::{Notification, get_capabilities};

use super::{APP_NAME, Notice, Notifier, Told, escape_markup};

const OPEN: &str = "default";
const OPEN_LABEL: &str = "Open";
const TAKES_MARKUP: &str = "body-markup";

pub struct SystemNotifier {
    tell: Sender<Told>,
}

impl SystemNotifier {
    pub fn new(tell: Sender<Told>) -> Self {
        Self { tell }
    }
}

fn refused(id: String, at: i64, err: &dyn std::fmt::Display) -> Told {
    Told::Refused { id, at, reason: format!("The system's notification service did not take it: {err}") }
}

fn show(notice: Notice, tell: &Sender<Told>) {
    let markup = get_capabilities().is_ok_and(|all| all.iter().any(|one| one == TAKES_MARKUP));
    let body = if markup { escape_markup(&notice.body) } else { notice.body };
    match Notification::new().appname(APP_NAME).summary(&notice.title).body(&body).action(OPEN, OPEN_LABEL).show() {
        Ok(shown) => shown.wait_for_action(|action| {
            if action == OPEN {
                let _ = tell.try_send(Told::Clicked { id: notice.id });
            }
        }),
        Err(err) => {
            let _ = tell.try_send(refused(notice.id, notice.at, &err));
        }
    }
}

impl Notifier for SystemNotifier {
    fn prepare(&self) {}

    fn show(&self, notice: Notice) {
        let tell = self.tell.clone();
        let (id, at) = (notice.id.clone(), notice.at);
        if let Err(err) = std::thread::Builder::new().name("reminder".to_owned()).spawn(move || show(notice, &tell)) {
            let _ = self.tell.try_send(refused(id, at, &err));
        }
    }
}
