//! The hardest combinations a screen has to write, and how long one build of a page of settings
//! takes: `cargo run --release --example front`.

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

use asprena_gui::text::FixedWidth;
use asprena_gui::*;

// ---- What an app keeps

struct App {
    values: [f32; 48],
    on: [bool; 48],
    chosen: [usize; 48],
    songs: Vec<Song>,
    open: Option<usize>,
    volume: f32,
    address: String,
    can_reset: bool,
}

struct Song {
    title: String,
    artist: String,
    liked: bool,
}

const TITLE: Style = Style::size(14.0);
const HINT: Style = Style::size(12.0).color(Color::gray(120));
const CARD: Frame = Frame {
    padding: Padding::all(14.0),
    rounding: 14.0,
    fill: Color::gray(30),
    line: None,
    shadow: Some(Shadow { offset: xy(0.0, 6.0), blur: 24.0, color: Color::black(90) }),
};

// ---- Controls and helpers of the app: functions like those of the library

/// Drawn by the app itself: take a place, ask, paint.
fn switch(p: &mut Part, on: &mut bool) -> Edited {
    let (at, r) = p.widget(xy(46.0, 26.0), React::Click);
    *on ^= r.clicked;
    let time = p.gui.animation_time;
    let there = p.gui.animate_soft(r.id, *on, time);
    let looks = p.gui.looks;
    p.paint(Shape::rect_filled(at, Corners::all(13.0), if *on { looks.accent } else { looks.sunken }));
    p.paint(Shape::circle_filled(at.left_middle() + xy(13.0 + 20.0 * there, 0.0), 9.0, looks.of(&r).sign));
    Edited { changed: r.clicked, answer: r }
}

fn icon_button(p: &mut Part, turn: f32, tip: &str) -> Answer {
    let (at, r) = p.widget(xy(28.0, 28.0), React::Click);
    if r.pointed {
        let tint = p.gui.looks.accent.times(0.18);
        p.paint(Shape::rect_filled(at, Corners::all(8.0), tint));
    }
    let v = xy(6.0, 0.0).turned(turn);
    let sign = Stroke::new(1.5, p.gui.looks.of(&r).sign);
    p.paint(Shape::segment(at.middle() - v, at.middle() + v, sign));
    r.tip(p, tip)
}

fn section(p: &mut Part, title: &str, add: impl FnOnce(&mut Part)) {
    p.stack(|p| {
        p.space(4.0);
        let accent = p.gui.looks.accent;
        label(p, TITLE.color(accent).of(title));
        p.space(2.0);
        p.boxed(&CARD, |p| {
            p.rename(title);
            add(p);
        });
        p.space(8.0);
    });
}

/// 1.3.1 and 1.3.3: the control first, the title wraps in the rest.
fn titled<R: Default>(p: &mut Part, title: &str, control: impl FnOnce(&mut Part) -> R) -> R {
    p.row(|p| {
        p.right();
        let r = control(p);
        p.left();
        label(p, title);
        r
    })
}

/// All sliders of a page start at the same x, whatever stands at their right.
fn titled_slider(p: &mut Part, title: &str, value: &mut f32, text: &mut String) -> bool {
    p.row(|p| {
        let half = 0.5 * p.width();
        p.right();
        let typed = field(p, text, Field { size: Some(xy(78.0, 30.0)), align: Align::Max, ..Field::USUAL });
        let length = (p.width() - half).max(80.0);
        let moved = slider(p, value, Slider { length, number: false, ..Slider::of(0.0..=1.0) });
        p.left();
        label(p, title);
        typed.changed || moved.changed
    })
}

// ---- The hard cases

fn hard_cases(p: &mut Part, app: &mut App) {
    titled_slider(p, "Volume of everything that can be heard here", &mut app.volume, &mut app.address);

    // 1.3.2: the right group last, a cut text in what is left.
    p.row(|p| {
        if icon_button(p, 0.0, "Back").clicked {
            app.open = None;
        }
        label(p, "Now playing");
        p.right();
        cut_label(p, &app.songs[0].title);
    });

    // 1.3.4: the row reacts as a whole, and lies in front of what is in it.
    p.row(|p| {
        p.right();
        switch(p, &mut app.can_reset.clone());
        p.left();
        label(p, "It can be reset");
    });
    if p.react(p.last(), React::Click).clicked {
        app.can_reset = !app.can_reset;
    }

    // 1.3.8: one thing switched off, in a group with a smaller gap.
    titled(p, "Everything as it was", |p| {
        p.gaps.gap.x = 2.0;
        if p.only_if(app.can_reset, |p| button(p, "Reset")).clicked {
            // 1.3.12: what follows shows it already.
            app.volume = 0.5;
        }
        number(p, &mut app.volume, Number { step: 0.01, ..Number::of(0.0..=1.0) });
    });

    // 1.3.5, 6, 9, 10: rows of a list with buttons of their own; what was clicked comes out.
    section(p, "Songs", |p| {
        if app.songs.is_empty() {
            label(p, HINT.of("Nothing here yet"));
            return;
        }
        let row = Frame { padding: Padding::each(10.0, 6.0), rounding: 8.0, fill: Color::gray(40), ..Frame::default() };
        let mut gone = None;
        for (i, song) in app.songs.iter_mut().enumerate() {
            let remove = p.boxed(&row, |p| {
                p.row(|p| {
                    p.right();
                    let remove = icon_button(p, 0.125, "Remove").clicked;
                    song.liked ^= icon_button(p, if song.liked { 0.25 } else { 0.0 }, "Like").clicked;
                    p.left();
                    p.stack(|p| {
                        p.gaps.gap.y = 2.0;
                        cut_label(p, TITLE.strong().of(&song.title));
                        cut_label(p, HINT.of(&song.artist));
                    });
                    remove
                })
            });
            let at = p.last();
            if p.is_pointer_in(at) {
                let line = Stroke::new(1.0, p.gui.looks.accent);
                p.paint(Shape::rect_stroke(at, Corners::all(8.0), line));
            }
            if remove {
                gone = Some(i);
            }
        }
        if let Some(i) = gone {
            app.songs.remove(i);
        }
    });
}

