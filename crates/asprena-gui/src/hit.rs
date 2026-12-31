//! What the pointer is aimed at.
//!
//! A laser cannot be held on a small thing, so beside one it still counts: on the bare ground
//! of a page or a list, the nearest thing within reach is meant, and what is meant already
//! stays so a little longer than another thing would need to take its place.

use crate::answer::React;
use crate::geom::{Xy, Rect};
use crate::gui::{Id, Layer};

/// So far (points) beside a thing it is still aimed at (see `Gui::reach`) …
pub(crate) const REACH: f32 = 10.0;
/// … and one aimed at already seems this much nearer.
const KEEP: f32 = 3.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Widget {
    pub id: Id,
    pub layer: Layer,
    /// The part that can be seen.
    pub rect: Rect,
    /// Nothing when disabled.
    pub sense: React,
    /// It would react if it was not disabled.
    pub dead: bool,
}

impl Widget {
    fn is_on(&self, p: Xy) -> bool {
        !self.rect.is_empty() && self.rect.contains(p)
    }
    fn reacts(&self) -> bool {
        self.sense.clicks() || self.sense.drags()
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Hits {
    /// What a press would click or drag.
    pub click: Option<Id>,
    pub drag: Option<Id>,
    /// Every widget under the pointer, and what it is aimed at.
    pub contains: Vec<Id>,
    /// Those of them that nothing aimed at lies over.
    pub hovered: Vec<Id>,
}

impl Hits {
    /// Becomes what is at `p`. `widgets` from back to front. `last`: what was aimed at before.
    pub fn aim(&mut self, widgets: &[Widget], p: Option<Xy>, last: Option<Id>, reach: f32) {
        (self.click, self.drag) = (None, None);
        self.contains.clear();
        self.hovered.clear();
        // A point that is not a place (NaN, endless) aims at nothing. Without this a
        // NaN distance comes out as 0 and the front widget is meant.
        if let Some(p) = p.filter(|p| p.x.is_finite() && p.y.is_finite()) {
            find(self, widgets, p, last, reach);
        }
    }
}

fn find(hits: &mut Hits, widgets: &[Widget], p: Xy, last: Option<Id>, reach: f32) {
    // An open list hides what is behind it. Tooltips only show something.
    let widgets = &widgets[..widgets.partition_point(|w| w.layer < Layer::TOOLTIP)];
    let layer = widgets.iter().rev().find(|w| w.is_on(p)).map_or(Layer::MAIN, |w| w.layer);
    let start = widgets.partition_point(|w| w.layer < layer);
    let widgets = &widgets[start..widgets.partition_point(|w| w.layer <= layer)];

    // The front one of those that are for pointing at.
    let direct = widgets.iter().rposition(|w| w.is_on(p) && (w.reacts() || w.dead));
    // What can only be dragged is the ground for the things on it.
    let ground = direct.map(|i| widgets[i]).filter(|w| !w.dead && !w.sense.clicks());
    let near = || {
        let first = direct.map_or(0, |i| i + 1);
        let on_ground = |w: &Widget| ground.map_or(true, |g| g.rect.contains(w.rect.middle()));
        let mut best = (reach, None);
        for (i, w) in widgets.iter().enumerate().skip(first) {
            if !w.reacts() || w.rect.is_empty() || !on_ground(w) {
                continue;
            }
            let d = distance(w.rect, p);
            let seems = if last == Some(w.id) { d - KEEP } else { d };
            if seems <= best.0 {
                best = (seems, Some(i));
            }
        }
        best.1
    };
    let target = if reach > 0.0 && (direct.is_none() || ground.is_some()) { near().or(direct) } else { direct };

    if let Some(i) = target {
        let w = widgets[i];
        hits.click = w.sense.clicks().then_some(w.id);
        // A page can be dragged by what lies on it.
        let below = || widgets[..i].iter().rev().find(|w| w.sense.drags() && w.is_on(p)).map(|w| w.id);
        hits.drag = if w.sense.drags() { Some(w.id) } else { below() };
    }
    for (i, w) in widgets.iter().enumerate() {
        if w.is_on(p) || target == Some(i) {
            hits.contains.push(w.id);
            if target.map_or(true, |t| i >= t) {
                hits.hovered.push(w.id);
            }
        }
    }
}

fn distance(r: Rect, p: Xy) -> f32 {
    let x = (r.left - p.x).max(p.x - r.right).max(0.0);
    let y = (r.top - p.y).max(p.y - r.bottom).max(0.0);
    x.hypot(y)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::xy;

    const PAGE: u8 = 0;

    fn aim(widgets: &[Widget], p: Xy, last: Option<Id>, reach: f32) -> Hits {
        let mut hits = Hits::default();
        hits.aim(widgets, Some(p), last, reach);
        hits
    }

    fn widget(name: u8, layer: Layer, [x, y, w, h]: [f32; 4], sense: React) -> Widget {
        Widget { id: Id::new(name), layer, rect: Rect::corners(xy(x, y), xy(x + w, y + h)), sense, dead: false }
    }
    /// A page with two buttons 12 apart, a slider with a number beside it, and a button that
    /// is off beside one that is not.
    fn page() -> Vec<Widget> {
        let at = |name, place, sense| widget(name, Layer::MAIN, place, sense);
        let mut all = vec![
            at(PAGE, [0.0, 0.0, 300.0, 300.0], React::Drag),
            at(1, [20.0, 20.0, 50.0, 20.0], React::Click),
            at(2, [82.0, 20.0, 50.0, 20.0], React::Click),
            at(3, [20.0, 80.0, 100.0, 20.0], React::Drag),
            at(4, [124.0, 80.0, 30.0, 20.0], React::Both),
            at(5, [20.0, 140.0, 40.0, 20.0], React::Point),
            at(6, [64.0, 140.0, 40.0, 20.0], React::Click),
        ];
        all[5].dead = true;
        all
    }
    fn aimed(all: &[Widget], x: f32, y: f32, last: Option<u8>) -> (Option<Id>, Option<Id>) {
        let h = aim(all, xy(x, y), last.map(Id::new), REACH);
        (h.click, h.drag)
    }
    fn ids(click: Option<u8>, drag: Option<u8>) -> (Option<Id>, Option<Id>) {
        (click.map(Id::new), drag.map(Id::new))
    }

    #[test]
    fn beside_a_button_it_is_still_meant() {
        let all = page();
        assert_eq!(aimed(&all, 45.0, 30.0, None), ids(Some(1), Some(PAGE)));
        assert_eq!(aimed(&all, 45.0, 48.0, None), ids(Some(1), Some(PAGE)));
        assert_eq!(aimed(&all, 45.0, 55.0, None), ids(None, Some(PAGE)));
        assert_eq!(aimed(&all, 299.0, 299.0, None), ids(None, Some(PAGE)));
    }

    #[test]
    fn between_two_the_nearer_one_is_meant_and_trembling_does_not_change_it() {
        let all = page();
        assert_eq!(aimed(&all, 75.0, 30.0, None), ids(Some(1), Some(PAGE)));
        assert_eq!(aimed(&all, 77.0, 30.0, None), ids(Some(2), Some(PAGE)));
        assert_eq!(aimed(&all, 77.0, 30.0, Some(1)), ids(Some(1), Some(PAGE)));
        assert_eq!(aimed(&all, 79.0, 30.0, Some(1)), ids(Some(2), Some(PAGE)));
        // Right on another one there is no doubt.
        assert_eq!(aimed(&all, 82.5, 30.0, Some(1)), ids(Some(2), Some(PAGE)));
    }

    #[test]
    fn what_is_pointed_at_does_not_give_way_to_its_neighbour() {
        let all = page();
        assert_eq!(aimed(&all, 119.0, 90.0, None), ids(None, Some(3)), "the end of a slider");
        assert_eq!(aimed(&all, 126.0, 90.0, None), ids(Some(4), Some(4)));
        assert_eq!(aimed(&all, 58.0, 150.0, None), ids(None, Some(PAGE)), "a button that is off");
    }

    #[test]
    fn an_open_list_hides_what_is_behind_and_a_tooltip_does_not() {
        let mut all = page();
        all.push(widget(7, Layer::POPUP, [0.0, 0.0, 100.0, 100.0], React::Point));
        all.push(widget(8, Layer::POPUP, [5.0, 60.0, 90.0, 20.0], React::Click));
        assert_eq!(aimed(&all, 45.0, 30.0, None), ids(None, None));
        assert_eq!(aimed(&all, 45.0, 55.0, None), ids(Some(8), None));
        assert_eq!(aimed(&all, 110.0, 30.0, None), ids(Some(2), Some(PAGE)));
        all.push(widget(9, Layer::TOOLTIP, [100.0, 0.0, 200.0, 200.0], React::Point));
        assert_eq!(aimed(&all, 110.0, 30.0, None), ids(Some(2), Some(PAGE)));
    }

    #[test]
    fn a_pointer_nowhere_aims_at_nothing() {
        // A NaN point is not beside anything: its distance must not come out as 0.
        for p in [xy(f32::NAN, f32::NAN), xy(f32::INFINITY, 30.0), xy(45.0, f32::NAN)] {
            for reach in [0.0, REACH] {
                let h = aim(&page(), p, None, reach);
                assert_eq!((h.click, h.drag, h.contains.len(), h.hovered.len()), (None, None, 0, 0), "{p:?} reach {reach}");
            }
        }
    }

    #[test]
    fn without_reach_only_what_is_pointed_at_counts() {
        let h = aim(&page(), xy(45.0, 42.0), None, 0.0);
        assert_eq!((h.click, h.drag), ids(None, Some(PAGE)));
    }

    #[test]
    fn a_row_is_not_lit_while_a_button_on_it_is() {
        let row = widget(1, Layer::MAIN, [0.0, 0.0, 200.0, 40.0], React::Click);
        let all = [row, widget(2, Layer::MAIN, [10.0, 10.0, 30.0, 20.0], React::Click), widget(3, Layer::MAIN, [12.0, 12.0, 20.0, 10.0], React::Point)];
        let h = aim(&all, xy(15.0, 15.0), None, REACH);
        assert_eq!((h.hovered.len(), h.contains.len(), h.hovered.contains(&Id::new(1_u8))), (2, 3, false));
        assert_eq!(aim(&all, xy(150.0, 20.0), None, REACH).hovered, [Id::new(1_u8)]);
    }
}
