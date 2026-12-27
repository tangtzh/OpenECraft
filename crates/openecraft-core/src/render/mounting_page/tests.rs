use super::*;
use crate::sample::demo_project;

fn mounting(prj: &Project) -> usize {
    prj.pages.iter().position(|p| matches!(p.kind, PageKind::Mounting(_))).unwrap()
}

/// Where the outlines of the page lie: the corners of every polygon drawn.
#[derive(Default)]
struct Corners(Vec<P>);

impl Draw for Corners {
    fn line(&mut self, a: P, b: P, _: f32, _: Ink, _: bool) {
        self.0.extend([a, b]);
    }
    fn poly(&mut self, pts: &[P], _: bool, _: f32, _: Ink, _: bool) {
        self.0.extend(pts);
    }
    fn circle(&mut self, _: P, _: f32, _: f32, _: Ink, _: bool) {}
    fn text(&mut self, _: P, _: &str, _: f32, _: Anchor, _: VAnchor, _: Ink) {}
    fn image(&mut self, _: &ImageItem) {}
}

#[test]
fn the_views_say_where_the_page_draws_the_items() {
    let mut prj = demo_project();
    let pi = mounting(&prj);
    let an = Analysis::build(&prj);
    // All faces side by side, and the plate alone at a larger scale.
    for only in [None, Some(Face::Plate)] {
        prj.pages[pi].mounting_face = only;
        let (ei, views) = views(&prj, pi).unwrap();
        let e = &prj.layout.enclosures[ei];
        let mut drawn = Corners::default();
        draw_page(&mut drawn, &prj, &an.index, &an, pi, &Opts::default());
        let v = views.iter().find(|v| v.face == Face::Plate).unwrap();
        let ducts: Vec<_> = e.items.iter().filter(|i| i.face == Face::Plate && i.kind == ItemKind::Duct).collect();
        assert!(!ducts.is_empty());
        for it in ducts {
            for q in [it.rect().min, it.rect().max] {
                let at = v.at(q);
                assert!(v.area.expand(0.01).contains(at), "{q:?} {:?}", v.area);
                assert!(drawn.0.iter().any(|c| c.dist(at) < 0.05), "{only:?} {q:?}");
                assert!(v.on_face(at).dist(q) < 0.1);
            }
        }
    }
}

#[test]
fn only_a_mounting_layout_page_has_views() {
    let mut prj = demo_project();
    let pi = mounting(&prj);
    assert!(views(&prj, 0).is_none() && views(&prj, 10_000).is_none());
    prj.layout.enclosures.clear();
    assert!(views(&prj, pi).is_none());
}
