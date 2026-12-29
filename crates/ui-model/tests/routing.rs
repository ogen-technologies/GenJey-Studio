use studio_domain::{ProjectDocument, SendTap};
#[test]
fn sound_path_separates_closed_main_active_send_and_downstream_mute() {
    let mut d = ProjectDocument::new("Diagnostic");
    let a = d.create_audio_track("Source".into()).unwrap();
    let b = d.create_bus_track("Retour".into()).unwrap();
    d.add_send(a, b, 0.25, SendTap::PreFader).unwrap();
    d.set_track_solo(b, true).unwrap();
    let path = studio_ui_model::sound_path(&d, a);
    assert!(path.contains("Sortie principale : Master · principale exclue par SOLO"));
    assert!(path.contains("pré-fader (ignore gain/pan) · autorisé → Retour → Master"));
    d.set_track_solo(b, false).unwrap();
    d.set_track_output(a, Some(b)).unwrap();
    d.set_track_mix(b, 1.0, 0.0, true).unwrap();
    assert!(studio_ui_model::sound_path(&d, a).contains("Retour [MUET] → Master"));
}
