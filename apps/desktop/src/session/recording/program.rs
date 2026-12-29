//! Numeric recording preparation on the GUI/control thread, never in QML or RT.
use serde::Deserialize;
use studio_realtime_contracts::{
    BeatTime, CaptureSpec, MetronomeProgram, PreparedRecording, ProjectRevision, PunchMask,
    RecordingLeadIn, SourceFrame, TICKS_PER_BEAT, TransportPosition,
};
use studio_recording::RecordingIntent;
#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(super) struct PreparationInput {
    lead: Lead,
    bars: u8,
    record_beat: f64,
    end_beat: Option<f64>,
    punch: Option<PunchInput>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
enum Lead {
    None,
    CountIn,
    PreRoll,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct PunchInput {
    start_beat: f64,
    end_beat: f64,
}
fn position(value: f64, rate: u32, tempo: u32) -> Result<TransportPosition, String> {
    if !value.is_finite() || !(0.0..=100000.0).contains(&value) {
        return Err("Position musicale invalide".into());
    }
    let ticks = (value * TICKS_PER_BEAT as f64).round() as i64;
    Ok(TransportPosition(
        BeatTime::from_ticks(ticks).to_frames(rate, tempo),
    ))
}
pub(super) fn prepare(
    input: PreparationInput,
    spec: CaptureSpec,
    revision: ProjectRevision,
    clock: MetronomeProgram,
    playing: bool,
) -> Result<RecordingIntent, String> {
    let target = position(input.record_beat, spec.sample_rate, clock.tempo_milli_bpm())?;
    let lead = match input.lead {
        Lead::None => {
            if input.bars != 0 {
                return Err("Sans préparation : zéro mesure attendue".into());
            }
            RecordingLeadIn::None
        }
        Lead::CountIn => RecordingLeadIn::CountIn { bars: input.bars },
        Lead::PreRoll => {
            if !(1..=4).contains(&input.bars) {
                return Err("Pré-roll : choisir une à quatre mesures".into());
            }
            let duration = clock
                .pulse_frame(
                    -i64::from(input.bars) * i64::from(clock.time_signature().0),
                    spec.sample_rate,
                )
                .map_err(|e| format!("Pré-roll : {e:?}"))?
                .0;
            RecordingLeadIn::PreRoll {
                start: TransportPosition(
                    target
                        .0
                        .checked_add(duration)
                        .ok_or("Position de pré-roll hors limites")?,
                ),
            }
        }
    };
    if playing && !matches!(lead, RecordingLeadIn::None) {
        return Err("Mettre en pause avant le décompte ou le pré-roll".into());
    }
    let stop = input
        .end_beat
        .map(|v| position(v, spec.sample_rate, clock.tempo_milli_bpm()))
        .transpose()?;
    let program = PreparedRecording::new(spec, revision, clock, target, stop, lead)
        .map_err(|e| match e {
            studio_realtime_contracts::RecordingProgramError::LeadInTooLong=>"La préparation dépasse 60 secondes ; réduire les mesures ou ajuster métrique/tempo".into(),
            studio_realtime_contracts::RecordingProgramError::InvalidLeadIn=>"Choisir une à quatre mesures de préparation".into(),
            studio_realtime_contracts::RecordingProgramError::InvalidPosition=>"Vérifier les bornes de prise : entrée/sortie dans le projet, ou entrée au début de la boucle confirmée".into(),
            _=>format!("Programme de prise refusé : {e:?}"),
        })?;
    let punch = input
        .punch
        .map(|p| {
            let range = spec
                .loop_range
                .ok_or("Punch bouclé : activer une boucle confirmée")?;
            let start = position(p.start_beat, spec.sample_rate, clock.tempo_milli_bpm())?.0;
            let end = position(p.end_beat, spec.sample_rate, clock.tempo_milli_bpm())?.0;
            PunchMask::new(
                SourceFrame(start as u64),
                SourceFrame(end as u64),
                SourceFrame((range.end.0 - range.start.0) as u64),
            )
            .map_err(|e| format!("Punch bouclé : {e:?}"))
        })
        .transpose()?;
    RecordingIntent::new(program, punch).map_err(|e| format!("Intention refusée : {e:?}"))
}
#[cfg(test)]
mod tests {
    use super::*;
    use studio_realtime_contracts::{CaptureChannels, CaptureId, CaptureLoop, EngineEpoch};
    fn spec() -> CaptureSpec {
        CaptureSpec {
            id: CaptureId(7),
            epoch: EngineEpoch(9),
            sample_rate: 48000,
            track: 1,
            channels: CaptureChannels::Stereo,
            loop_range: None,
        }
    }
    fn input(s: &str) -> PreparationInput {
        serde_json::from_str(s).unwrap()
    }
    #[test]
    fn serialized_clock_rejects_invalid_meter_before_any_dsp() {
        assert!(
            serde_json::from_str::<MetronomeProgram>(
                r#"{"tempo_milli_bpm":120000,"numerator":4,"denominator":0}"#
            )
            .is_err()
        );
        let clock = MetronomeProgram::default();
        assert_eq!(
            serde_json::from_str::<MetronomeProgram>(&serde_json::to_string(&clock).unwrap())
                .unwrap(),
            clock
        );
    }
    #[test]
    fn countin_and_preroll_hold_distinct_preparation_and_reject_while_playing() {
        let s = r#"{"lead":"countIn","bars":1,"recordBeat":0,"endBeat":1,"punch":null}"#;
        let i = prepare(
            input(s),
            spec(),
            ProjectRevision(2),
            MetronomeProgram::default(),
            false,
        )
        .unwrap();
        assert_eq!(i.program().lead_in(), RecordingLeadIn::CountIn { bars: 1 });
        assert_eq!(i.program().lead_frames().unwrap(), 96000);
        assert!(
            prepare(
                input(s),
                spec(),
                ProjectRevision(2),
                MetronomeProgram::default(),
                true
            )
            .is_err()
        );
        let i = prepare(
            input(&s.replace("countIn", "preRoll")),
            spec(),
            ProjectRevision(2),
            MetronomeProgram::default(),
            false,
        )
        .unwrap();
        assert_eq!(
            i.program().lead_in(),
            RecordingLeadIn::PreRoll {
                start: TransportPosition(-96000)
            }
        );
    }
    #[test]
    fn loop_punch_is_relative_to_raw_loop_and_linear_end_is_exclusive() {
        let mut s = spec();
        s.loop_range = Some(CaptureLoop {
            start: TransportPosition(24000),
            end: TransportPosition(120000),
        });
        let i=prepare(input(r#"{"lead":"none","bars":0,"recordBeat":1,"endBeat":null,"punch":{"startBeat":1,"endBeat":3}}"#),s,ProjectRevision(3),MetronomeProgram::default(),false).unwrap();
        assert_eq!(i.punch().unwrap().start(), SourceFrame(24000));
        assert_eq!(i.punch().unwrap().end(), SourceFrame(72000));
        assert!(
            prepare(
                input(r#"{"lead":"none","bars":0,"recordBeat":1,"endBeat":1,"punch":null}"#),
                spec(),
                ProjectRevision(3),
                MetronomeProgram::default(),
                false
            )
            .is_err()
        );
        assert!(
            serde_json::from_str::<PreparationInput>(
                r#"{"lead":"countIn","bars":1,"recordBeat":0,"unknown":0}"#
            )
            .is_err()
        );
    }
}