// ---- The page that is measured

fn settings(p: &mut Part, app: &mut App) {
    const ENTRIES: [&str; 3] = ["Small", "Middle", "Large"];
    p.scroll(Scroll::vertical().shrink([false, false]), "page", |p| {
        for (c, title) in ["Sound", "Screen", "Keyboard", "Hands", "Music", "Others"].into_iter().enumerate() {
            section(p, title, |p| {
                for i in 8 * c..8 * c + 8 {
                    p.row(|p| {
                        p.rename(i);
                        p.right();
                        switch(p, &mut app.on[i]);
                        let shown = ENTRIES[app.chosen[i]];
                        let (chosen, _) = list(p, "size", shown, 110.0, |p| (0..3).find(|n| choice(p, *n == app.chosen[i], ENTRIES[*n]).clicked));
                        app.chosen[i] = chosen.flatten().unwrap_or(app.chosen[i]);
                        slider(p, &mut app.values[i], Slider { number: false, ..Slider::of(0.0..=1.0) });
                        p.left();
                        p.stack(|p| {
                            p.gaps.gap.y = 2.0;
                            label(p, TITLE.of("What it is"));
                            label(p, HINT.of("What it does, in a few words"));
                        });
                    });
                }
            });
        }
    });
}

// ---- Measuring

struct Counting;
static COUNT: AtomicUsize = AtomicUsize::new(0);

// SAFETY: hands everything on to the allocator of the system.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        COUNT.fetch_add(1, Ordering::Relaxed);
        System.alloc(l)
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        System.dealloc(p, l);
    }
}
#[global_allocator]
static COUNTING: Counting = Counting;

fn main() {
    let song = |n: usize| Song { title: format!("A song with a title that is quite long, number {n}"), artist: "Somebody".into(), liked: n == 1 };
    let mut app = App {
        values: [0.3; 48],
        on: [true; 48],
        chosen: [1; 48],
        songs: (0..3).map(song).collect(),
        open: None,
        volume: 0.3,
        address: "0.3".into(),
        can_reset: true,
    };
    type Screen = fn(&mut Part, &mut App);
    let screens: [(&str, Screen, f32, bool); 4] = [
        ("hard cases", hard_cases, 700.0, false),
        ("settings, 700 high", settings, 700.0, false),
        ("the same, nothing skipped", settings, 700.0, true),
        ("the same, all in sight", settings, 4000.0, true),
    ];
    for (name, screen, height, all) in screens {
        let mut gui = Gui::new(Text::shared(FixedWidth));
        gui.screen = Rect::new(Xy::ZERO, xy(900.0, height));
        let (mut time, mut best, mut allocations) = (0.0, f64::INFINITY, 0);
        let mut build = |gui: &mut Gui, app: &mut App| {
            // All within one round, as while pointing.
            time += 1e-6;
            if all {
                gui.build_all();
            }
            gui.begin(time, 1.0, Vec::new());
            screen(&mut gui.part("page", Layer::MAIN, gui.screen), app);
            gui.end()
        };
        (0..20).for_each(|_| _ = build(&mut gui, &mut app));
        // The best of many short runs: other programs disturb.
        for _ in 0..200 {
            let (start, count) = (Instant::now(), COUNT.load(Ordering::Relaxed));
            for _ in 0..100 {
                let out = build(&mut gui, &mut app);
                assert!(!out.rebuild && out.repaint_after.is_none(), "it rests");
            }
            best = best.min(start.elapsed().as_secs_f64() / 100.0);
            allocations = (COUNT.load(Ordering::Relaxed) - count) / 100;
        }
        println!("{name}: {:.1} µs, {allocations} allocations, {} shapes", best * 1e6, gui.shapes().items.len());
    }
}
