//! What the parts and controls of a screen have to do, played through with a pointer and keys.

use crate::draw::{Clipped, DrawList, Shape};
use crate::gui::{Gui, Layer, Output};
use crate::input::{Button, Event, Hand, Key, Modifiers};
use crate::layout::Align;
use crate::text::{FixedWidth, Text};
use crate::*;

struct Bench {
    g: Gui,
    time: f64,
    size: Xy,
    builds: usize,
    out: Output,
    /// Nothing is skipped.
    all: bool,
}

impl Bench {
    fn new(x: f32, y: f32) -> Self {
        let mut g = Gui::new(Text::shared(FixedWidth));
        g.screen = Rect::new(Xy::ZERO, xy(x, y));
        Self { g, time: 0.0, size: xy(x, y), builds: 0, out: Output { repaint_after: None, rebuild: false }, all: false }
    }
    /// One frame, built again as often as it asks.
    fn frame(&mut self, events: Vec<Event>, mut screen: impl FnMut(&mut Part)) {
        self.builds = 0;
        let mut events = events;
        loop {
            if self.all {
                self.g.build_all();
            }
            self.g.begin(self.time, 1.0, std::mem::take(&mut events));
            screen(&mut self.g.part("test", Layer::MAIN, Rect::new(Xy::ZERO, self.size)));
            self.out = self.g.end();
            self.builds += 1;
            assert!(self.builds < 3);
            if !self.out.rebuild {
                return;
            }
        }
    }
    /// The same, some time later.
    fn later(&mut self, seconds: f64, events: Vec<Event>, screen: impl FnMut(&mut Part)) {
        self.time += seconds;
        self.frame(events, screen);
    }
    fn shapes(&self) -> Vec<Shape> {
        self.g.shapes().items.iter().map(|c| c.shape.clone()).collect()
    }
}

fn to(x: f32, y: f32) -> Event {
    Event::PointerMoved(Hand::MOUSE, xy(x, y))
}
fn button_of(hand: Hand, x: f32, y: f32, pressed: bool) -> Event {
    Event::PointerButton { hand, pos: xy(x, y), button: Button::Primary, pressed }
}
fn down(x: f32, y: f32) -> Event {
    button_of(Hand::MOUSE, x, y, true)
}
fn up(x: f32, y: f32) -> Event {
    button_of(Hand::MOUSE, x, y, false)
}
fn key_with(key: Key, ctrl: bool, shift: bool) -> Event {
    Event::Key { key, pressed: true, modifiers: Modifiers { ctrl, shift, alt: false } }
}
fn key(key: Key) -> Event {
    key_with(key, false, false)
}
fn ctrl(key: Key) -> Event {
    key_with(key, true, false)
}
fn typed(text: &str) -> Event {
    Event::Text(text.into())
}
fn at(x: f32, y: f32, w: f32, h: f32) -> Rect {
    Rect::new(xy(x, y), xy(w, h))
}
fn near(a: f32, b: f32) -> bool {
    (a - b).abs() < 0.01
}
fn thing(p: &mut Part, x: f32, y: f32) -> Rect {
    let (r, _) = p.widget(xy(x, y), React::Point);
    p.paint(Shape::rect_filled(r, Corners::SQUARE, Color::WHITE));
    r
}
fn rects(shapes: &[Shape]) -> Vec<Rect> {
    shapes.iter().filter_map(|s| if let Shape::Rect { rect, .. } = s { Some(*rect) } else { None }).collect()
}

// ---- Placing

#[test]
fn boxes_lie_behind_their_contents() {
    let mut b = Bench::new(400.0, 300.0);
    let frame = Frame { padding: Padding::all(10.0), fill: Color::gray(9), ..Frame::default() };
    let plain = Frame { padding: Padding::default(), ..frame };
    for _ in 0..2 {
        b.frame(vec![], |p| {
            p.boxed_tight(&frame, |p| p.boxed_tight(&plain, |p| p.widget(xy(30.0, 20.0), React::Point).1.clicked));
            assert_eq!(p.last(), at(0.0, 0.0, 50.0, 40.0));
            p.boxed_tight(&frame, |p| p.boxed_tight(&plain, |p| _ = thing(p, 30.0, 20.0)));
            p.boxed(&frame, |_| ());
            assert_eq!(p.last(), at(0.0, 96.0, 400.0, 20.0));
        });
        let want = [at(0.0, 0.0, 50.0, 40.0), at(10.0, 10.0, 30.0, 20.0), at(0.0, 48.0, 50.0, 40.0), at(10.0, 58.0, 30.0, 20.0), at(10.0, 58.0, 30.0, 20.0), at(0.0, 96.0, 400.0, 20.0)];
        assert_eq!(rects(&b.shapes()), want);
    }
}

#[test]
fn a_row_has_one_middle_in_the_first_picture() {
    let mut b = Bench::new(400.0, 300.0);
    for (high, builds) in [(70.0, 2), (70.0, 1), (44.0, 2), (44.0, 1)] {
        let mut got = Vec::new();
        b.frame(vec![], |p| {
            got.clear();
            let left = p.row(|p| {
                p.right();
                got.push(thing(p, 20.0, 30.0));
                p.row(|p| got.extend([thing(p, 30.0, 10.0), thing(p, 40.0, high)]));
                assert!(p.last().right == 372.0 || got[2].width() == 40.0);
                got.push(p.last());
                p.left();
                got.push(thing(p, 10.0, 12.0));
                p.stack(|p| (thing(p, 50.0, 14.0), thing(p, 60.0, 14.0)).0.is_empty());
                got.push(p.last());
                p.width()
            });
            assert_eq!(left, 400.0 - 28.0 - 86.0 - 18.0 - 68.0);
            assert_eq!(p.last(), at(0.0, 0.0, 400.0, high));
        });
        assert_eq!(b.builds, builds, "{high}");
        assert!(got.iter().all(|r| near(r.middle().y, 0.5 * high)), "{got:?}");
        assert_eq!(got[3].right, 372.0);
    }
}

#[test]
fn a_text_wraps_in_what_the_right_group_left() {
    let mut b = Bench::new(400.0, 300.0);
    b.frame(vec![], |p| {
        p.row(|p| {
            p.right();
            thing(p, 100.0, 20.0);
            p.left();
            let r = label(p, "several words that do not fit into the space that there is").rect;
            assert!(r.right < 292.1 && r.height() >= 36.0, "{r:?}");
        });
        // Written last, it gets the rest, and ends at the right end.
        p.row(|p| {
            thing(p, 300.0, 20.0);
            p.right();
            let r = cut_label(p, "several words that do not fit").rect;
            assert!(r.right == 400.0 && r.left >= 308.0 && r.height() == 18.0, "{r:?}");
        });
    });
}

