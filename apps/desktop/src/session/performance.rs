//! Armed scene takes remain separate from the project until a reviewed pass
//! is committed as a single controller command. Clips and media stay in place.
use super::*;
use journal::{Context, Operation, Review, Worker};
use serde::Deserialize;
use serde_json::{Value, json};
use studio_audio_engine::{PerformancePort, RenderPlan};
use studio_domain::{PerformanceRegionId, PerformanceRegionInput as Region};
mod journal;
#[cfg(test)]
mod tests;

#[derive(Default)]
pub(super) struct Performance {
    port: Option<PerformancePort>,
    scope: Option<JobTag>,
    job: Option<Worker>,
    review: Option<Review>,
    committed: Option<u64>,
    generation: u64,
    detail: String,
    selection: usize,
    cache: RefCell<Option<(u64, String)>>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    session: String,
    revision: String,
    pass: Option<usize>,
    id: Option<String>,
    start: Option<f64>,
    end: Option<f64>,
    phase: Option<f64>,
    enabled: Option<bool>,
}
fn region_projection(d: &ProjectDocument, r: Region, id: Option<u64>) -> Value {
    let b = |t: BeatTime| t.ticks() as f64 / TICKS_PER_BEAT as f64;
    let track = d.track(r.track).map_or("Piste absente", |t| t.name());
    let source = r
        .clip
        .map(|c| {
            d.clip(c)
                .and_then(|c| c.name())
                .map(str::to_owned)
                .unwrap_or_else(|| format!("Clip {}", c.get()))
        })
        .unwrap_or_else(|| "Stop".into());
    json!({"id":id.map(|id|id.to_string()),"track":r.track.get().to_string(),"clip":r.clip.map(|id|id.get().to_string()),
        "name":format!("{} · {} · {} · {:.3} – {:.3}",if r.enabled{"Actif"}else{"Inactif"},track,source,b(r.start),b(r.end)),
        "start":b(r.start),"end":b(r.end),"phase":b(r.phase),"enabled":r.enabled})
}

