//! The window of a simulation (`docs/simulation.md`). With `SHIMMER_SIM_HEADLESS` set it draws off
//! screen and takes one-line orders over TCP on this PC (the port is in `ui.port` in the
//! simulation's folder); each order is answered with one line of JSON:
//!
//! - `tree`: every element on show with a label or a role, with its place and state
//! - `move x y`, `press x y`, `release x y`, `scroll x y dx dy`: the mouse
//! - `type text`, `key Name`: the keyboard (`Return`, `Escape`, `Tab`, `Backspace`, arrows...)
//! - `ctrl down`, `ctrl up`: Ctrl held for the clicks between
//! - `size w h`: the window's size
//! - `shot path`: a PNG of the window
//! - `close`: its close button

use i_slint_backend_testing::{AccessibleRole, ElementQuery};
use serde_json::{Value, json};
use shimmer_platform::sim;
use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
use slint::platform::{
    EventLoopProxy, Key, Platform, PointerEventButton, WindowAdapter, WindowEvent,
};
use slint::{ComponentHandle, LogicalPosition, PhysicalSize, Rgb8Pixel};
use std::cell::{Cell, RefCell};
use std::io::{BufRead, Write};
use std::rc::Rc;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::Duration;

type Task = Box<dyn FnOnce() + Send>;

struct Offscreen {
    window: Rc<MinimalSoftwareWindow>,
    tasks: Receiver<Option<Task>>,
    to: Sender<Option<Task>>,
}

#[derive(Clone)]
struct Proxy(Sender<Option<Task>>);

impl EventLoopProxy for Proxy {
    fn quit_event_loop(&self) -> Result<(), slint::EventLoopError> {
        let sent = self.0.send(None);
        sent.map_err(|_| slint::EventLoopError::EventLoopTerminated)
    }

    fn invoke_from_event_loop(&self, event: Task) -> Result<(), slint::EventLoopError> {
        let sent = self.0.send(Some(event));
        sent.map_err(|_| slint::EventLoopError::EventLoopTerminated)
    }
}

thread_local! {
    static WINDOW: RefCell<Option<Rc<MinimalSoftwareWindow>>> = const { RefCell::new(None) };
    static PIXELS: RefCell<Vec<Rgb8Pixel>> = const { RefCell::new(Vec::new()) };
    static SIZE: Cell<(u32, u32)> = const { Cell::new((1280, 800)) };
}

impl Platform for Offscreen {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, slint::PlatformError> {
        Ok(self.window.clone())
    }

    fn new_event_loop_proxy(&self) -> Option<Box<dyn EventLoopProxy>> {
        Some(Box::new(Proxy(self.to.clone())))
    }

    fn run_event_loop(&self) -> Result<(), slint::PlatformError> {
        loop {
            slint::platform::update_timers_and_animations();
            draw(&self.window);
            let wait = slint::platform::duration_until_next_timer_update()
                .unwrap_or(Duration::MAX)
                .min(Duration::from_millis(10));
            // everything that waits is done before the next picture, as a real window does
            let first = self.tasks.recv_timeout(wait).ok();
            for task in first.into_iter().chain(self.tasks.try_iter()) {
                match task {
                    Some(task) => task(),
                    None => return Ok(()),
                }
            }
        }
    }
}

fn draw(window: &MinimalSoftwareWindow) {
    let (w, h) = SIZE.get();
    window.draw_if_needed(|renderer| {
        PIXELS.with_borrow_mut(|p| {
            p.resize((w * h) as usize, Rgb8Pixel::default());
            renderer.render(p, w as usize);
        });
    });
}

/// Draws off screen when asked to; false leaves the window as it is on any PC.
pub fn headless() -> Result<bool, Box<dyn std::error::Error>> {
    if std::env::var_os("SHIMMER_SIM_HEADLESS").is_none() {
        return Ok(false);
    }
    let window = MinimalSoftwareWindow::new(RepaintBufferType::ReusedBuffer);
    let (w, h) = SIZE.get();
    window.set_size(PhysicalSize::new(w, h));
    WINDOW.set(Some(window.clone()));
    let (to, tasks) = channel();
    slint::platform::set_platform(Box::new(Offscreen { window, tasks, to }))
        .map_err(|e| format!("{e:?}"))?;
    Ok(true)
}

/// Takes the orders for `ui`, one client at a time.
pub fn listen<T: ComponentHandle + 'static>(ui: &T)
where
    slint::Weak<T>: Send,
{
    let Ok(server) = std::net::TcpListener::bind(("127.0.0.1", 0)) else {
        return;
    };
    let port = server.local_addr().map_or(0, |a| a.port());
    let _ = std::fs::write(sim::dir().join("ui.port"), port.to_string());
    let weak = ui.as_weak();
    std::thread::spawn(move || {
        for client in server.incoming().flatten() {
            let Ok(lines) = client.try_clone().map(std::io::BufReader::new) else {
                continue;
            };
            let mut client = client;
            for line in lines.lines().map_while(Result::ok) {
                let (tx, rx) = channel();
                let asked = weak.upgrade_in_event_loop(move |ui| {
                    let _ = tx.send(order(&ui, &line));
                });
                let reply = asked.ok().and_then(|()| rx.recv().ok());
                let Some(reply) = reply else { return }; // the window closed
                if client.write_all(format!("{reply}\n").as_bytes()).is_err() {
                    break;
                }
            }
        }
    });
}