#[test]
fn the_right_group_has_gaps_of_its_own() {
    let mut b = Bench::new(400.0, 300.0);
    b.frame(vec![], |p| {
        p.row(|p| {
            p.right();
            p.left();
            assert_eq!(p.width(), 400.0, "an empty group takes nothing");
            p.right();
            p.gaps.gap.x = 2.0;
            thing(p, 20.0, 20.0);
            assert_eq!(thing(p, 20.0, 20.0).right, 378.0);
            p.space(5.0);
            p.left();
            assert_eq!((p.room().right, p.gaps.gap.x), (358.0 - 2.0 - 5.0 - 8.0, 8.0));
        });
    });
}

#[test]
fn rows_out_of_sight_are_not_built() {
    let mut b = Bench::new(400.0, 300.0);
    let mut first: Vec<Rect> = Vec::new();
    let mut run = |b: &mut Bench, seconds: f64, offset: f32, events: Vec<Event>| {
        let (mut built, mut places) = (0, Vec::new());
        b.later(seconds, events, |p| {
            built = 0;
            places.clear();
            p.scroll(Scroll::vertical().over().offset(offset), "rows", |p| {
                for i in 0..200 {
                    p.stack(|p| {
                        built += 1;
                        thing(p, 50.0, 20.0 + 5.0 * (i % 7) as f32);
                    });
                    places.push(p.last());
                }
            });
        });
        if first.is_empty() {
            first.clone_from(&places);
        }
        // The stick adds a little to the offset.
        let moved = first[0].top - places[0].top;
        assert!((moved - offset).abs() < 3.1);
        for (a, b) in first.iter().zip(&places) {
            assert!(near(a.top - moved, b.top) && a.size() == b.size());
        }
        assert_eq!(places.len(), 200);
        built
    };
    assert!(run(&mut b, 0.0, 0.0, vec![]) < 20, "the sizes are known when it is built for the second time");
    for offset in [0.0, 1000.0, 5000.0] {
        assert!(run(&mut b, 0.01, offset, vec![to(30.0, 40.0)]) < 20);
        assert!(run(&mut b, 0.01, offset, vec![Event::Scroll(Hand::MOUSE, xy(0.0, -3.0))]) < 20);
    }
    // Anything but pointing and scrolling, or a while later: all may have changed.
    assert_eq!(run(&mut b, 0.1, 5000.0, vec![down(300.0, 5.0)]), 200);
    assert_eq!(run(&mut b, 0.1, 5000.0, vec![]), 200, "what was built before the press was handled");
    assert!(run(&mut b, 0.1, 5000.0, vec![]) < 20);
    assert_eq!(run(&mut b, 1.5, 5000.0, vec![]), 200);
}

/// What a click changes out of sight above what was clicked is there in the next frame.
#[test]
fn a_click_may_change_what_is_above_it_out_of_sight() {
    let (mut b, mut tall, mut end) = (Bench::new(200.0, 100.0), false, 0.0);
    for i in 0..8 {
        let events = match i {
            4 => vec![to(20.0, 50.0), down(20.0, 50.0)],
            5 => vec![up(20.0, 50.0)],
            _ => vec![],
        };
        b.later(0.01, events, |p| {
            p.at(at(0.0, -200.0, 200.0, 100.0), |p| {
                p.stack(|p| {
                    thing(p, 50.0, if tall { 80.0 } else { 40.0 });
                });
                end = p.last().bottom;
            });
            tall |= p.react_as(p.name("it"), at(0.0, 40.0, 40.0, 20.0), React::Click).clicked;
        });
        assert_eq!((tall, end), (i >= 5, if i >= 6 { -120.0 } else { -160.0 }), "{i}");
    }
}
#[test]
fn another_width_or_an_open_list_builds_all() {
    let mut b = Bench::new(400.0, 300.0);
    for (width, open, want) in [(300.0, false, 1), (300.0, false, 0), (200.0, false, 1), (200.0, true, 1), (200.0, false, 0)] {
        let mut built = 0;
        if open != b.g.any_popup_open() {
            b.g.toggle_popup(Id::new("list"));
        }
        b.later(0.01, vec![], |p| {
            built = 0;
            p.set_width(width);
            p.space(400.0);
            p.stack(|_| built += 1);
        });
        assert_eq!(built, want, "{width} {open}");
    }
}

#[test]
fn what_is_typed_into_is_built_out_of_sight() {
    let mut b = Bench::new(400.0, 300.0);
    let mut run = |offset: f32, focus: Option<bool>| {
        let mut built = 0;
        b.later(0.01, vec![], |p| {
            p.scroll(Scroll::vertical().offset(offset), "rows", |p| {
                for i in 0..50 {
                    p.row(|p| {
                        let r = p.widget(xy(50.0, 30.0), React::Click).1;
                        if i == 0 {
                            built += 1;
                            match focus {
                                Some(true) => p.gui.focus(r.id),
                                Some(false) => p.gui.unfocus(r.id),
                                None => {}
                            }
                        }
                    });
                }
            });
        });
        (built > 0, b.g.wants_keyboard())
    };
    run(0.0, Some(true));
    for offset in [0.0, 400.0, 1500.0] {
        assert_eq!(run(offset, None), (true, true));
    }
    assert_eq!(run(1500.0, Some(false)), (true, false));
    // Built while it was not in use, it need not be any more.
    run(1500.0, None);
    assert_eq!(run(1500.0, None), (false, false));
}

#[test]
fn a_fold_opens_and_closes() {
    let mut b = Bench::new(400.0, 300.0);
    b.g.animation_time = 0.2;
    let mut run = |events: Vec<Event>| {
        let mut out = (None, 0.0);
        b.later(0.05, events, |p| {
            let inside = fold(p, "Title", |p| thing(p, 50.0, 100.0));
            out = (inside, thing(p, 10.0, 10.0).top);
        });
        out
    };
    assert_eq!(run(vec![]), (None, 38.0));
    let mut last = run(vec![down(20.0, 15.0), up(20.0, 15.0)]).1;
    for _ in 0..8 {
        let (_, top) = run(vec![]);
        assert!(top >= last);
        last = top;
    }
    assert_eq!(run(vec![]), (Some(at(28.0, 38.0, 50.0, 100.0)), 146.0));
    run(vec![down(20.0, 15.0), up(20.0, 15.0)]);
    (0..8).for_each(|_| _ = run(vec![]));
    assert_eq!(run(vec![]), (None, 38.0));
}