impl Session {
    pub(super) fn attach_performance(&mut self, plan: &mut RenderPlan) {
        self.close_performance();
        self.performance.generation = self.generation;
        self.performance.port = Some(plan.performance_port());
    }
    pub(super) fn performance_busy(&self) -> bool {
        self.performance.job.is_some()
    }
    pub(super) fn close_performance(&mut self) {
        if let Some(worker) = &self.performance.job {
            worker.stop()
        }
        self.performance.port = None;
        self.performance.scope = None;
        if self.performance.generation != self.generation {
            self.performance = Performance {
                generation: self.generation,
                ..Default::default()
            };
        }
    }
    fn launch_take_job(&mut self, operation: Operation) -> Result<(), String> {
        let worker = Worker::start(self.dir.clone(), operation)?;
        self.performance.generation = self.generation;
        self.performance.scope = Some(self.tag());
        self.performance.job = Some(worker);
        Ok(())
    }
    fn clear_take(&mut self) -> Result<(), String> {
        let review = self
            .performance
            .review
            .as_ref()
            .ok_or("Aucune prise à retirer")?;
        let expected = review.saved.clone();
        self.launch_take_job(Operation::Clear(expected))?;
        self.performance.detail = "Fermeture de la prise…".into();
        Ok(())
    }
    pub(super) fn poll_performance(&mut self) {
        if self.performance.generation != self.generation {
            self.performance = Performance {
                generation: self.generation,
                ..Default::default()
            };
            return;
        }
        if let Some(job) = &self.performance.job {
            if job.recording
                && self
                    .performance
                    .scope
                    .is_none_or(|tag| !tag.matches(self.tag()))
            {
                job.stop();
            }
            let Some(reply) = job.poll() else { return };
            self.performance.job = None;
            if let Some(port) = reply.port
                && self.performance.port.is_none()
                && self
                    .performance
                    .scope
                    .is_some_and(|tag| tag.matches(self.tag()))
            {
                self.performance.port = Some(port);
            }
            self.performance.scope = None;
            self.performance.cache.take();
            self.performance.detail = match reply.result {
                Ok(Some(review)) => {
                    let warning = review.draft.warning.clone();
                    self.performance.review = Some(review);
                    self.performance.selection = 0;
                    format!("Prise à vérifier avant validation. {warning}")
                }
                Ok(None) => {
                    self.performance.review = None;
                    let applied = self.performance.committed.take().is_some();
                    if applied {
                        "Passe appliquée. Reprendre l’arrangement pour entendre la prise.".into()
                    } else {
                        "Brouillon abandonné".into()
                    }
                }
                Err(e) => {
                    self.performance.committed = None;
                    e
                }
            };
            self.status = self.performance.detail.clone();
        }
        if let Some(rev) = self.performance.committed
            && self.performance.job.is_none()
            && [self.journal_revision, self.saved_revision]
                .into_iter()
                .flatten()
                .any(|r| r.0 >= rev)
            && let Err(e) = self.clear_take()
        {
            self.performance.committed = None;
            self.performance.detail = e;
        }
    }
    pub(super) fn dispatch_performance(
        &mut self,
        command: &str,
        target: &str,
    ) -> Result<bool, String> {
        if !command.starts_with("performance.") {
            return Ok(false);
        }
        if target.len() > 4096 {
            return Err("Commande trop volumineuse".into());
        }
        let req: Request =
            serde_json::from_str(target).map_err(|e| format!("Prise de scènes invalide · {e}"))?;
        if req.session != self.generation.to_string()
            || req.revision != self.document_revision().to_string()
        {
            return Err("Projet modifié. Recharger la prise de scènes.".into());
        }
        if command == "performance.stop" {
            if let Some(job) = self.performance.job.as_ref().filter(|j| j.recording) {
                job.stop();
                self.performance.detail = "Fin de prise demandée…".into();
                return Ok(true);
            }
            return Err("Aucune prise en cours".into());
        }
        if self.performance_busy() || self.capture_busy() || self.opening || self.closing {
            return Err("Terminer l’opération en cours avant de modifier les prises".into());
        }
        let snapshot = self.controller.snapshot();
        let document = &snapshot.document;
        let project = document.id().get();
        let edit = match command {
            "performance.arm" | "performance.recover" => {
                if self.performance.review.is_some() {
                    return Err("Valider ou abandonner la prise en attente".into());
                }
                let op = if command == "performance.recover" {
                    Operation::Recover(project)
                } else {
                    self.require_audio_revision()?;
                    let context = Context {
                        project,
                        tempo: document.tempo_milli_bpm(),
                        revision: self.document_revision(),
                        rate: self.audio_rate.ok_or("Fréquence audio inconnue")?,
                    };
                    Operation::Capture(
                        Box::new(
                            self.performance
                                .port
                                .take()
                                .ok_or("Attendre la préparation audio")?,
                        ),
                        context,
                    )
                };
                self.launch_take_job(op)?;
                self.performance.detail = "Ouverture du journal des scènes…".into();
                return Ok(true);
            }
            "performance.discard" => {
                self.clear_take()?;
                return Ok(true);
            }
            "performance.select" | "performance.commit" => {
                let review = self
                    .performance
                    .review
                    .as_ref()
                    .ok_or("Aucune prise à valider")?;
                let index = req.pass.ok_or("Passe manquante")?;
                let pass = review.draft.passes.get(index).ok_or("Passe absente")?;
                if command == "performance.select" {
                    self.performance.selection = index;
                    self.performance.cache.take();
                    return Ok(true);
                }
                if self.performance.committed.is_some()
                    || review.draft.revision != self.document_revision()
                {
                    return Err("Le projet a changé depuis cette prise. Validation annulée.".into());
                }
                EditCommand::CommitPerformance {
                    regions: pass.clone(),
                }
            }
            "performance.toggle" => EditCommand::SetPerformanceEnabled {
                enabled: req.enabled.ok_or("État requis")?,
            },
            "performance.edit" | "performance.remove" => {
                let id = PerformanceRegionId::new(
                    req.id
                        .as_deref()
                        .ok_or("Région manquante")?
                        .parse()
                        .map_err(|_| "Identité de région invalide")?,
                );
                let mut r = document
                    .performance_regions()
                    .iter()
                    .find(|r| r.id() == id)
                    .ok_or("Région absente")?
                    .input();
                let region = if command == "performance.remove" {
                    None
                } else {
                    r.start = beat(req.start.ok_or("Début requis")?)?;
                    r.end = beat(req.end.ok_or("Fin requise")?)?;
                    r.phase = beat(req.phase.ok_or("Phase requise")?)?;
                    r.enabled = req.enabled.ok_or("État requis")?;
                    Some(r)
                };
                EditCommand::EditPerformance { id, region }
            }
            _ => return Err("Commande de prise de scènes inconnue".into()),
        };
        if command != "performance.commit" && self.performance.review.is_some() {
            return Err("Valider ou abandonner la prise avant d’éditer les régions".into());
        }
        let admission = self.reserve()?;
        self.controller.execute(edit).map_err(|e| e.to_string())?;
        if command == "performance.commit" {
            self.performance.committed = Some(self.document_revision());
            self.performance.detail =
                "Passe appliquée. Attente du journal du projet avant de libérer le brouillon."
                    .into();
        }
        self.queue_update(admission)?;
        Ok(true)
    }
    pub(crate) fn performance_projection(&self) -> String {
        let p = &self.performance;
        let revision = self.document_revision();
        let cache = p.cache.borrow();
        if let Some((rev, s)) = &*cache
            && *rev == revision
            && p.job.is_none()
        {
            return s.clone();
        }
        drop(cache);
        let doc = &self.controller.snapshot().document;
        let recording = p.job.as_ref().is_some_and(|w| w.recording);
        let pending = p.review.as_ref();
        let clipped = pending.is_some_and(|r| r.draft.revision != revision);
        let detail = if p.committed.is_none() && clipped {
            "Projet modifié depuis cette prise. Seule la révision d’origine peut la valider."
        } else {
            p.detail.as_str()
        };
        let selected = pending.and_then(|r| r.draft.passes.get(p.selection));
        let regions: Vec<_> = if let Some(pass) = selected {
            pass.iter()
                .map(|r| region_projection(doc, *r, None))
                .collect()
        } else if recording {
            Vec::new()
        } else {
            doc.performance_regions()
                .iter()
                .map(|r| region_projection(doc, r.input(), Some(r.id().get())))
                .collect()
        };
        let passes = pending
            .map(|r| {
                r.draft
                    .passes
                    .iter()
                    .enumerate()
                    .map(
                        |(i, pass)| json!({"name":format!("Passe {} · {} régions",i+1,pass.len())}),
                    )
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        let result=json!({"session":self.generation.to_string(),"revision":revision.to_string(),
       "busy":p.job.is_some(),"recording":recording,"armed":p.job.as_ref().is_some_and(Worker::armed),
       "count":p.job.as_ref().map_or(0,Worker::count),"review":pending.is_some(),"detail":detail,
       "canCommit":!clipped&&pending.is_some()&&p.committed.is_none()&&p.job.is_none(),
       "passes":passes,"selection":p.selection,"regions":regions,"committed":p.committed.is_some()}).to_string();
        if p.job.is_none() {
            *p.cache.borrow_mut() = Some((revision, result.clone()));
        }
        result
    }
}
