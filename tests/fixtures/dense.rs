//! Shared, explicitly compiled canonical UI corpus. No fabricated UI records.
use studio_domain::{
    DomainError, NoteInput, NotePatternInput, ProjectDocument, ProjectId, SynthParameters,
};
use studio_realtime_contracts::{BeatTime, TICKS_PER_BEAT};
pub fn dense_document(id: ProjectId) -> Result<ProjectDocument, DomainError> {
    let mut document = ProjectDocument::with_id(
        "Corpus original — 64 pistes / 2000 clips / 100000 notes",
        id,
    )?;
    let patterns = (0..64)
        .map(|track| NotePatternInput {
            channel: 0,
            controllers: vec![],
            name: format!("Piste {:02}", track + 1),
            length: BeatTime::from_ticks(2 * TICKS_PER_BEAT),
            notes: (0..50)
                .map(|i| NoteInput {
                    key: 48 + (track % 12) as u8 + (i % 24) as u8,
                    velocity: 70 + (i % 40) as u8,
                    start: BeatTime::from_ticks(i * 2 * TICKS_PER_BEAT / 50),
                    length: BeatTime::from_ticks(TICKS_PER_BEAT / 50),
                })
                .collect(),
        })
        .collect();
    let originals = document.import_note_patterns(
        patterns,
        BeatTime::ZERO,
        SynthParameters {
            gain: 0.02,
            ..SynthParameters::default()
        },
    )?;
    for (track, id) in originals.iter().enumerate() {
        for slot in 1..if track < 16 { 32 } else { 31 } {
            document.duplicate_clip(*id, BeatTime::from_ticks(slot * 2 * TICKS_PER_BEAT))?;
        }
    }
    document.validate()?;
    if document.tracks().len() != 64
        || document.clips().len() != 2000
        || document
            .patterns()
            .iter()
            .map(|p| p.notes().len())
            .sum::<usize>()
            != 100000
    {
        return Err(DomainError("Corpus UI incohérent".into()));
    }
    Ok(document)
}