#[test]
fn a_row_out_of_sight_wakes_up_in_time() {
    let mut b = Bench::new(400.0, 300.0);
    let mut run = |time: f64| {
        let mut built = 0;
        b.time = time;
        b.frame(vec![], |p| {
            p.scroll(Scroll::vertical(), "rows", |p| {
                for i in 0..50 {
                    p.row(|p| {
                        thing(p, 50.0, 30.0);
                        if i == 40 {
                            built += 1;
                            let left = 0.5 - p.gui.time();
                            if left > 0.0 {
                                p.gui.request_repaint_after(left);
                            }
                        }
                    });
                }
            });
        });
        (built, b.out.repaint_after)
    };
    run(0.0);
    let (built, after) = run(0.2);
    assert!(built == 0 && (after.unwrap() - 0.3).abs() < 1e-9, "{built} {after:?}");
    assert_eq!(run(0.51), (1, None));
    assert_eq!(run(0.52), (0, None));
}

#[test]
fn a_column_is_filled_from_its_lower_end() {
    let mut b = Bench::new(400.0, 300.0);
    b.frame(vec![], |p| {
        p.bottom();
        assert_eq!(thing(p, 100.0, 30.0).bottom, 300.0);
        assert_eq!(thing(p, 100.0, 30.0).bottom, 262.0);
        p.top();
        assert_eq!(p.height(), 300.0 - 76.0);
        assert_eq!(thing(p, 10.0, 10.0).top, 0.0);
    });
}

#[test]
fn lines_columns_and_fixed_places() {
    let mut b = Bench::new(100.0, 300.0);
    b.frame(vec![], |p| {
        p.lines(|p| {
            assert_eq!(thing(p, 60.0, 30.0).left_top(), Xy::ZERO);
            // As wide as a whole line, it goes to its own.
            assert_eq!(label(p, "ten letter").rect.left_top(), xy(0.0, 44.0));
        });
        p.columns(3, |p, i| _ = thing(p, 10.0, 10.0 * (i + 1) as f32));
        assert_eq!(p.last(), at(0.0, 76.0, 100.0, 30.0));
        p.indented(24.0, |p| assert_eq!(thing(p, 10.0, 10.0).left, 24.0));
        assert_eq!(p.last().width(), 34.0);
        let room = p.room();
        p.row_at(at(0.0, 0.0, 50.0, 34.0), |p| assert_eq!(thing(p, 10.0, 10.0).top, 12.0));
        p.at(at(5.0, 5.0, 50.0, 34.0), |p| assert_eq!(thing(p, 10.0, 10.0).left_top(), xy(5.0, 5.0)));
        assert_eq!(p.room(), room);
    });
}

#[test]
fn a_table_has_columns() {
    let mut b = Bench::new(400.0, 300.0);
    let long = "a long text that needs more than one row ".repeat(3);
    b.frame(vec![], |p| {
        let r = table(p, xy(20.0, 4.0), true, &[["ab".into(), "x".into()], ["abcdef".into(), Words::from(&long)]]);
        assert!(r.rect.right <= 400.1);
    });
    let texts: Vec<Rect> = b.shapes().iter().filter_map(|s| if let Shape::Text { pos, run, .. } = s { Some(Rect::new(*pos, run.size)) } else { None }).collect();
    let [a, x, c, l] = texts[..] else { panic!("{texts:?}") };
    assert_eq!((x.left, l.left), (62.0, 62.0));
    assert!(a.bottom < l.top && near(a.middle().y, x.middle().y) && near(c.middle().y, l.middle().y));
}

#[test]
fn shapes_come_out_by_layer() {
    let mut b = Bench::new(400.0, 300.0);
    b.g.begin(0.0, 1.0, vec![]);
    let layers = [Layer::TOOLTIP, Layer::MAIN, Layer::POPUP, Layer::MAIN];
    for (i, layer) in layers.into_iter().enumerate() {
        thing(&mut b.g.part(i, layer, at(0.0, 0.0, 100.0, 100.0)), 10.0 + i as f32, 10.0);
    }
    b.g.end();
    assert_eq!(rects(&b.shapes()).iter().map(|r| r.width()).collect::<Vec<_>>(), [11.0, 13.0, 12.0, 10.0]);
}

#[test]
fn what_is_switched_off_does_nothing() {
    for (on, want) in [(true, 1), (false, 0)] {
        let mut b = Bench::new(400.0, 300.0);
        let mut clicks = 0;
        for events in [vec![], vec![to(10.0, 10.0)], vec![down(10.0, 10.0)], vec![up(10.0, 10.0)], vec![]] {
            b.later(0.1, events, |p| {
                p.only_if(on, |p| p.only_if(true, |p| clicks += usize::from(button(p, "Save").clicked)));
                assert!(p.is_on());
            });
        }
        assert_eq!(clicks, want);
    }
}

#[test]
fn a_text_stands_at_its_point() {
    let mut b = Bench::new(400.0, 300.0);
    b.frame(vec![], |p| {
        for (how, want) in [((Align::Min, Align::Min), xy(100.0, 100.0)), ((Align::Center, Align::Center), xy(86.0, 91.0)), ((Align::Max, Align::Center), xy(72.0, 91.0))] {
            assert_eq!(p.text_at(xy(100.0, 100.0), how, "abcd"), Rect::new(want, xy(28.0, 18.0)));
        }
    });
}

#[test]
fn a_tooltip_and_a_list_are_measured_before_they_show() {
    let mut b = Bench::new(400.0, 300.0);
    let mut chosen = None;
    let mut run = |b: &mut Bench, seconds: f64, events: Vec<Event>| {
        b.later(seconds, events, |p| {
            button(p, "Save").tip(p, "Keeps it");
            let (r, _) = list(p, "list", "what is chosen now", 150.0, |p| {
                let mut out = None;
                for (i, name) in ["one", "two", "a long name for the third of them"].into_iter().enumerate() {
                    if choice(p, i == 1, name).clicked {
                        out = Some(i);
                    }
                }
                out
            });
            chosen = r.flatten().or(chosen);
        });
        (b.g.shapes().items.len(), chosen)
    };
    let (rest, _) = run(&mut b, 0.1, vec![to(20.0, 10.0)]);
    assert_eq!(run(&mut b, 0.4, vec![]).0, rest);
    assert_eq!(run(&mut b, 0.2, vec![]).0, rest + 1, "the tooltip");
    run(&mut b, 0.1, vec![down(20.0, 50.0), up(20.0, 50.0)]);
    let (open, _) = run(&mut b, 0.5, vec![to(20.0, 85.0)]);
    // One is pointed at, one is chosen.
    assert_eq!(open, rest + 5);
    // As wide as the list, which is as wide as its widest entry.
    let widths: Vec<f32> = rects(&b.shapes()).iter().rev().take(2).map(Rect::width).collect();
    assert_eq!(widths, [33.0 * 7.0 + 20.0; 2]);
    assert_eq!(run(&mut b, 0.1, vec![down(200.0, 85.0), up(200.0, 85.0)]).1, Some(0));
    assert!(!b.g.any_popup_open());
}

// ---- Controls

