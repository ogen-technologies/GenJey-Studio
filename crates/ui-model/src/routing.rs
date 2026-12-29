//! Causal routing presentation from the durable graph, never a second mixer.
use studio_domain::{ConnectionId, PortId, ProjectDocument, SendTap, TrackId, TrackKind};
fn gain_read(d: &ProjectDocument, track: TrackId) -> bool {
    d.automation().iter().any(|l| {
        l.address().track() == track
            && matches!(
                l.address(),
                studio_domain::ParameterAddress::TrackControl {
                    parameter: studio_domain::TrackControlParameter::Gain,
                    ..
                }
            )
            && l.enabled()
    })
}
fn destination_path(d: &ProjectDocument, destination: PortId, gates: &[ConnectionId]) -> String {
    let mut names = Vec::new();
    let mut port = destination;
    for _ in 0..d.tracks().len() {
        match port {
            PortId::MasterInput => {
                names.push("Master".to_owned());
                break;
            }
            PortId::BusInput(id) => {
                let Some(t) = d.track(id) else {
                    names.push("Bus absent".into());
                    break;
                };
                names.push(format!(
                    "{}{}{}",
                    t.name(),
                    if d.effective_track_mute(t.id()) {
                        " [MUET]"
                    } else {
                        ""
                    },
                    if gain_read(d, t.id()) {
                        " [volume Read]"
                    } else if t.gain() == 0.0 {
                        " [fader nul]"
                    } else {
                        ""
                    }
                ));
                let Some(c) = d
                    .routing()
                    .connections()
                    .iter()
                    .find(|c| c.id() == ConnectionId::Main(id))
                else {
                    names.push("sans sortie principale".into());
                    break;
                };
                if !gates.contains(&c.id()) {
                    names.push("[principale exclue par SOLO]".into());
                }
                port = c.destination();
            }
            _ => {
                names.push("Port destination invalide".into());
                break;
            }
        }
    }
    names.join(" → ")
}
pub fn sound_path(d: &ProjectDocument, id: TrackId) -> String {
    let Some(track) = d.track(id) else {
        return "Piste absente".into();
    };
    let gates = d.audible_connections();
    let incoming: Vec<_> = d
        .routing()
        .connections()
        .iter()
        .filter(|c| c.destination() == PortId::BusInput(id))
        .filter_map(|c| match c.source() {
            PortId::TrackOutput(t) => d.track(t).map(|t| t.name()),
            _ => None,
        })
        .collect();
    let source = match track.kind() {
        TrackKind::Bus | TrackKind::Group if incoming.is_empty() => "Bus sans entrée audio".into(),
        TrackKind::Bus | TrackKind::Group => format!("Entrées : {}", incoming.join(", ")),
        TrackKind::Audio => format!(
            "{} clips audio",
            d.placements().iter().filter(|p| p.track() == id).count()
        ),
        _ => "Instrument et notes de cette piste".into(),
    };
    let main = d
        .routing()
        .connections()
        .iter()
        .find(|c| c.id() == ConnectionId::Main(id));
    let mut text = format!(
        "{source} → inserts{}.\nSortie principale : {}{}{}{}.",
        if d.effective_track_mute(id) {
            " [MUET : toutes les sorties coupées]"
        } else {
            ""
        },
        main.map(|c| destination_path(d, c.destination(), &gates))
            .unwrap_or_else(|| "aucune sortie connectée".into()),
        if main.is_some_and(|c| !gates.contains(&c.id())) {
            " · principale exclue par SOLO"
        } else {
            ""
        },
        if d.effective_track_mute(id) {
            " · source MUET"
        } else {
            ""
        },
        if gain_read(d, id) {
            " · volume Read (base conservée)"
        } else if track.gain() == 0.0 {
            " · fader nul"
        } else {
            ""
        }
    );
    for c in d.routing().connections().iter().filter(|c| {
        c.source() == PortId::TrackOutput(id) && matches!(c.id(), ConnectionId::Send(_))
    }) {
        text.push_str(&format!(
            "\nSend {} · gain {} · {}{}{} → {}.",
            match c.id() {
                ConnectionId::Send(id) => id,
                _ => 0,
            },
            c.gain(),
            match c.tap() {
                SendTap::PreFader => "pré-fader (ignore gain/pan)",
                SendTap::PostFader => "post-fader",
            },
            if !gates.contains(&c.id()) {
                " · exclu par SOLO"
            } else {
                " · autorisé"
            },
            if d.effective_track_mute(id) {
                " · source MUET"
            } else {
                ""
            },
            destination_path(d, c.destination(), &gates)
        ));
    }
    for lane in d.automation().iter().filter(|l| l.address().track() == id) {
        text.push_str(&format!(
            "\nAutomation {} : {} · {} points · {:?}. La base reste distincte{}.",
            match lane.address() {
                studio_domain::ParameterAddress::TrackControl {
                    parameter: studio_domain::TrackControlParameter::Gain,
                    ..
                } => "volume",
                studio_domain::ParameterAddress::TrackControl { .. } => "panoramique",
                studio_domain::ParameterAddress::ClipControl {
                    parameter: studio_domain::TrackControlParameter::Gain,
                    ..
                } => "gain du clip",
                studio_domain::ParameterAddress::ClipControl { .. } => "panoramique du clip",
                studio_domain::ParameterAddress::EffectControl { .. } => "effet",
            },
            if lane.enabled() {
                "Read demandé"
            } else {
                "bypass"
            },
            lane.points().len(),
            lane.interpolation(),
            if lane.enabled() {
                " et n’est pas appliquée à cette cible tant que Read est actif"
            } else {
                " et redevient audible"
            }
        ));
    }
    if let Some(parent) = d.track_group_parent(id) {
        text.push_str(&format!(
            "\nGroupe visuel : {}. La hiérarchie seule ne modifie pas le routage.",
            d.track(parent).map(|t| t.name()).unwrap_or("absent")
        ));
    }
    if track.kind() == TrackKind::Group {
        text.push_str("\nMUET coupe aussi les membres et leurs détecteurs ; SOLO autorise les descendants et les entrées audio connectées. Gain/pan/inserts traitent seulement ce bus.");
    }
    let mut lookahead = 0.0;
    for device in track.effects() {
        if let Some(instance) = d.device(*device)
            && let studio_domain::DeviceKind::Effect {
                program: studio_realtime_contracts::EffectProgram::Compressor { lookahead_ms, .. },
                bypassed,
            } = instance.kind()
        {
            lookahead += lookahead_ms;
            let detector = d
                .routing()
                .sidechains()
                .iter()
                .find(|c| c.destination() == PortId::SidechainInput(*device));
            text.push_str(&format!(
                "\nCompresseur #{}{} · détecteur : {}.",
                device.get(),
                if *bypassed {
                    " [bypass, latence conservée]"
                } else {
                    ""
                },
                detector
                    .map(|c| {
                        let source = match c.source() {
                            PortId::TrackOutput(t) => d.track(t),
                            _ => None,
                        };
                        format!(
                            "{} · gain {} · {:?}{} · indépendant du SOLO",
                            source.map(|t| t.name()).unwrap_or("absent"),
                            c.gain(),
                            c.tap(),
                            if source.is_some_and(|t| d.effective_track_mute(t.id())) {
                                " [source MUET]"
                            } else {
                                ""
                            }
                        )
                    })
                    .unwrap_or_else(|| "entrée de cet insert (interne)".into())
            ));
        }
    }
    if lookahead == 0.0 {
        text.push_str("\nLookahead de cette piste : 0 ms. La durée du delay est un effet musical ; PDC calculée par le moteur.");
    } else {
        text.push_str(&format!("\nLookahead de cette piste : {lookahead} ms, conservé en bypass et arrondi aux samples à la fréquence moteur. PDC calculée par le moteur, distincte de la latence périphérique."));
    }
    text
}
