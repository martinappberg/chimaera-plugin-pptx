//! What `deck_edit` needs of a whole deck, read a slide at a time
//! (`Pkg::each_slide`): its snapshot (`snapshot::Snapshot::of`, slide by
//! slide) and each slide's outline: identity, place, whether it reads, and
//! its clicks; the timeline text of the slides an answer prints. Nothing
//! else of a slide's model outlives the slide, so an edit of a deck with
//! many shapes holds their snapshot, never their model.

use crate::edit::Pkg;
use crate::snapshot::{SlideSnap, Snapshot};

/// One slide as an edit's answer and its checks need it.
#[derive(Debug, Clone, PartialEq)]
pub struct Outline {
    pub id: u32,
    /// 1-based, in the deck's order.
    pub n: usize,
    pub part: String,
    pub hidden: bool,
    /// Why the slide's part wasn't read.
    pub unread: Option<String>,
    /// Its timeline's clicks.
    pub clicks: usize,
    /// Its timeline text (`read::timeline_lines`), for the slides asked.
    pub lines: Option<Vec<String>>,
}

/// The deck as an edit sees it, before or after its operations.
#[derive(Debug, Clone)]
pub struct View {
    pub snap: Snapshot,
    pub slides: Vec<Outline>,
}

impl View {
    /// A whole deck's model as a view (what `view` makes of its package).
    pub fn of_deck(deck: &crate::pptx::Deck) -> View {
        View {
            snap: Snapshot::of(deck, ""),
            slides: deck
                .slides
                .iter()
                .map(|s| Outline {
                    id: s.id,
                    n: s.n,
                    part: s.part.clone(),
                    hidden: s.hidden,
                    unread: s.unread.clone(),
                    clicks: s.timeline.clicks(),
                    lines: Some(crate::read::timeline_lines(s)),
                })
                .collect(),
        }
    }

    pub fn slide(&self, id: u32) -> Option<&Outline> {
        self.slides.iter().find(|s| s.id == id)
    }

    /// Shape `id` is on slide `slide`.
    pub fn has_shape(&self, slide: u32, id: u32) -> bool {
        self.snap
            .slides
            .iter()
            .any(|s| s.id == slide && s.shapes.iter().any(|sh| sh.id == id))
    }
}

/// `pkg` read slide by slide under `stamp`; the timeline text kept for the
/// slides in `timelines`.
pub fn view(pkg: &Pkg, stamp: &str, timelines: &[u32]) -> Result<View, String> {
    let mut snaps = Vec::new();
    let mut slides = Vec::new();
    pkg.each_slide(&mut |_, s| {
        if snaps.len() < crate::snapshot::SLIDES_MAX {
            snaps.push(SlideSnap::of(&s));
        }
        slides.push(Outline {
            id: s.id,
            n: s.n,
            part: s.part.clone(),
            hidden: s.hidden,
            unread: s.unread.clone(),
            clicks: s.timeline.clicks(),
            lines: timelines
                .contains(&s.id)
                .then(|| crate::read::timeline_lines(&s)),
        });
        Ok(())
    })?;
    Ok(View {
        snap: Snapshot {
            stamp: stamp.to_string(),
            texts: true,
            notes_full: true,
            slides: snaps,
        },
        slides,
    })
}