#[test]
fn controls_stay_where_they_are() {
    let mut b = Bench::new(300.0, 400.0);
    let mut on = false;
    let mut run = |events: Vec<Event>| {
        let mut out = Vec::new();
        b.later(1.0, events, |p| {
            out = vec![button(p, "Save"), choice(p, false, "One"), check(p, &mut on, "On").answer];
        });
        (out, b.shapes(), on)
    };
    run(vec![]);
    let (rest, _, _) = run(vec![]);
    for i in 0..3 {
        let m = rest[i].rect.middle();
        let states = [vec![to(299.0, 399.0)], vec![to(m.x, m.y)], vec![down(m.x, m.y)], vec![up(m.x, m.y)]].map(&mut run);
        let told = states.each_ref().map(|(r, ..)| (r[i].pointed, r[i].held, r[i].clicked));
        assert_eq!(told, [(false, false, false), (true, false, false), (true, true, false), (true, false, true)]);
        for (r, ..) in &states {
            assert!(r.iter().zip(&rest).all(|(a, b)| a.rect == b.rect && a.rect.height() >= 30.0));
        }
        assert!(states[0].1 != states[1].1 && states[1].1 != states[2].1);
    }
    assert!(run(vec![]).2);
}

#[test]
fn a_check_box_may_have_no_text() {
    let mut b = Bench::new(300.0, 400.0);
    b.frame(vec![], |p| {
        p.gaps = Gaps::USUAL.scaled(0.5);
        assert_eq!(check(p, &mut false, "").answer.rect.size(), xy(15.0, 15.0));
    });
    for mut on in [true, false] {
        b.frame(vec![], |p| assert_eq!(check(p, &mut on, "").answer.rect, at(0.0, 0.0, 30.0, 30.0)));
        let fills: Vec<Color> = b.shapes().iter().filter_map(|s| if let Shape::Rect { fill, .. } = s { Some(*fill) } else { None }).collect();
        assert_eq!(fills, [if on { b.g.looks.accent } else { b.g.looks.sunken }]);
    }
}

#[test]
fn a_picture_keeps_the_pointer_from_what_is_behind() {
    let mut b = Bench::new(300.0, 400.0);
    for (x, on_it) in [(20.0, true), (200.0, false)] {
        b.later(0.1, vec![to(x, 20.0)], |p| _ = p.put(xy(40.0, 40.0)));
        assert_eq!(b.g.wants_pointer(), on_it);
    }
}

/// What follows a number is still held when typing ends with the press on it.
#[test]
fn names_do_not_change_while_a_number_is_typed() {
    let (mut b, mut n) = (Bench::new(300.0, 400.0), 5_i64);
    let mut run = |events: Vec<Event>| {
        let mut out = (Id::default(), false);
        b.later(1.0, events, |p| {
            number(p, &mut n, Number::of(0..=9_i64));
            let r = button(p, "next");
            out = (r.id, r.held);
        });
        (out, b.g.wants_keyboard())
    };
    let ((name, _), _) = run(vec![]);
    let middle = 15.0;
    run(vec![to(10.0, middle), down(10.0, middle), up(10.0, middle)]);
    assert_eq!(run(vec![]), ((name, false), true));
    assert_eq!(run(vec![down(20.0, 50.0)]), ((name, true), false));
    assert_eq!(run(vec![]), ((name, true), false));
}

#[test]
fn only_what_is_typed_scrolls_to_the_cursor() {
    let (mut b, mut text) = (Bench::new(300.0, 400.0), "ab".to_string());
    let mut run = |events: Vec<Event>| {
        b.later(1.0, events, |p| _ = field(p, &mut text, Field::USUAL));
        (b.g.wants_keyboard(), b.g.reveal.is_some())
    };
    assert_eq!(run(vec![]), (false, false));
    assert_eq!(run(vec![down(10.0, 15.0), up(10.0, 15.0)]), (true, false));
    assert_eq!(run(vec![typed("c")]), (true, true));
    assert_eq!(run(vec![]), (true, false));
    // What the program opens to be typed into has to be seen as well.
    let (mut b, mut text) = (Bench::new(300.0, 400.0), "ab".to_string());
    b.later(1.0, vec![], |p| {
        p.gui.focus(p.next_name());
        field(p, &mut text, Field::USUAL);
    });
    assert!(b.g.reveal.is_some());
}

/// Also if that hand lets go of the field in the same frame.
#[test]
fn a_press_elsewhere_ends_typing() {
    let (mut b, mut text) = (Bench::new(500.0, 400.0), "ab".to_string());
    let mut run = |events: Vec<Event>| {
        b.later(0.1, events, |p| _ = field(p, &mut text, Field::USUAL));
        b.g.wants_keyboard()
    };
    run(vec![]);
    assert!(run(vec![button_of(Hand::Left, 10.0, 15.0, true)]));
    assert!(run(vec![Event::PointerMoved(Hand::Left, xy(200.0, 200.0))]));
    assert!(!run(vec![button_of(Hand::Left, 200.0, 200.0, false), button_of(Hand::Right, 400.0, 300.0, true)]));
}

#[test]
fn a_field_has_a_least_width() {
    let mut b = Bench::new(300.0, 400.0);
    b.frame(vec![], |p| {
        let mut width = |x: f32| field(p, &mut String::new(), Field { size: Some(xy(x, 20.0)), ..Field::USUAL }).answer.rect.size();
        assert_eq!([10.0, 90.0, 900.0].map(&mut width), [xy(40.0, 20.0), xy(90.0, 20.0), xy(300.0, 20.0)]);
    });
}

#[test]
fn buttons_come_in_other_sizes() {
    let mut b = Bench::new(300.0, 400.0);
    b.frame(vec![], |p| {
        let usual = button(p, "Save").rect.size();
        let low = button(p, PushButton { low: true, ..PushButton::of("Save") }).rect.size();
        assert_eq!((usual, low), (xy(48.0, 30.0), xy(48.0, 20.0)));
        assert_eq!(button(p, PushButton { least: xy(90.0, 50.0), ..PushButton::of("Save") }).rect.size(), xy(90.0, 50.0));
    });
}

// ---- Numbers

#[test]
fn a_slider_changes_only_what_is_moved() {
    for number in [true, false] {
        for start in [-2.53, 40.0] {
            let (mut b, mut v, mut changed) = (Bench::new(500.0, 100.0), start, false);
            let how = Slider { step: 1.0, number, ..Slider::of(-12.0..=12.0) };
            for _ in 0..3 {
                b.later(0.1, vec![], |p| changed |= slider(p, &mut v, how).changed);
                assert_eq!((v, changed), (start, false));
            }
            b.later(0.1, vec![down(90.0, 15.0)], |p| changed |= slider(p, &mut v, how).changed);
            assert_eq!((v, changed), (0.0, true));
        }
    }
}

