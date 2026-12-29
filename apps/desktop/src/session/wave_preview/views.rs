//! Bounded view protocol. Local frame indices are always inclusive/exclusive,
//! width is in physical pixels. An empty list cancels just this surface.
use super::*;
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashSet, VecDeque},
    time::{Duration, Instant},
};

const MAX_JSON: usize = 256 * 1024;
const MAX_ITEMS: usize = 2048;
const MAX_WIDTH: usize = 8192;
const MAX_STEP: usize = 1 << 30; // covers one hour at 192 kHz
const REPLY_ITEMS: usize = 32;
const REPLY_POINTS: usize = MAX_WIDTH + 1; // unaligned window straddles one more cell

#[derive(Clone, Copy, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
enum Surface {
    Editor,
    Arrangement,
    Browser,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Query {
    session: String,
    revision: String,
    view: Surface,
    serial: u64,
    items: Vec<Item>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Item {
    id: String,
    from: usize,
    to: usize,
    width: usize,
    step: Option<usize>,
}

impl Item {
    fn level(&self) -> Option<usize> {
        if self.from >= self.to || !(1..=MAX_WIDTH).contains(&self.width) {
            return None;
        }
        let span = self.to - self.from;
        let step = match self.step {
            Some(step) => step,
            None => span.div_ceil(self.width).checked_next_power_of_two()?,
        };
        (step.is_power_of_two() && step <= MAX_STEP && span.div_ceil(step) <= MAX_WIDTH)
            .then_some(step)
    }
}

#[derive(Serialize)]
#[serde(untagged)]
enum ResultItem {
    Audio {
        id: String,
        from: usize,
        to: usize,
        first: i64,
        step: usize,
        points: Vec<[f32; 6]>,
    },
    Failed {
        id: String,
        failed: bool,
    },
}

#[derive(Serialize)]
struct Reply<'a> {
    session: &'a str,
    revision: &'a str,
    view: Surface,
    serial: u64,
    items: Vec<ResultItem>,
}

struct Prepared {
    id: String,
    local: Range<usize>,
    source: Option<Source>,
    step: usize,
    points: usize,
}

pub(super) struct Batch {
    query: Query,
    dir: PathBuf,
    pending: VecDeque<Prepared>,
    failed: HashSet<String>,
}

impl Batch {
    fn new(mut query: Query, dir: PathBuf, document: &ProjectDocument) -> Self {
        // A large arrangement costs one pass over the project, without
        // cloning its snapshot or scanning it again for each visible clip.
        let indexed = query.items.len() > 4;
        let clips = indexed.then(|| {
            document
                .clips()
                .iter()
                .map(|c| (c.id(), c))
                .collect::<HashMap<_, _>>()
        });
        let assets = indexed.then(|| {
            document
                .assets()
                .iter()
                .map(|a| (a.id(), a))
                .collect::<HashMap<_, _>>()
        });
        let resolve = |item: &Item| {
            let id = ClipId::new(item.id.parse().ok()?);
            if id.get().to_string() != item.id {
                return None;
            }
            let clip = match &clips {
                Some(index) => *index.get(&id)?,
                None => document.clip(id)?,
            };
            let asset = clip.asset()?;
            let asset = match &assets {
                Some(index) => *index.get(&asset)?,
                None => document.asset(asset)?,
            };
            let source = Source::new(clip, asset)?;
            (item.to <= source.clip.len()).then_some(source)
        };
        let pending = std::mem::take(&mut query.items)
            .into_iter()
            .map(|item| {
                let level = item.level();
                let source = level.and_then(|_| resolve(&item));
                let local = item.from..item.to;
                let step = level.unwrap_or(1);
                let points = if source.is_some() {
                    local.len().div_ceil(step) + 1
                } else {
                    0
                };
                Prepared {
                    id: item.id,
                    local,
                    source,
                    step,
                    points,
                }
            })
            .collect();
        Self {
            query,
            dir,
            pending,
            failed: HashSet::new(),
        }
    }

    pub(super) fn done(&self) -> bool {
        self.pending.is_empty()
    }