fn order<T: ComponentHandle>(ui: &T, line: &str) -> Value {
    let (word, rest) = line.split_once(' ').unwrap_or((line, ""));
    let n: Vec<f32> = rest.split(' ').filter_map(|w| w.parse().ok()).collect();
    let at = |i: usize| n.get(i).copied().unwrap_or(0.0);
    let position = LogicalPosition::new(at(0), at(1));
    let button = PointerEventButton::Left;
    let send = |e: WindowEvent| match ui.window().dispatch_event_with_result(e) {
        Ok(_) => json!({"ok": true}),
        Err(e) => json!({"error": e.to_string()}),
    };
    let key = |text: slint::SharedString| {
        send(WindowEvent::KeyPressed { text: text.clone() });
        send(WindowEvent::KeyReleased { text })
    };
    match word {
        "tree" => tree(ui),
        "move" => send(WindowEvent::PointerMoved { position }),
        "press" => {
            send(WindowEvent::PointerMoved { position });
            send(WindowEvent::PointerPressed { position, button })
        }
        "release" => send(WindowEvent::PointerReleased { position, button }),
        "scroll" => send(WindowEvent::PointerScrolled {
            position,
            delta_x: at(2),
            delta_y: at(3),
        }),
        "type" => {
            for c in rest.chars() {
                key(c.into());
            }
            json!({"ok": true})
        }
        "key" => match named(rest) {
            Some(k) => key(k.into()),
            None => json!({"error": "no such key"}),
        },
        // Ctrl held down for the clicks that follow, and let go
        "ctrl" => send(match rest {
            "down" => WindowEvent::KeyPressed {
                text: Key::Control.into(),
            },
            _ => WindowEvent::KeyReleased {
                text: Key::Control.into(),
            },
        }),
        "size" => {
            let (w, h) = (at(0).max(1.0) as u32, at(1).max(1.0) as u32);
            SIZE.set((w, h));
            WINDOW.with_borrow(|window| {
                if let Some(window) = window {
                    window.set_size(PhysicalSize::new(w, h));
                    window.request_redraw();
                }
            });
            json!({"ok": true})
        }
        "close" => send(WindowEvent::CloseRequested),
        "shot" => match shot(rest) {
            Ok(()) => json!({"ok": true}),
            Err(e) => json!({"error": e.to_string()}),
        },
        _ => json!({"error": "no such order"}),
    }
}

fn named(key: &str) -> Option<Key> {
    Some(match key {
        "Return" => Key::Return,
        "Escape" => Key::Escape,
        "Tab" => Key::Tab,
        "Backspace" => Key::Backspace,
        "Delete" => Key::Delete,
        "Up" => Key::UpArrow,
        "Down" => Key::DownArrow,
        "Left" => Key::LeftArrow,
        "Right" => Key::RightArrow,
        "Home" => Key::Home,
        "End" => Key::End,
        _ => return None,
    })
}

/// Every element with a role or a label that is not fully transparent.
fn tree<T: ComponentHandle>(ui: &T) -> Value {
    let all = ElementQuery::from_root(ui)
        .match_descendants()
        .match_predicate(|e| {
            e.accessible_label().is_some_and(|l| !l.is_empty())
                || e.accessible_role()
                    .is_some_and(|r| r != AccessibleRole::None)
        })
        .find_all();
    let text = |s: Option<slint::SharedString>| s.map(|s| s.to_string());
    all.iter()
        .filter(|e| e.computed_opacity() > 0.0)
        .map(|e| {
            let (p, s) = (e.absolute_position(), e.size());
            json!({
                "role": e.accessible_role().map(|r| format!("{r:?}")),
                "label": text(e.accessible_label()),
                "value": text(e.accessible_value()),
                "enabled": e.accessible_enabled(),
                "checked": e.accessible_checked(),
                "selected": e.accessible_item_selected(),
                "id": text(e.id()),
                "type": text(e.type_name()),
                "at": [p.x, p.y, s.width, s.height],
            })
        })
        .collect()
}

fn shot(path: &str) -> Result<(), Box<dyn std::error::Error>> {
    WINDOW.with_borrow(|w| w.as_ref().map(|w| draw(w)));
    let (w, h) = SIZE.get();
    let file = std::io::BufWriter::new(std::fs::File::create(path)?);
    let mut png = png::Encoder::new(file, w, h);
    png.set_color(png::ColorType::Rgb);
    let bytes: Vec<u8> = PIXELS.with_borrow(|p| p.iter().flat_map(|p| [p.r, p.g, p.b]).collect());
    png.write_header()?.write_image_data(&bytes)?;
    Ok(())
}