#[test]
fn a_nan_value_is_not_changed_by_doing_nothing() {
    // NaN != NaN must not report a change (and a rewrite) every frame.
    let (mut b, mut v, mut changed) = (Bench::new(500.0, 100.0), f64::NAN, false);
    for _ in 0..3 {
        b.later(0.1, vec![], |p| changed |= slider(p, &mut v, Slider { length: 220.0, number: false, ..Slider::of(0.0..=1.0) }).changed);
        b.later(0.1, vec![], |p| changed |= number(p, &mut v, Number::of(0.0..=1.0)).changed);
    }
    assert!(v.is_nan() && !changed);
}

#[test]
fn a_step_that_is_not_a_number_falls_back_to_the_usual_one() {
    // An infinite or NaN step must not send a drag to an end or lose the grid.
    for step in [f64::NAN, f64::INFINITY] {
        let (mut b, mut v) = (Bench::new(500.0, 100.0), 0_i64);
        let how = Slider { length: 220.0, number: false, step, ..Slider::of(0_i64..=10) };
        b.later(0.1, vec![], |p| _ = slider(p, &mut v, how));
        b.later(0.1, vec![down(110.0, 15.0)], |p| _ = slider(p, &mut v, how));
        assert_eq!(v, 5, "step {step}");
        let (mut b, mut n) = (Bench::new(500.0, 100.0), 10_i64);
        let how = Number { step, ..Number::of(0_i64..=400) };
        let mut run = |events: Vec<Event>| b.later(0.1, events, |p| _ = number(p, &mut n, how));
        run(vec![]);
        run(vec![down(20.0, 15.0)]);
        run(vec![to(60.0, 15.0)]);
        assert!(n > 10 && n < 400, "step {step}: dragged by the usual step, not to an end: {n}");
    }
}

#[test]
fn a_slider_is_taken_by_its_handle() {
    let (mut b, mut v) = (Bench::new(500.0, 100.0), 0.503_f32);
    let mut run = |v: &mut f32, events: Vec<Event>| {
        let (mut changed, mut cancelled, mut held) = (false, 0, false);
        b.later(0.1, events, |p| {
            let e = slider(p, v, Slider { length: 220.0, number: false, ..Slider::of(0.0..=1.0) });
            changed |= e.changed;
            cancelled += usize::from(e.answer.cancelled);
            held = e.answer.held;
        });
        (*v, changed, cancelled, held)
    };
    let x = 10.0 + 0.503 * 200.0 + 7.0;
    run(&mut v, vec![]);
    assert_eq!(run(&mut v, vec![down(x, 15.0), up(x, 15.0)]), (0.503, false, 0, false));
    assert_eq!(run(&mut v, vec![down(x, 15.0)]), (0.503, false, 0, true));
    assert_eq!(run(&mut v, vec![to(x + 20.0, 15.0)]).0, 0.605);
    assert_eq!(run(&mut v, vec![to(900.0, 15.0)]).0, 1.0);
    assert_eq!(run(&mut v, vec![to(-900.0, 15.0)]).0, 0.0);
    for ends in [Event::PointerCancelled(Hand::MOUSE), Event::PointerGone(Hand::MOUSE)] {
        assert_eq!(run(&mut v, vec![to(60.0, 15.0), ends, up(60.0, 15.0)]), (0.0, false, 1, false));
        assert_eq!(run(&mut v, vec![]), (0.0, false, 0, false));
        run(&mut v, vec![down(10.0, 15.0)]);
    }
    // Cancelled, it stays where it was, whatever else came with that.
    run(&mut v, vec![up(10.0, 15.0)]);
    for ends in [Event::PointerCancelled(Hand::MOUSE), Event::PointerGone(Hand::MOUSE)] {
        let held = run(&mut v, vec![down(117.0, 15.0)]).0;
        assert!(held > 0.5);
        assert_eq!(run(&mut v, vec![to(177.0, 15.0), ends, up(197.0, 15.0)]), (held, false, 1, false));
        assert_eq!(run(&mut v, vec![to(117.0, 15.0)]), (held, false, 0, false), "told once");
    }
}

#[test]
fn two_hands_move_two_sliders() {
    let (mut b, mut v) = (Bench::new(500.0, 100.0), [0.0, 1.0]);
    let mut run = |events: Vec<Event>| {
        b.later(0.1, events, |p| v.iter_mut().for_each(|v| _ = slider(p, v, Slider { length: 220.0, number: false, ..Slider::of(0.0..=1.0) })));
        v
    };
    let moved = |hand, x, y| Event::PointerMoved(hand, xy(x, y));
    run(vec![]);
    // Each takes its handle a little beside the middle.
    assert_eq!(run(vec![button_of(Hand::Left, 15.0, 15.0, true), button_of(Hand::Right, 217.0, 53.0, true)]), [0.0, 1.0]);
    assert_eq!(run(vec![moved(Hand::Left, 55.0, 15.0), moved(Hand::Right, 157.0, 53.0)]), [0.2, 0.7]);
    assert_eq!(run(vec![button_of(Hand::Left, 55.0, 15.0, false), moved(Hand::Right, 117.0, 53.0)]), [0.2, 0.5]);
}

#[test]
fn sliders_give_plain_numbers() {
    let ranges = [(0.0, 1.0, 0.0), (-0.2, 0.2, 0.01), (0.4, 5.0, 0.01), (0.0, 1000.0, 0.0), (5.0, 6.1, 0.25), (0.001, 0.002, 0.0)];
    for (a, z, step) in ranges {
        let mut got = Vec::new();
        for x in 10..=210 {
            let (mut b, mut v) = (Bench::new(500.0, 100.0), a);
            for events in [vec![], vec![down(x as f32, 10.0)]] {
                b.later(0.5, events, |p| _ = slider(p, &mut v, Slider { length: 220.0, number: false, step, ..Slider::of(a..=z) }));
            }
            let digits = format!("{v}").trim_start_matches(['-', '0', '.']).len();
            assert!((a..=z).contains(&v) && digits <= 5, "{v}");
            let steps = (v - a) / step;
            assert!(step == 0.0 || (steps - steps.round()).abs() < 1e-6, "{v}");
            got.push(v);
        }
        assert!(got.windows(2).all(|w| w[0] <= w[1]) && got[0] == a);
        assert!(z - got[200] < if step > 0.0 { step } else { 1e-9 }, "reaches the end");
        got.dedup();
        assert!(step > 0.0 || got.len() >= 100);
    }
}

