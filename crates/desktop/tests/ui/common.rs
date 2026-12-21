use std::cell::Cell;
use std::rc::Rc;
use std::sync::OnceLock;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use gridflow_desktop::secrets::{MemoryStore, SecretError, SecretStore};
use gridflow_desktop::{AppWindow, StartupScreen};
use i_slint_backend_testing::{AccessibleRole, ElementHandle, ElementQuery, ElementRoot};
use slint::ComponentHandle;

pub const WAIT: Duration = Duration::from_secs(20);

type Job = Box<dyn FnOnce() + Send>;

pub fn init() {
    thread_local! {
        static READY: Cell<bool> = const { Cell::new(false) };
    }
    READY.with(|ready| {
        if !ready.replace(true) {
            i_slint_backend_testing::init_integration_test_with_system_time();
        }
    });
}

fn ui_thread() -> &'static mpsc::Sender<Job> {
    static SENDER: OnceLock<mpsc::Sender<Job>> = OnceLock::new();
    SENDER.get_or_init(|| {
        let (sender, jobs) = mpsc::channel::<Job>();
        std::thread::Builder::new()
            .name("slint-ui".to_owned())
            .spawn(move || {
                init();
                for job in jobs {
                    job();
                }
            })
            .expect("the UI test thread starts");
        sender
    })
}

pub fn on_ui_thread<R: Send + 'static>(test: impl FnOnce() -> R + Send + 'static) -> R {
    let (sender, answer) = mpsc::channel();
    let job: Job = Box::new(move || {
        gridflow_desktop::set_language("en");
        let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(test));
        let _ = sender.send(outcome);
    });
    ui_thread().send(job).expect("the UI test thread is alive");
    match answer.recv().expect("the UI test thread answers") {
        Ok(value) => value,
        Err(panic) => std::panic::resume_unwind(panic),
    }
}

pub fn run_until(cond: impl Fn() -> bool + 'static, timeout: Duration) {
    if cond() {
        return;
    }
    let deadline = Instant::now() + timeout;
    let timed_out = Rc::new(Cell::new(false));
    let done = Rc::new(Cell::new(false));
    let timer = slint::Timer::default();
    {
        let timed_out = timed_out.clone();
        let done = done.clone();
        timer.start(
            slint::TimerMode::Repeated,
            Duration::from_millis(10),
            move || {
                if done.get() {
                    return;
                }
                if cond() {
                    done.set(true);
                } else if Instant::now() >= deadline {
                    timed_out.set(true);
                    done.set(true);
                }
                if done.get() {
                    slint::quit_event_loop().expect("the event loop quits");
                }
            },
        );
    }
    slint::run_event_loop_until_quit().expect("the event loop runs");
    timer.stop();
    assert!(!timed_out.get(), "condition not met within {timeout:?}");
}

pub fn button(app: &impl ElementRoot, label: &str) -> ElementHandle {
    ElementHandle::find_by_accessible_label(app, label)
        .next()
        .unwrap_or_else(|| panic!("no element labelled {label:?}"))
}

pub fn click(app: &impl ElementRoot, label: &str) {
    button(app, label).invoke_accessible_default_action();
}

pub fn type_into(app: &impl ElementRoot, label: &str, text: &str) {
    button(app, label).set_accessible_value(text);
}

pub fn text_of(app: &impl ElementRoot, label: &str) -> String {
    let element = button(app, label);
    element
        .accessible_value()
        .or_else(|| element.accessible_label())
        .unwrap_or_default()
        .to_string()
}

pub fn find(app: &AppWindow, role: AccessibleRole, label: &str) -> ElementHandle {
    ElementQuery::from_root(app)
        .match_accessible_role(role)
        .match_accessible_label(label)
        .find_first()
        .unwrap_or_else(|| panic!("no {role:?} labelled {label:?}"))
}

pub fn has(app: &AppWindow, role: AccessibleRole, label: &str) -> bool {
    ElementQuery::from_root(app)
        .match_accessible_role(role)
        .match_accessible_label(label)
        .find_first()
        .is_some()
}

pub fn fill(app: &AppWindow, label: &str, text: &str) {
    find(app, AccessibleRole::TextInput, label).set_accessible_value(text);
}

pub fn press(app: &AppWindow, label: &str) {
    find(app, AccessibleRole::Button, label).invoke_accessible_default_action();
}

pub fn wait_for(app: &AppWindow, screen: StartupScreen) {
    let weak = app.as_weak();
    run_until(
        move || weak.upgrade().is_some_and(|app| app.get_screen() == screen),
        WAIT,
    );
}

pub fn wait_until(app: &AppWindow, test: impl Fn(&AppWindow) -> bool + 'static) {
    let weak = app.as_weak();
    run_until(move || weak.upgrade().is_some_and(|app| test(&app)), WAIT);
}

pub fn rect(element: &ElementHandle) -> (f32, f32, f32, f32) {
    let position = element.absolute_position();
    let size = element.size();
    (
        position.x,
        position.y,
        position.x + size.width,
        position.y + size.height,
    )
}

pub fn visible_text(app: &AppWindow, text: &str) -> bool {
    ElementHandle::find_by_accessible_label(app, text)
        .next()
        .is_some()
}

#[derive(Default)]
pub struct KeptStore(MemoryStore);

impl SecretStore for KeptStore {
    fn get(&self, key: &str) -> Result<Option<String>, SecretError> {
        self.0.get(key)
    }

    fn set(&self, key: &str, value: &str) -> Result<(), SecretError> {
        self.0.set(key, value)
    }

    fn delete(&self, key: &str) -> Result<(), SecretError> {
        self.0.delete(key)
    }

    fn persistent(&self) -> bool {
        true
    }
}