    fn item(&mut self, cache: &Cache, cancel: &AtomicBool, item: Prepared) -> ResultItem {
        let Prepared {
            id,
            local,
            source,
            step,
            ..
        } = item;
        if let Some(source) = source
            && !self.failed.contains(source.asset.hash())
        {
            match cache.read(&self.dir, &source.asset, cancel, |reader| {
                cache.tiles.render(reader, &source, local.clone(), step)
            }) {
                Ok((first, points)) => {
                    return ResultItem::Audio {
                        id,
                        from: local.start,
                        to: local.end,
                        first,
                        step,
                        points,
                    };
                }
                Err(_) => {
                    // A corrupt long source referenced by many clips must
                    // not trigger another full hash for each one in this lot.
                    self.failed.insert(source.asset.hash().to_owned());
                }
            }
        }
        ResultItem::Failed { id, failed: true }
    }

    pub(super) fn render(&mut self, cache: &Cache, cancel: &AtomicBool) -> String {
        let start = Instant::now();
        let mut items = Vec::new();
        let mut total = 0;
        while let Some(next) = self.pending.front() {
            if cancel.load(Ordering::Acquire) {
                return String::new();
            }
            if items.len() == REPLY_ITEMS
                || total + next.points > REPLY_POINTS
                || (!items.is_empty() && start.elapsed() >= Duration::from_millis(8))
            {
                break;
            }
            total += next.points;
            let item = self.pending.pop_front().unwrap();
            items.push(self.item(cache, cancel, item));
        }
        serde_json::to_string(&Reply {
            session: &self.query.session,
            revision: &self.query.revision,
            view: self.query.view,
            serial: self.query.serial,
            items,
        })
        .expect("finite waveform reply")
    }
}

impl Session {
    pub(crate) fn request_wave_views(&mut self, json: &str) -> Result<(), String> {
        if self.closing || self.opening || json.len() > MAX_JSON {
            return Err("Demande d’aperçu indisponible ou trop grande".into());
        }
        let query: Query = serde_json::from_str(json).map_err(|_| "Demande d’aperçu invalide")?;
        let scope = self.wave_scope();
        if query.session != scope.generation.to_string()
            || query.revision != scope.revision.to_string()
            || query.serial > (1 << 53) - 1
            || query.items.len() > MAX_ITEMS
            || query.items.iter().any(|i| i.id.len() > 20)
        {
            return Err("Demande d’aperçu périmée ou hors limites".into());
        }
        let slot = &mut self.preview.views[query.view as usize];
        if query.items.is_empty() {
            if let Some(worker) = slot {
                worker.cancel();
            }
            return Ok(());
        }
        let batch = Batch::new(
            query,
            self.dir.clone(),
            &self.controller.snapshot().document,
        );
        Worker::submit(slot, &self.preview.cache, scope, Job::Views(batch))
    }

    pub(crate) fn take_wave_views(&mut self) -> Option<String> {
        if self.closing || self.opening {
            return None;
        }
        let scope = self.wave_scope();
        // Keep a stream of arrangement replies from starving the other views.
        let views = &mut self.preview.views;
        for i in 0..views.len() {
            let index = (self.preview.next + i) % views.len();
            if let Some(worker) = &mut views[index]
                && let Some(reply) = worker.take(scope)
            {
                self.preview.next = (index + 1) % views.len();
                return Some(reply);
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hour_long_sources_and_overflowing_inputs_cannot_expand_the_reply() {
        let mut item = Item {
            id: "1".into(),
            from: 0,
            to: 192_000 * 3600,
            width: 1,
            step: None,
        };
        assert_eq!(item.level(), Some(1 << 30));
        for width in [1, 120, 1280, 3840, MAX_WIDTH] {
            item.width = width;
            let step = item.level().unwrap();
            assert!(step.is_power_of_two());
            assert!(item.to.div_ceil(step) <= width);
        }
        item.width = 1;
        item.to = usize::MAX;
        assert!(item.level().is_none());
        item.step = Some(1);
        assert!(item.level().is_none());
    }
}