#[test]
fn steps_and_texts_of_numbers() {
    use crate::number::{decimals, number_text, parse_number, round_step, tidy};
    for (v, step, d) in [(0.0013, 0.002, 3), (0.002, 0.002, 3), (0.3, 0.5, 1), (0.051, 0.1, 1), (1.0, 1.0, 0), (3.0, 5.0, 0), (60.0, 100.0, 0), (0.0, 1.0, 0)] {
        assert_eq!((round_step(v), decimals(step)), (step, d));
    }
    assert_eq!([0.25, 1.5, 7.0, 1e-9].map(decimals), [2, 1, 0, 6]);
    assert_eq!([(-0.001, 2), (-0.01, 2), (12.0, 0)].map(|(v, d)| number_text(v, d)), ["0.00", "-0.01", "12"]);
    assert_eq!(tidy(0.1 + 0.2, 0.1), 0.3);
    // Even past the last finite power of ten, a step stays finite and no smaller.
    assert!(round_step(1.5e308).is_finite() && round_step(1.5e308) >= 1.5e308);
    assert_eq!(["1.5", " 1,5 ", "１．５", "+1.5", "−3", "-3"].map(parse_number), [1.5, 1.5, 1.5, 1.5, -3.0, -3.0].map(Some));
    assert!(["", "a", "1.2.3", "nan", "inf"].into_iter().all(|t| parse_number(t).is_none()));
}

#[test]
fn a_number_is_dragged() {
    let (mut b, mut v) = (Bench::new(500.0, 100.0), 10_i64);
    let mut place = None;
    let mut run = |events: Vec<Event>| {
        b.later(0.1, events, |p| {
            let r = number(p, &mut v, 0..=400_i64).answer;
            assert_eq!(*place.get_or_insert(r.rect), r.rect);
        });
        v
    };
    run(vec![]);
    run(vec![down(20.0, 15.0)]);
    let got = [(30.0, 0.0), (60.0, 0.0), (200.0, 0.0), (2000.0, 0.0), (-2000.0, 0.0), (0.0, 40.0)].map(|(x, y)| run(vec![to(20.0 + x, 15.0 + y)]));
    assert!(got[0] > 10 && got[1] > got[0] && got[2] > got[1] + 100, "{got:?}");
    assert!(got[3..5] == [400, 0] && (got[5] - 10).abs() < 20, "{got:?}");
}

#[test]
fn a_number_is_typed() {
    let how = Number { step: 0.1, suffix: " m", ..Number::of(0.0..=50.0) };
    let (up_key, down_key, enter) = (key(Key::Up), key(Key::Down), key(Key::Enter));
    let cases = [
        (vec![typed("37")], enter.clone(), 37.0),
        (vec![typed("37")], key(Key::Escape), 12.34),
        (vec![typed("900")], enter.clone(), 50.0),
        (vec![typed("x")], enter.clone(), 12.34),
        (vec![typed("9")], down(300.0, 80.0), 9.0),
        (vec![typed("9")], key(Key::Tab), 9.0),
        (vec![], enter.clone(), 12.34),
        (vec![up_key.clone(), up_key, down_key], enter, 12.4),
    ];
    for (keys, end, want) in cases {
        let (mut b, mut v) = (Bench::new(500.0, 100.0), 12.34);
        let mut run = |events: Vec<Event>| {
            let mut changed = false;
            b.later(0.1, events, |p| changed |= number(p, &mut v, how).changed);
            (v, changed, b.g.wants_keyboard())
        };
        run(vec![]);
        assert_eq!(run(vec![down(20.0, 15.0), up(20.0, 15.0)]), (12.34, false, true));
        run(vec![]);
        assert_eq!(run(keys), (12.34, false, true));
        assert_eq!(run(vec![end]), (want, want != 12.34, false));
        assert_eq!(run(vec![]), (want, false, false));
    }
}

// ---- Field

struct Writing {
    b: Bench,
    text: String,
    changed: bool,
}

impl Writing {
    fn new(text: &str) -> Self {
        let mut w = Self { b: Bench::new(300.0, 100.0), text: text.into(), changed: false };
        w.build(vec![], true);
        w
    }
    fn build(&mut self, events: Vec<Event>, focus: bool) {
        let (text, changed) = (&mut self.text, &mut self.changed);
        *changed = false;
        self.b.later(1.0, events, |p| {
            let r = field(p, text, Field { width: 116.0, ..Field::USUAL });
            *changed |= r.changed;
            if focus {
                p.gui.focus(r.answer.id);
            }
        });
    }
    fn send(&mut self, events: Vec<Event>) -> &str {
        self.build(events, false);
        &self.text
    }
    fn cursor(&self) -> f32 {
        rects(&self.b.shapes()).last().unwrap().left
    }
}

#[test]
fn typing_is_undone_word_by_word() {
    let (undo, redo) = (ctrl(Key::Letter('Z')), key_with(Key::Letter('Z'), true, true));
    for keys in [vec!["ab cd"], vec!["a", "b", " ", "c", "d"]] {
        let mut w = Writing::new("日本");
        keys.into_iter().for_each(|k| _ = w.send(vec![typed(k)]));
        assert_eq!([0; 3].map(|_| w.send(vec![undo.clone()]).to_owned()), ["日本ab ", "日本", "日本"]);
        assert_eq!(w.send(vec![ctrl(Key::Letter('Y'))]), "日本ab ");
        assert_eq!(w.send(vec![redo.clone()]), "日本ab cd");
        w.send(vec![key(Key::Backspace)]);
        assert_eq!(w.send(vec![key(Key::Backspace)]), "日本ab ");
        assert_eq!(w.send(vec![undo.clone()]), "日本ab cd");
        // Typing ends what could be done again.
        w.send(vec![typed("e")]);
        assert_eq!(w.send(vec![ctrl(Key::Letter('Y'))]), "日本ab cde");
        w.send(vec![undo.clone()]);
        w.send(vec![undo.clone()]);
        assert_eq!(w.send(vec![typed("e"), redo.clone()]), "日本ab e");
        w.text = "new".into();
        w.send(vec![]);
        assert_eq!(w.send(vec![undo.clone()]), "new");
    }
}

#[test]
fn keys_move_and_delete() {
    let mut w = Writing::new("abc def");
    let shift_end = key_with(Key::End, false, true);
    assert_eq!(w.send(vec![ctrl(Key::Left), key(Key::Left), typed("-")]), "abc- def");
    w.send(vec![key(Key::Home), key(Key::Right), shift_end, Event::Copy]);
    assert_eq!(w.b.g.take_copied().as_deref(), Some("bc- def"));
    assert_eq!(w.send(vec![key(Key::Left), key(Key::Delete)]), "ac- def");
    assert_eq!(w.send(vec![key(Key::End), ctrl(Key::Backspace)]), "ac- ");
    assert_eq!(w.send(vec![ctrl(Key::Letter('A')), key(Key::Delete), key(Key::Backspace), key(Key::Delete)]), "");
}

#[test]
fn the_clipboard() {
    let mut w = Writing::new("日本");
    w.send(vec![Event::Copy]);
    assert_eq!((w.b.g.take_copied(), w.changed), (None, false));
    assert_eq!(w.send(vec![key_with(Key::Left, false, true), Event::Cut]), "日");
    assert_eq!((w.b.g.take_copied().as_deref(), w.changed), (Some("本"), true));
    w.send(vec![ctrl(Key::Letter('A')), Event::Paste("x\r\ny\n".into())]);
    assert_eq!((w.text.as_str(), w.changed), ("x y", true));
    w.send(vec![Event::Paste(String::new()), Event::Cut]);
    assert_eq!((w.text.as_str(), w.changed), ("x y", false));
    let mut w = Writing::new("a日本");
    w.send(vec![key_with(Key::Left, false, true), Event::Cut]);
    assert_eq!(w.send(vec![Event::Paste("x\r\ny\n".into())]), "a日x y", "one row stays one");
}

#[test]
fn the_pointer_selects() {
    let mut w = Writing::new("one two");
    let click = |x: f32| vec![down(x, 15.0), up(x, 15.0)];
    // The field starts its text at 8.
    let mut events = click(8.0 + 3.0 * 7.0 + 1.0);
    events.push(typed("!"));
    assert_eq!(w.send(events), "one! two");
    let two = 8.0 + 6.0 * 7.0;
    w.send(click(two));
    let mut second = click(two);
    second.extend(click(two));
    second.push(Event::Copy);
    w.send(second.clone());
    assert_eq!(w.b.g.take_copied().as_deref(), Some("two"));
    second.splice(0..0, click(two));
    w.send(second);
    assert_eq!(w.b.g.take_copied().as_deref(), Some("one! two"));
    w.send(vec![down(9.0, 15.0)]);
    w.send(vec![to(44.0, 15.0)]);
    w.send(vec![up(44.0, 15.0)]);
    w.send(vec![Event::Copy]);
    assert_eq!(w.b.g.take_copied().as_deref(), Some("one! "));
}

/// The same, each press in a frame of its own.
#[test]
fn clicks_soon_after_each_other_select_words() {
    let mut w = Writing::new("one two");
    let click = |w: &mut Writing, seconds: f64, x: f32| {
        for (i, e) in [down(x, 15.0), up(x, 15.0)].into_iter().enumerate() {
            w.b.time += if i == 0 { seconds } else { 0.05 } - 1.0;
            w.send(vec![e]);
        }
    };
    click(&mut w, 1.0, 30.0);
    assert_eq!(w.send(vec![typed("!")]), "one! two");
    click(&mut w, 1.0, 55.0);
    click(&mut w, 0.05, 55.0);
    w.b.time -= 0.95;
    w.send(vec![Event::Copy]);
    assert_eq!(w.b.g.take_copied().as_deref(), Some("two"));
    click(&mut w, 0.05, 55.0);
    w.send(vec![Event::Copy]);
    assert_eq!(w.b.g.take_copied().as_deref(), Some("one! two"));
}

#[test]
fn the_cursor_is_always_in_sight() {
    let mut w = Writing::new("");
    for n in 1..=40 {
        w.send(vec![typed("a")]);
        assert!((w.cursor() - (8.0 + 7.0 * n as f32).min(108.0)).abs() < 1.0);
        let c = w.b.g.shapes().items.last().unwrap();
        assert_eq!(c.shape.bounds(0.0).intersect(c.clip), c.shape.bounds(0.0), "all of it");
    }
    (0..5).for_each(|_| _ = w.send(vec![key(Key::Left)]));
    assert!((w.cursor() - 73.0).abs() < 1.0, "the text stands still while there is room");
    w.send(vec![]);
    w.send(vec![]);
    assert_eq!(w.b.out.repaint_after, None);
    w.send(vec![key(Key::Home)]);
    assert_eq!(w.cursor(), 8.0);
}

#[test]
fn enter_and_escape_end_typing() {
    for (end, want) in [(Key::Enter, "abc"), (Key::Escape, "ab")] {
        let mut w = Writing::new("ab");
        let name = std::cell::Cell::new(Id::default());
        w.b.later(1.0, vec![], |p| name.set(p.next_name()));
        w.build(vec![], true);
        w.send(vec![typed("c"), key(end), typed("d")]);
        assert_eq!((w.text.as_str(), w.b.g.wants_keyboard(), w.b.g.lost_focus(name.get())), (want, false, true));
        assert_eq!(w.send(vec![typed("e")]), want);
        assert!(!w.changed);
    }
    let mut w = Writing::new("ab");
    w.b.later(0.1, vec![], |_| ());
    assert!(!w.b.g.wants_keyboard(), "it is gone");
}

// ---- Colour

#[test]
fn a_colour_is_picked() {
    let first = Color::rgb(200, 40, 40);
    let (mut b, mut color) = (Bench::new(800.0, 700.0), first);
    let mut run = |b: &mut Bench, events: Vec<Event>| {
        let (before, mut changed) = (color, false);
        b.later(0.2, events, |p| changed |= color_choice(p, &mut color).changed);
        assert_eq!(changed, before != color);
        let gradients = b.shapes().iter().filter_map(|s| if let Shape::Gradient { rect, colors, .. } = s { Some((*rect, *colors)) } else { None }).collect::<Vec<_>>();
        (color, gradients)
    };
    let click = |x: f32, y: f32| vec![down(x, y), up(x, y)];
    assert_eq!(run(&mut b, vec![]).1.len(), 0);
    run(&mut b, click(10.0, 10.0));
    let (c, g) = run(&mut b, vec![]);
    assert_eq!((c, g.len()), (first, 7));
    let (square, strip) = (g[0].0, g[5].0);
    let [r, green, blue, _] = run(&mut b, click(strip.left, strip.middle().y)).0 .0;
    assert!(blue == 200 && r.abs_diff(40) <= 4 && green.abs_diff(40) <= 4);
    let is_blue = |c: Color| c.0[2] > 253 && c.0[0] < 5 && c.0[1] < 5;
    let edge = square.inset(0.1);
    assert!(is_blue(run(&mut b, click(edge.right, edge.top)).0));
    assert!(run(&mut b, click(edge.left, edge.top)).0 .0.iter().all(|v| *v > 253));
    assert!(run(&mut b, click(edge.left, square.bottom)).0 == Color::BLACK);
    assert!(is_blue(run(&mut b, click(edge.right, edge.top)).0), "black and white have forgotten nothing");
    assert_eq!(run(&mut b, click(g[1].0.left + 10.0, strip.bottom + 20.0)).0, first);

    // The square is what a press there gives, nearly.
    run(&mut b, vec![down(g[1].0.left + 0.58 * 256.0, strip.middle().y), up(g[1].0.left + 0.58 * 256.0, strip.middle().y)]);
    let (_, g) = run(&mut b, vec![]);
    for (i, j) in (0..21).flat_map(|i| (0..21).map(move |j| (i, j))) {
        let (s, t) = (i as f32 / 20.0, j as f32 / 20.0);
        let got = run(&mut b, click(square.left + s * square.width(), square.top + t * square.height())).0;
        for c in 0..3 {
            let [a, b, x, y] = g[0].1.map(|k| f32::from(k.0[c]));
            let blend = (a + (b - a) * s) * (1.0 - t) + (x + (y - x) * s) * t;
            assert!((blend - f32::from(got.0[c])).abs() <= 1.5, "{s} {t}");
        }
    }
    let last = run(&mut b, vec![]).0;
    run(&mut b, click(790.0, 690.0));
    assert_eq!((run(&mut b, vec![]).1.len(), run(&mut b, vec![]).0), (0, last));
}

// ---- All together

/// What the screen of the test below shows.
#[derive(Clone, Debug, PartialEq)]
struct App {
    on: [bool; 12],
    values: [f32; 12],
    names: [String; 3],
    color: Color,
    chosen: usize,
    clicks: usize,
}

fn screen(p: &mut Part, app: &mut App) {
    let card = Frame { padding: Padding::all(14.0), rounding: 14.0, fill: Color::gray(30), line: None, shadow: Some(Shadow { offset: xy(0.0, 6.0), blur: 24.0, color: Color::black(90) }) };
    p.scroll(Scroll::vertical().shrink([false, false]), "page", |p| {
        for c in 0..6 {
            p.boxed(&card, |p| {
                p.rename(c);
                label(p, Style::size(16.0).strong().of("A card with a title that is rather long for it"));
                for i in 2 * c..2 * c + 2 {
                    p.row(|p| {
                        p.right();
                        slider(p, &mut app.values[i], 0.0..=1.0);
                        p.left();
                        label(p, "A row with a text that wraps").tip(p, "More about it");
                    });
                    p.row(|p| {
                        label(p, if app.on[i] { "This row reacts as a whole" } else { "It is off" });
                    });
                    if p.react(p.last(), React::Click).clicked {
                        app.on[i] = !app.on[i];
                    }
                    p.row(|p| {
                        app.clicks += usize::from(p.only_if(app.on[i], |p| button(p, "Reset")).clicked);
                        cut_label(p, "Something with a long name that is cut off where the row ends, and then some more of it");
                    });
                }
                match c {
                    0 => {
                        let chosen = list(p, "list", ["one", "two", "three"][app.chosen], 120.0, |p| (0..3).find(|i| choice(p, *i == app.chosen, ["one", "two", "three"][*i]).clicked)).0;
                        app.chosen = chosen.flatten().unwrap_or(app.chosen);
                    }
                    1 | 3 => _ = field(p, &mut app.names[c / 2], Field::USUAL),
                    2 => _ = fold(p, "More", |p| p.scroll(Scroll::vertical().max(80.0), "inner", |p| (0..9).for_each(|_| _ = label(p, "line")))),
                    4 => _ = color_choice(p, &mut app.color),
                    _ => {
                        // As a clock does.
                        let left = 0.7 - p.gui.time().rem_euclid(0.7);
                        p.gui.request_repaint_after(left);
                        label(p, if (p.gui.time() / 0.7) as i64 % 2 == 0 { "tick" } else { "tock" });
                    }
                }
            });
        }
    });
}

#[test]
fn skipping_what_is_out_of_sight_changes_nothing() {
    let mut seed = 11_u32;
    let mut random = |below: u32| {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (seed >> 8) % below
    };
    let app = App { on: [true; 12], values: [0.3; 12], names: ["", "ab", "abc"].map(String::from), color: Color::rgb(200, 40, 40), chosen: 0, clicks: 0 };
    let (first, mut skipped) = (app.clone(), 0);
    let mut sides = [false, true].map(|all| (Bench { all, ..Bench::new(420.0, 300.0) }, app.clone()));
    let (mut p, mut is_down) = (xy(100.0, 100.0), false);
    for step in 0..2000 {
        let mut events = Vec::new();
        for _ in 0..random(3) {
            let event = match random(15) {
                0..=3 => {
                    p = xy(random(420) as f32, random(300) as f32);
                    to(p.x, p.y)
                }
                4..=6 => {
                    is_down = !is_down;
                    if is_down { down(p.x, p.y) } else { up(p.x, p.y) }
                }
                7..=9 => {
                    // On something, most of the time.
                    let there: Vec<Rect> = sides[0].0.g.pressable().collect();
                    // The last ones are in an open list.
                    let n = there.len() as u32 + 1;
                    p = there.get(random(n).max(random(n)) as usize).map_or(p, |r| r.middle() + xy(random(20) as f32 - 10.0, 0.0));
                    events.extend([to(p.x, p.y), down(p.x, p.y)]);
                    is_down = false;
                    up(p.x, p.y)
                }
                10 | 11 => Event::Scroll(Hand::MOUSE, xy(0.0, random(400) as f32 - 200.0)),
                12 => Event::Notch(xy(0.0, random(400) as f32 - 200.0)),
                13 => typed("a b"),
                _ => key([Key::Enter, Key::Escape, Key::Backspace, Key::Left][random(4) as usize]),
            };
            events.push(event);
        }
        let seconds = [0.0, 0.011, 0.1, 0.6][random(4) as usize];
        for (b, app) in &mut sides {
            b.later(seconds, events.clone(), |p| screen(p, app));
        }
        let [(a, x), (b, y)] = &sides;
        assert_eq!(x, y, "step {step}");
        same_shapes(a.g.shapes(), b.g.shapes(), step);
        let (s, t) = (a.out.repaint_after, b.out.repaint_after);
        assert!(s.is_some() == t.is_some() && (s.unwrap_or(0.0) - t.unwrap_or(0.0)).abs() < 1e-9, "step {step}: {s:?} {t:?}");
        assert_eq!((a.g.wants_pointer(), a.g.wants_keyboard()), (b.g.wants_pointer(), b.g.wants_keyboard()));
        skipped += usize::from(a.g.before.len() < b.g.before.len());
    }
    // It was a test: many frames left something out, and everything was used.
    let now = &sides[0].1;
    assert!(skipped > 500, "{skipped}");
    assert!(now.on != first.on && now.values != first.values && now.names != first.names && now.color != first.color && now.chosen != first.chosen && now.clicks > 0);
}

fn same_shapes(a: &DrawList, b: &DrawList, step: usize) {
    let different: Vec<(&Clipped, &Clipped)> = a.items.iter().zip(&b.items).filter(|(a, b)| a != b).take(1).collect();
    assert!(different.is_empty() && a.items.len() == b.items.len(), "step {step}: {} and {} shapes, {different:#?}", a.items.len(), b.items.len());
}
