use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
    time::{SystemTime, UNIX_EPOCH},
};
fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .into()
}
fn cargo() -> Command {
    let mut c = Command::new(std::env::var("CARGO").unwrap_or_else(|_| "cargo".into()));
    c.current_dir(root());
    c
}
fn checked(c: &mut Command) -> Result<(), String> {
    println!("Exécution : {c:?}");
    let status = c.status().map_err(|e| e.to_string())?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("Échec ({status}) : {c:?}"))
    }
}
// Native JACK startup can wait inside its library when a server is inaccessible.
// Keep the hardware verification child bounded; this is a control/I/O process,
// never the audio callback. Kill/reap only the child created by this invocation.
fn checked_deadline(c: &mut Command, deadline: std::time::Duration) -> Result<(), String> {
    checked_exit_deadline(c, deadline, 0)
}
fn checked_exit_deadline(
    c: &mut Command,
    deadline: std::time::Duration,
    expected_code: i32,
) -> Result<(), String> {
    println!("Exécution bornée ({deadline:?}, sortie attendue {expected_code}) : {c:?}");
    let mut child = c.spawn().map_err(|e| e.to_string())?;
    let started = std::time::Instant::now();
    loop {
        if let Some(status) = child.try_wait().map_err(|e| e.to_string())? {
            return if status.code() == Some(expected_code) {
                Ok(())
            } else {
                Err(format!("Échec ({status}) : {c:?}"))
            };
        }
        if started.elapsed() >= deadline {
            let kill = child.kill();
            let wait = child.wait();
            return Err(format!(
                "INCOMPLETE_TIMEOUT : opération dépasse {deadline:?} ; child arrêté ({kill:?}, {wait:?}), aucune validation réussie"
            ));
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
}
fn build(packages: &[&str], release: bool) -> Result<(), String> {
    let mut c = cargo();
    c.args(["build", "--locked"]);
    if release {
        c.arg("--release");
    }
    for p in packages {
        c.args(["-p", p]);
    }
    checked(&mut c)
}
fn target(release: bool) -> PathBuf {
    let base = std::env::var_os("CARGO_TARGET_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| root().join("target"));
    base.join(if release { "release" } else { "debug" })
}
fn unique(prefix: &str) -> PathBuf {
    std::env::temp_dir().join(format!(
        "{prefix}-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos()
    ))
}
fn main() {
    if let Err(e) = run() {
        eprintln!("xtask : {e}");
        std::process::exit(1);
    }
}
fn run() -> Result<(), String> {
    let a: Vec<_> = std::env::args().skip(1).collect();
    match a.first().map(String::as_str){
        Some("doctor")=>doctor(),
        Some("run")=>{build(&["studio-desktop"],false)?;checked(Command::new(target(false).join("studio-desktop")).args(&a[1..]).current_dir(root()))},
        Some("verify")=>{let profile=if a.get(1).map(String::as_str)==Some("--profile"){a.get(2).map(String::as_str)}else{None};verify(profile.ok_or("verify --profile core|desktop|desktop-offscreen|audio [--release]")?, a.get(3).map(String::as_str)==Some("--release"))},
        Some("package") if a.get(1).map(String::as_str)==Some("--target")&&a.get(2).map(String::as_str)==Some("ubuntu")=>package(),
        _=>Err("Commandes : doctor | run [DOSSIER_PROJET] | verify --profile core|desktop|desktop-offscreen|audio | package --target ubuntu".into())
    }
}
fn doctor() -> Result<(), String> {
    println!("Diagnostic GenJey Studio en lecture seule. Aucun réglage système modifié.");
    println!(
        "{}",
        fs::read_to_string("/etc/os-release").map_err(|e| e.to_string())?
    );
    for (exe, args) in [
        ("rustc", vec!["--version"]),
        ("cargo", vec!["--version"]),
        ("qtpaths6", vec!["--qt-version"]),
        ("g++", vec!["-dumpversion"]),
        ("dpkg-deb", vec!["--version"]),
        ("/usr/bin/ffmpeg", vec!["-version"]),
    ] {
        match Command::new(exe).args(args).output() {
            Ok(o) => println!(
                "{exe} : {}",
                String::from_utf8_lossy(&o.stdout)
                    .lines()
                    .next()
                    .unwrap_or("échec")
            ),
            Err(e) => println!("{exe} absent : {e}"),
        }
    }
    println!(
        "Session : Wayland={} X11={}",
        std::env::var_os("WAYLAND_DISPLAY").is_some(),
        std::env::var_os("DISPLAY").is_some()
    );
    println!(
        "/dev/snd visible={} ; /dev/dri visible={}",
        Path::new("/dev/snd").exists(),
        Path::new("/dev/dri").exists()
    );
    println!(
        "ALSA sequencer : /dev/snd/seq présent={} ; SDK={} ; MIDI INPUT sélectionné par feature midi-input, découverte explicite",
        Path::new("/dev/snd/seq").exists(),
        std::env::var("STUDIO_ALSA_INCLUDE")
            .unwrap_or_else(|_| "SDK système (libasound2-dev)".into())
    );
    println!(
        "JACK : {}",
        std::env::var("STUDIO_JACK_LIBRARY")
            .unwrap_or_else(|_| "libjack.so.0 système ; PipeWire via pw-jack si installé".into())
    );
    let q = std::env::var("QMAKE").unwrap_or_else(|_| "qmake6".into());
    match Command::new(q)
        .args(["-query", "QT_INSTALL_HEADERS"])
        .output()
    {
        Ok(o) => {
            let path = String::from_utf8_lossy(&o.stdout).trim().to_string();
            println!(
                "Headers Qt : {path} présents={}",
                Path::new(&path).join("QtCore/QObject").exists()
            );
        }
        Err(e) => println!("SDK Qt manquant : {e}"),
    }
    println!(
        "Un inventaire ne valide ni accès aux sockets, ni écoute. Vérification : core, desktop, audio séparés."
    );
    Ok(())
}
fn source_identifier() -> Result<String, String> {
    let source_file = root().join("SOURCE_REVISION");
    if !root().join(".git").exists() && source_file.is_file() {
        let sha = fs::read_to_string(source_file).map_err(|e| e.to_string())?;
        let sha = sha.trim();
        if sha.len() != 40 || !sha.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err("SOURCE_REVISION invalide".into());
        }
        // An extracted archive can be edited. Its origin is not a clean-tree verdict.
        return Ok(format!("ARCHIVE(base{sha})"));
    }
    let sha = Command::new("git")
        .args(["rev-parse", "HEAD"])
        .current_dir(root())
        .output()
        .map_err(|e| e.to_string())?;
    if !sha.status.success() {
        return Err("Identification du commit Git impossible".into());
    }
    let state = Command::new("git")
        .args(["status", "--porcelain", "--untracked-files=normal"])
        .current_dir(root())
        .output()
        .map_err(|e| e.to_string())?;
    if !state.status.success() {
        return Err("État Git impossible à vérifier".into());
    }
    let source = String::from_utf8_lossy(&sha.stdout).trim().to_string();
    Ok(if state.stdout.is_empty() {
        source
    } else {
        format!("UNCOMMITTED(base{source})")
    })
}
fn verify(profile: &str, release: bool) -> Result<(), String> {
    if release && !matches!(profile, "desktop" | "desktop-offscreen") {
        return Err("--release est disponible pour desktop et desktop-offscreen".into());
    }
    let source = source_identifier()?;
    println!("VALIDATED_SOURCE={} PROFILE={profile}", source);
    match profile {
        "core" => {
            println!(
                "Suites obligatoires : temps, domaine/transactions, DSP, moteur/allocations/saturation, médias, stockage/journal/incidents, workers bornés, compilation/parcours audio. Qt et périphériques exclus explicitement."
            );
            let listing = cargo()
                .args([
                    "test",
                    "--locked",
                    "--workspace",
                    "--exclude",
                    "studio-desktop",
                    "--features",
                    "studio-platform-linux/midi-input",
                    "--",
                    "--list",
                ])
                .output()
                .map_err(|e| e.to_string())?;
            if !listing.status.success() {
                return Err(format!(
                    "Découverte des tests échouée : {}",
                    String::from_utf8_lossy(&listing.stderr)
                ));
            }
            let discovered = String::from_utf8_lossy(&listing.stdout);
            for required in [
                "master_preview_and_published_float_match_the_same_graph_with_a_split_delay_and_conversion",
                "transient_safety_beats_the_loudness_target_and_latency_does_not_move_the_peak",
                "stale_plans_cancellation_and_existing_files_publish_nothing",
                "solo_keeps_other_tracks_inspectable_without_changing_the_master",
                "external_compression_follows_the_real_detector_tap_and_bypass",
                "stereo_reference_tone_across_delivery_rates",
                "anti_phase_and_inter_sample_peaks_survive_stereo_analysis",
                "isolated_reverb_continues_after_final_clip_in_playback_and_natural_wav",
                "reverb_return_preserves_device_group_and_direct_signal_in_one_undo",
                "effect_chain_edits_preserve_links_and_make_each_copy_independent_in_one_undo",
                "peak_ceiling_attenuates_the_whole_stereo_mix_once_including_delays_and_tails",
                "peak_cancel_during_either_pass_and_destination_race_never_publish",
                "displaced_mix_temporaries_never_publish_or_remove_the_replacement",
                "destroying_the_editor_keeps_its_lock_until_the_running_job_finishes",
                "guarded_audio_recording_stays_anchored_when_project_moves_after_validation",
                "guarded_midi_recording_keeps_the_lease_and_rejects_a_replacement_project",
                "freeze_is_after_inserts_before_mix_and_compensates_lookahead_once",
                "freeze_does_not_store_trailing_silence_from_a_longer_track",
                "schema11_timing_and_linked_patterns_survive_first_controller_edit",
                "compatible_revision_restores_a_voice_due_to_finish_inside_its_first_block",
                "secondary_channel_pedal_stays_in_the_pattern_without_affecting_the_primary_voice",
                "take_plays_only_its_interval_at_recorded_phase_then_releases_arrangement",
                "manual_gestures_are_heard_then_released_at_the_reported_audio_frame",
                "sequencer_writes_only_the_explicit_external_port_and_sustain_releases_in_order",
                "sync_pitch_and_cut_keep_the_same_pcm_after_reopen",
                "sum_matches_master_with_group_shared_return_detector_automation_pdc_range_and_release",
                "schema10_keeps_automation_linked_notes_and_originals_before_first_schema12_append",
                "stretch_flushes_block_aligned_48khz_tail_at_125_to_120_bpm",
                "curve_with_real_delay_reverb_undo_save_portable_reopen_and_pcm24_export_matches_the_common_engine",
                "output_window_matches_full_mix_with_delay_reverb_and_seeded_dither",
                "tpdf_is_seeded_block_invariant_unbiased_and_one_lsb_on_both_integer_formats",
                "frozen_revision_media_and_effects_reopen_after_source_move_without_historical_journal",
                "cancellation_cleanup_preserves_foreign_entries_and_replaced_media",
                "automated_zero_and_137_sample_paths_align_sample_by_sample",
                "rise_and_fall_in_one_block_survive_all_quanta_and_rt_heap_observer",
                "real_schema9_labels_journal_and_previous_survive_migration_and_first_durable_curve",
                "schema10_links_survive_real_save_reopen_journal_and_undo_without_new_fields",
                "shared_notes_detach_and_default_duplicate_have_identical_audible_wav_for_synth_and_sampler",
                "domain_detachment_undo_redo_and_paused_adoption_preserve_exact_live_audio_then_noteoffs",
                "internal_instruments_keep_held_phase_through_identity_adoption_pause_undo_redo_and_noteoff_without_rt_heap_work",
                "musical_link_scope_is_canonical_and_ids_are_expanded_only_for_the_selected_clip",
                "batch_names_survive_target_track_and_each_instance_edit_is_independent",
                "comp_removal_preserves_shared_takes_and_all_original_assets",
                "schema8_to9_only_adds_null_labels_preserves_audio_launcher_and_exact_backups",
                "instance_name_is_consistent_across_summary_list_detail_and_falls_back_without_mutating_content",
                "clocks_round_trip_and_negative_preroll",
                "installed_ffmpeg_preserves_gapless_dimensions_and_finite_float_signal",
                "file_size_limit_stops_the_child_without_changing_parent_limit",
                "mp3_import_is_gapless_float_wav_deduplicated_and_portable_without_original",
                "failed_or_invalid_decoder_and_cancelled_import_remove_all_temporaries",
                "batch_stack_and_sequence_are_one_undo_and_monotone_revision",
                "a_late_file_failure_does_not_keep_earlier_items",
                "first_v1_sample_delay_reverb_copy_move_save_reopen_and_pcm_export_are_one_real_pipeline",
                "launcher_audio_and_comp_preserve_trim_fades_reverse_resampling_and_track_fx_across_quanta",
                "launcher_notes_use_the_canonical_gain_and_off_grid_endpoints",
                "cropped_audio_keeps_every_local_sample_when_moved_or_transferred_to_launcher",
                "eight_paused_launches_keep_play_available_and_apply_at_the_real_mid_block_frontier",
                "structured_engine_refusals_and_unread_replies_retain_only_their_playback_credits",
                "activation_publication_and_cache_keep_actual_adopted_generation_and_revision",
                "malformed_correlations_never_become_a_successful_application_receipt",
                "close_drains_a_real_applied_receipt_before_cancelling_pending_even_after_a_later_edit",
                "musical_pending_outlives_the_device_wall_deadline_and_uses_an_eight_second_bar_frontier",
                "unknown_and_duplicate_driver_receipts_never_complete_another_request_twice",
                "native_playback_managed_generation_close_and_unconsumed_requests",
                "callback_playback_notes_countin_live_and_raw_capture_share_one_physical_block",
                "playback_snapshot_is_heap_free_actual_bounded_state_and_never_consumes_receipts",
                "final_launcher_schedule_rejects_clock_changes_that_would_admit_zero_frame_notes",
                "launcher_context_is_editable_but_never_invents_a_timeline_position",
                "all_scene_and_slot_commands_roundtrip_and_undo_without_touching_track_processing_or_routing",
                "refused_launcher_command_preserves_redo_and_revision_and_undo_never_reuses_scene_or_slot_ids",
                "scene_names_capacity_missing_ids_and_identifier_exhaustion_are_atomic",
                "schema7_to9_preserves_groups_comp_takes_midi_effects_routing_and_exact_mixed_journal_backups",
                "schema7_backup_interruptions_and_corrupt_backup_never_replace_originals",
                "schemas1_through7_reject_launcher_fields_and_duplicate_keys_without_repair_or_loss",
                "schema9_launcher_comp_notes_stop_slots_roundtrip_journal_undo_redo_and_relocation",
                "schema9_new_objects_are_strict_and_dual_context_cannot_overwrite_a_project",
                "schema6_to9_preserves_real_comp_fades_sidechains_and_midi_and_backs_up_mixed_journal_once",
                "historical_schemas_never_gain_groups_master_or_new_fields_during_migration",
                "visual_groups_are_bit_transparent_and_move_dissolve_undo_reopen_preserve_sound_and_identity",
                "group_mute_cuts_child_main_prefader_send_and_sidechain_without_rewriting_child_controls",
                "group_bus_effects_solo_external_feeds_and_pdc_use_real_connections_and_reopen_exactly",
                "recorded_frames_keep_fifo_duplicates_silence_and_absolute_endpoint_rounding",
                "recorded_notes_reuse_exact_instrument_preserve_content_and_one_undo",
                "midi_recovery_stops_at_every_truncated_byte_without_modifying_originals",
                "midi_durable_progress_publishes_only_synced_records_and_stop_closes_live_held_note",
                "midi_invalid_callback_loss_can_exceed_block_capacity_without_clamping_or_overflow",
                "recording_is_a_single_fifo_observer_with_exact_consumption_clock_and_independent_monitoring",
                "midi_owner_rejects_bad_context_and_ack_and_preserves_admitted_origin_until_lifecycle_close",
                "arm_refuses_notes_held_before_this_batch_without_transport_mutation",
                "full_recording_queue_loses_no_partial_batch_and_does_not_cut_live_notes",
                "measures_and_negative_preroll_are_bounded_independently_rounded",
                "physical_clock_keeps_live_window_when_musical_position_saturates",
                "planned_countin_opens_capture_and_sequence_inside_one_block_and_punches_out_exactly",
                "planned_return_and_ack_saturation_defer_without_mutating_or_dropping_owned_endpoint",
                "planned_writer_intent_is_valid_when_first_pcm_durable_ack_is_observed",
                "planned_empty_terminal_is_typed_and_legacy_result_remains_an_error_without_wav",
                "punch_latest_nonempty_intersection_is_chosen_with_explicit_silence",
                "invalid_program_never_reaches_driver_and_arm_receipt_waits_for_matching_audio_ack",
                "punched_import_matches_existing_comp_split_select_trim_at_resampled_rates_and_reopens",
                "failed_transaction_is_atomic_and_undo_revision_is_monotone",
                "equal_power_pan_preserves_center_and_power",
                "allocator_observer_detects_both_allocations_and_deallocations",
                "return_credits_prevent_overflow_and_preserve_rejected_edit",
                "hash_is_standard_sha256_and_final_symlinks_are_refused",
                "interrupted_save_at_each_stage_keeps_a_complete_generation",
                "consecutive_splits_keep_the_exact_resampling_phase",
                "null_port_silences_other_port_and_stops_client",
                "every_record_cut_recovers_exact_valid_prefix_and_later_append_preserves_damaged_bytes",
                "admission_includes_running_and_unconsumed_results_without_gui_wait",
                "superseded_preparation_preserves_every_journal_request",
                "real_import_prepare_save_reopen_and_frozen_export_use_disk_and_engine",
                "one_import_is_one_undo_transaction_with_monotone_revisions_and_reserved_ids",
                "batch_undo_redo_save_journal_recovery_and_torn_tail_keep_notes_ids_and_original_media",
                "wrapper_rejects_meta_extra_bytes_missing_or_nonfinal_eot_and_long_vlq",
                "event_and_byte_quotas_are_exact_before_collection",
                "independent_reader_confirms_silence_chords_channels_and_off_before_on",
                "round_reports_each_absolute_endpoint_and_eot_without_mutating_source",
                "real_midi_file_jobs_preserve_sources_reject_losses_and_export_frozen_notes",
                "cancellation_removes_only_owned_temporary_and_preserves_source",
                "canonical_notes_render_at_exact_frames_independent_of_quantum",
                "editing_a_future_note_preserves_current_instrument_phase",
                "off_grid_simultaneous_and_variable_notes_survive_canonical_view_reads",
                "mixed_legacy_and_v2_journal_hashes_original_payload_and_retains_exact_backups",
                "persisted_track_color_is_bounded_before_project_admission",
                "musical_hour_limit_uses_exact_ticks_independent_of_sample_rate",
                "note_ending_at_project_limit_keeps_its_bounded_release",
                "maximum_notes_and_pattern_metadata_with_long_ids_and_times_are_durable_without_loss",
                "hardware_verification_timeout_terminates_and_reaps_its_own_child",
                "bounded_writer_accounts_for_the_record_envelope_at_the_exact_byte_limit",
                "huge_invalid_dsp_slices_silence_only_bounded_prefixes_without_heap",
                "sampler_and_rack_share_exact_note_scheduling_gain_and_block_semantics",
                "sampler_program_and_pad_scope_change_actual_output_and_undo_exactly",
                "unmapped_rack_notes_are_silent_and_missing_media_preserves_the_reference",
                "full_rack_shares_one_immutable_bank_and_last_pad_changes_exact_program_key",
                "rapid_close_and_reactivation_clean_up_before_requests_and_invalidate_previous_cache",
                "an_applied_transport_receipt_survives_a_later_content_revision",
                "actual_dense_document_has_complete_bounded_projections_and_round_trips",
                "cached_project_and_selected_calls_do_not_allocate_or_free",
                "hardware_sequence_overflow_keeps_live_and_audio_running_with_explicit_metric",
                "chase_admission_is_32_per_hardware_block_and_rejects_before_any_note",
                "scheduled_480_chase_32_and_live_64_share_one_real_processor_without_heap",
                "reserved_note_ends_and_out_of_band_cut",
                "concurrent_cut_never_leaves_an_expired_activation_acknowledged",
                "actual_callback_reports_sequence_overflow_before_any_partial_notes",
                "actual_callback_attached_live_ingress_zero_frames_cut_and_retirement_are_heap_free",
                "explicit_discovery_bounded_status_no_native_on_gui_and_ack_before_input",
                "discovery_receipt_waits_for_native_completion_including_errors_and_queued_requests",
                "input_loss_eagain_disconnect_and_old_native_backlog_require_explicit_activation",
                "official_sdk_scalar_conversion_return_codes_payload_and_consuming_close",
                "excessive_event_density_never_publishes_a_successful_export_or_changes_notes",
                "real_streamed_wav_preserves_release_past_one_hour_and_rejects_excess_without_truncation",
                "actual_engine_dsp_failure_removes_owned_temporary_without_publishing_success",
                "activation_for_old_program_is_inhibited_before_new_plan_adoption_ack",
                "obsolete_native_cut_and_sender_failure_preserve_fresh_ack_and_cause",
                "late_cut_completion_never_erases_a_fresh_ack_or_newer_fault",
                "serial_exhaustion_inhibits_without_wrap_or_reusing_old_ack",
                "retired_input_after_blocked_read_preserves_new_route_activation_and_ack",
                "abandoned_current_input_still_cuts_and_inhibits_without_a_replacement",
                "replacement_superseded_during_native_cleanup_never_cuts_latest_activation",
                "initial_discovery_after_an_earlier_cut_uses_current_serial_and_panic_stays_immediate",
                "retired_fault_cut_after_validation_cannot_expire_new_activation",
                "validated_save_scan_never_replaces_a_changed_or_newly_created_journal",
                "save_reuses_its_validated_scan_without_repairing_a_torn_tail",
                "journal_appended_after_compaction_copy_is_preserved_before_publication",
                "save_still_validates_previous_schema_before_publishing_or_compacting",
                "real_v2_instruments_migrate_to_v9_with_exact_backup_and_no_implicit_fx",
                "track_inserts_change_real_samples_undo_save_recover_and_export_without_mutating_media",
                "isolate_sample_and_visual_order_keep_sound_then_solo_and_independent_fx_apply",
                "empty_pattern_keeps_its_full_arrangement_span_in_compilation_and_real_wav",
                "track_sum_precedes_nonlinear_inserts_and_gain_pan_mute_follow_chain",
                "fx_publications_reject_stale_plans_and_saturated_retirement_never_frees_in_rt",
                "compatible_fx_live_edits_preserve_all_three_real_instrument_voice_phases",
                "bypass_crossfade_is_exactly_64_samples_and_preserves_fed_delay_state",
                "routing_commands_are_single_undo_edits_with_monotone_revisions_and_exact_redo",
                "shared_strip_joins_main_outputs_in_one_edit_and_preserves_sends",
                "all_128_tracks_launch_stop_and_resume_without_allocations",
                "callback_routes_all_128_scene_members_and_emits_one_ordered_receipt",
                "solo_bus_opens_only_its_inputs_and_downstream_paths_without_source_dry_outputs",
                "pdc_aligns_zero_and_137_samples_at_master_with_all_block_sizes_and_no_heap",
                "pdc_send_return_aligns_dry_and_wet_and_preserves_latency_in_bypass",
                "routing_publication_preserves_pdc_and_dry_state_across_gain_gate_order_edits",
                "maximal_routing_dag_64_tracks_256_connections_renders_without_allocations_or_frees",
                "bus_sums_before_nonlinear_inserts_and_real_disk_export_preserves_routing_and_media",
                "sends_pre_post_mute_bus_solo_and_undo_control_actual_samples",
                "compressor_lookahead_delays_both_mix_paths_sample_exactly",
                "memory_receipts_match_actual_requested_rust_allocations",
                "real_mix_fx_detector_undo_durable_roundtrip_and_portable_render_preserve_original_wavs",
                "sidechain_solo_uses_detector_without_summing_it_into_the_mix",
                "sidechain_137_sample_source_and_insert_prefix_align_with_signal_at_every_block_size_no_heap",
                "real_compressor_external_ducking_lookahead_bypass_and_muted_detector_use_same_sample_time_no_heap",
                "real_v4_routing_migrates_to_v9_with_exact_backup_and_identical_audio_connections",
                "v4_cannot_smuggle_sidechains_or_new_effects_and_v5_requires_explicit_detector_collection",
                "real_v3_inserts_migrate_to_v9_and_mixed_journal_preserves_exact_originals",
                "legacy_versions_cannot_introduce_new_bus_capability",
                "sound_path_separates_closed_main_active_send_and_downstream_mute",
                "recording_fault_injection_each_sync_stage_never_overstates_durable_progress",
                "recovery_every_journal_cut_preserves_complete_prefix_and_original_bytes",
                "recording_pool_saturation_finalizes_exact_prefix_and_reason",
                "recorded_media_publication_undo_and_save_keep_original_take",
                "recorded_publication_memory_is_bounded_for_eight_mib_take",
                "stereo_peaks_keep_both_channels_and_reject_changed_receipt_and_nan",
                "real_native_duplex_capture_monitoring_alias_wrap_faults_and_unconsumed_close",
                "schema5_to9_retains_exact_manifest_journal_and_sidechain_dependencies",
                "schema6_requires_take_fields_and_legacy5_cannot_smuggle_new_content",
                "conversion_preserves_global_resampling_phase_for_full_and_137_frame_trimmed_audio",
                "partition_and_crossfades_between_distinct_identical_lanes_are_bit_transparent",
                "alternate_offset_destination_mapping_and_explicit_silence_are_audible",
                "budget_rejects_before_any_large_audio_allocation_or_missing_file_access",
                "durable_roundtrip_and_common_export_preserve_original_media_bytes",
                "pool_exhaustion_retains_valid_prefix_and_records_missing_range",
                "monitoring_enters_the_shared_raw_sum_before_real_drive_and_fader",
                "recorded_first_and_last_partial_passes_keep_raw_mapping_and_choose_latest_complete",
                "recorded_loop_is_one_serializable_undo_transaction_with_monotone_ids_and_revision",
                "virtual_ten_minute_comp_is_refused_before_any_media_or_processor_access",
                "group_commit_33_blocks_uses_three_pcm_and_journal_syncs_with_partial_terminal_batch",
                "group_commit_maximum_pcm_batch_is_512_kib_without_retaining_audio_blocks",
                "group_commit_recycles_pool_before_sync_and_never_acknowledges_unflushed_journal",
                "group_commit_deadline_checked_inside_continuously_fed_drain",
                "group_commit_sparse_queue_waits_for_deadline_instead_of_flushing_on_empty",
                "group_commit_stop_request_flushes_before_terminal_and_before_deadline",
                "group_commit_faults_in_first_and_second_batches_preserve_exact_ack_and_recoverable_prefix",
                "recording_status_uses_take_rate_and_consistent_progress_order",
                "recording_loop_live_writer_all_layouts_preserves_partial_full_takes_and_raw_audio",
                "recording_loop_writer_faults_at_every_sync_stage_preserve_durable_take_prefix",
                "recovery_loop_every_variable_journal_cut_uses_only_complete_durable_blocks",
                "recovery_v1_actual_demo_remains_linear_and_original_fixture_is_unchanged",
                "pulse_lookup_matches_integer_oracle_across_fractional_tempo_rates_and_negative_times",
                "one_frame_loop_retriggers_every_sample_without_event_budget_or_heap",
                "meter_command_is_one_undo_transaction_with_monotone_revisions_and_stable_ids",
                "meter_undo_redo_and_torn_journal_tail_recover_last_acknowledged_measure_exactly",
                "listening_clock_is_block_invariant_and_heap_free_on_short_loops_and_seek",
                "listening_clock_adopts_project_meter_without_heap_drop_and_retains_runtime_level",
                "actual_duplex_callback_clock_never_changes_raw_loop_capture_or_its_spans",
                "actual_metronome_ack_keeps_pause_and_rejects_stale_enable_but_accepts_safety_disable",
                "meter_save_reopen_and_undo_change_clock_metadata_but_not_exported_audio",
                "sixty_four_targets_share_one_exact_boundary_and_preserve_request_order_across_quanta",
                "last_member_admission_failure_and_overlap_never_reserve_earlier_targets",
                "last_instrument_density_failure_rolls_back_audio_and_earlier_notes_with_live_fx_and_other_request_preserved",
                "batch_pdc_137_and_delay_reverb_remain_sample_identical_to_arrangement",
                "targeted_cancel_preserves_real_delay_reverb_and_instrument_history_sample_for_sample",
                "callback_scene_cancel_after_transport_read_preserves_newer_admitted_and_applied_requests",
                "callback_scene_cancel_accepts_preparing_revision_without_changing_capture_or_source",
                "every_member_and_scope_of_a_real_batch_receipt_are_validated_before_owner_success",
                "eight_paused_batches_keep_cancel_and_play_available_and_apply_only_at_the_real_boundary",
                "quiescent_close_preserves_applied_batch_before_stopping_pending_after_a_later_edit",
                "nonquiescent_close_retains_engine_and_owner_lease_and_reports_unknown_batch_application",
                "edge_resizes_restore_original_frames_forward_and_reversed",
                "edge_resize_scales_fades_and_restores_only_up_to_timeline_zero",
                "range_edits_use_one_transaction_and_leave_unselected_tracks_alone",
                "crossing_two_tracks_preserves_outer_fades_and_copy_target_is_atomic",
                "automatic_transition_sequences_two_overlaid_sources_and_rolls_back_both_fades",
                "verified_windows_match_the_full_resampler_for_all_wav_types_and_seeks",
                "verified_windows_reject_changed_files_cancelled_reads_and_bad_bounds",
                "float_verification_checks_even_the_last_sample_outside_a_trim",
                "many_cuts_share_one_source_without_losing_phase_or_reusing_it_across_plans",
                "selected_waveform_preserves_transients_with_bounded_resolution_and_no_summary_growth",
                "new_project_reopens_with_fresh_identity_and_accepts_subsequent_saves",
                "new_project_rejects_traversal_links_and_existing_entries_without_altering_them",
                "multi_eq_all_seven_bands_add_in_db_and_bypass_independently",
                "eq_preview_every_slot_matches_the_edited_chain_and_cancel_restores_exact_pcm",
                "multiband_eq_survives_undo_reopen_and_matches_master_input_sample_for_sample",
                "spectrum_tap_is_scoped_and_recovers_after_overflow",
                "eq_input_uses_log_bands_and_peak_dbfs_across_engine_rates",
                "compressor_meters_follow_the_real_sidechain_before_makeup_and_parallel_mix",
            ] {
                if !discovered.contains(required) {
                    return Err(format!("Suite obligatoire absente : {required}"));
                }
            }
            println!(
                "Découverte explicite : {} cas de test",
                discovered
                    .lines()
                    .filter(|line| line.ends_with(": test"))
                    .count()
            );
            println!(
                "Essais séparés de capacité pour dense_save_phase_diagnostic_on_a_private_copy et les recouvrements stéréo de huit et dix minutes. Les régressions de sauvegarde restent obligatoires."
            );
            checked(cargo().args(["fmt", "--all", "--", "--check"]))?;
            checked(cargo().args([
                "clippy",
                "--locked",
                "--workspace",
                "--exclude",
                "studio-desktop",
                "--features",
                "studio-platform-linux/midi-input",
                "--all-targets",
                "--",
                "-D",
                "warnings",
            ]))?;
            checked(cargo().args([
                "test",
                "--locked",
                "--workspace",
                "--exclude",
                "studio-desktop",
                "--features",
                "studio-platform-linux/midi-input",
            ]))?;
            build(&["studio-render"], false)?;
            let demo = unique("studio-core-demo");
            checked(
                Command::new(target(false).join("studio-render"))
                    .args(["demo"])
                    .arg(&demo),
            )?;
            checked(
                Command::new(target(false).join("studio-render"))
                    .args(["inspect"])
                    .arg(&demo),
            )?;
            let music = unique("studio-core-music");
            checked(
                Command::new(target(false).join("studio-render"))
                    .arg("compose-demo")
                    .arg(&music),
            )?;
            checked(
                Command::new(target(false).join("studio-render"))
                    .arg("inspect")
                    .arg(&music),
            )?;
            println!("Projet instrumental et WAV : {}", music.display());
            let samples = unique("studio-core-samples");
            checked(
                Command::new(target(false).join("studio-render"))
                    .arg("samples-demo")
                    .arg(&samples),
            )?;
            checked(
                Command::new(target(false).join("studio-render"))
                    .arg("inspect")
                    .arg(&samples),
            )?;
            println!("Projet sampler/batterie et WAV : {}", samples.display());
            let midi = unique("studio-core-midi");
            checked(
                Command::new(target(false).join("studio-render"))
                    .arg("midi-demo")
                    .arg(&midi),
            )?;
            checked(
                Command::new(target(false).join("studio-render"))
                    .arg("inspect")
                    .arg(&midi),
            )?;
            println!("Projet MIDI original, SMF0/1 et WAV : {}", midi.display());
            let effects = unique("studio-core-effects");
            checked(
                Command::new(target(false).join("studio-render"))
                    .arg("effects-demo")
                    .arg(&effects),
            )?;
            println!("Projet effets et comparaisons WAV : {}", effects.display());
            let routing = unique("studio-core-routing");
            checked(
                Command::new(target(false).join("studio-render"))
                    .arg("routing-demo")
                    .arg(&routing),
            )?;
            println!(
                "Projet bus/sends et comparaisons WAV : {}",
                routing.display()
            );
            let mixing = unique("studio-core-mixing");
            checked(
                Command::new(target(false).join("studio-render"))
                    .arg("mixing-demo")
                    .arg(&mixing),
            )?;
            println!(
                "Projet EQ/sidechain/réverbération et comparaisons WAV : {}",
                mixing.display()
            );
            let capture = unique("studio-core-capture");
            checked_deadline(
                Command::new(target(false).join("studio-render"))
                    .arg("capture-demo")
                    .arg(&capture),
                std::time::Duration::from_secs(60),
            )?;
            println!(
                "Prise fixture originale, writer/spool durable, undo/réouverture/export : {}",
                capture.display()
            );
            let takes = unique("studio-core-takes");
            checked(
                Command::new(target(false).join("studio-render"))
                    .arg("takes-demo")
                    .arg(&takes),
            )?;
            if !takes.join("comp-mix.wav").is_file() {
                return Err("Démo comp et export obligatoires absents".into());
            }
            println!(
                "Prises/comp : rendu commun et conversion phase transparente, {}",
                takes.display()
            );
            let launcher = unique("studio-core-launcher");
            checked(
                Command::new(target(false).join("studio-render"))
                    .arg("launcher-demo")
                    .arg(&launcher),
            )?;
            for file in [
                "launcher-arrangement.wav",
                "launcher-preview.wav",
                "launcher-evidence.json",
            ] {
                if !launcher.join(file).is_file() {
                    return Err(format!("Preuve lanceur obligatoire absente : {file}"));
                }
            }
            println!(
                "PASS lanceur : source unique, ACK exacts, Delay/Reverb conservés et réouverture/quantum identiques : {}",
                launcher.display()
            );
            let groups = unique("studio-core-groups");
            let scenes = unique("studio-core-scenes");
            checked(
                Command::new(target(false).join("studio-render"))
                    .arg("scenes-demo")
                    .arg(&scenes),
            )?;
            for file in [
                "scenes-arrangement.wav",
                "scenes-preview.wav",
                "scenes-evidence.json",
            ] {
                if !scenes.join(file).is_file() {
                    return Err(format!("Preuve scènes obligatoire absente : {file}"));
                }
            }
            println!(
                "PASS scènes atomiques Audio/Notes/Stop/vide, cancel/stop/resume, PCM indépendant du quantum et réouverture : {}",
                scenes.display()
            );
            checked(
                Command::new(target(false).join("studio-render"))
                    .arg("groups-demo")
                    .arg(&groups),
            )?;
            for file in [
                "group-mix.wav",
                "group-preserve.wav",
                "group-dissolved.wav",
                "group-reopened.wav",
                "group-evidence.json",
            ] {
                if !groups.join(file).is_file() {
                    return Err(format!("Preuve groupes obligatoire absente : {file}"));
                }
            }
            println!(
                "Groupes, routage/inserts/undo/dissolution/réouverture/rendu réel : {}",
                groups.display()
            );
            let midi_performance = unique("studio-core-midi-recording");
            checked(
                Command::new(target(false).join("studio-render"))
                    .arg("midi-recording-demo")
                    .arg(&midi_performance),
            )?;
            if !midi_performance.join("midi-performance.wav").is_file()
                || !midi_performance.join("audio-evidence.json").is_file()
                || !midi_performance
                    .join("recordings/performance-originale/midi.journal")
                    .is_file()
            {
                return Err("Démo MIDI live/journal/rendu obligatoire absente".into());
            }
            let punch = unique("studio-core-punch");
            checked(
                Command::new(target(false).join("studio-render"))
                    .arg("punch-demo")
                    .arg(&punch),
            )?;
            if !punch.join("punch-mix.wav").is_file() {
                return Err("Démo décompte/punch et rendu commun obligatoires absents".into());
            }
            println!(
                "Décompte/punch durable, comp sur brut complet et rendu commun : {}",
                punch.display()
            );
            let loop_capture = unique("studio-core-loop-capture");
            checked(
                Command::new(target(false).join("studio-render"))
                    .arg("loop-capture-demo")
                    .arg(&loop_capture),
            )?;
            if !loop_capture.join("loop-mix.wav").is_file() {
                return Err("Démo capture bouclée et rendu commun obligatoires absents".into());
            }
            println!(
                "Capture bouclée durable et comp : {}",
                loop_capture.display()
            );
            let automation = unique("studio-core-automation");
            checked(
                Command::new(target(false).join("studio-render"))
                    .arg("automation-demo")
                    .arg(&automation),
            )?;
            if !automation.join("automation.wav").is_file() {
                return Err("Démo Read/Delay/Reverb et WAV24 obligatoire absent".into());
            }
            println!(
                "PASS automation Read, Delay/Reverb et WAV24 : {}",
                automation.display()
            );
            println!(
                "PASS CORE_HEADLESS ; démonstration et WAV : {}",
                demo.display()
            );
            Ok(())
        }
        "desktop" | "desktop-offscreen" => {
            let mut test = cargo();
            test.args(["test", "--locked", "-p", "studio-desktop"]);
            if release {
                test.arg("--release");
            }
            let listing = test
                .args(["--", "--list"])
                .output()
                .map_err(|e| e.to_string())?;
            if !listing.status.success() {
                return Err(format!(
                    "Découverte des tests Session échouée : {}",
                    String::from_utf8_lossy(&listing.stderr)
                ));
            }
            let discovered = String::from_utf8_lossy(&listing.stdout);
            for required in [
                "linked_note_commands_use_the_captured_instance_and_detach_without_changing_music",
                "draft_scope_point_identity_unknown_fields_and_invalid_data_never_retarget",
                "failed_open_publishes_fresh_scope_and_retains_original_document_and_edits",
                "draft_captured_while_opening_cannot_target_adopted_document_with_same_revision",
                "scoped_rename_targets_captured_clip_and_stale_actions_never_retarget",
                "removal_clears_only_missing_selection_keeps_track_and_undo_restores_identity",
                "isolating_an_unselected_launcher_clip_keeps_context_and_selects_that_exact_instance",
                "strict_local_urls_preserve_names_and_refuse_remote_or_malformed_inputs",
                "stale_or_invalid_admission_cannot_queue_or_edit",
                "completion_uses_captured_track_and_allows_unrelated_later_edit",
                "removed_target_refuses_completion_without_retargeting",
                "explicit_session_route_reaches_real_synth_while_paused_and_stays_out_of_offline_render",
                "blocked_midi_owner_leaves_edits_and_panic_responsive_without_gui_join",
                "selection_and_runtime_cut_do_not_edit_or_arm_the_project",
                "numeric_ports_are_exact_and_invalid_destination_never_starts_native_input",
                "track_selection_scope_and_admission_preserve_project_and_midi_while_fx_are_undoable",
                "launcher_clip_selection_reconciles_its_track_without_editing_or_arming",
                "empty_instrument_accepts_pattern_on_same_track_without_implicit_midi_arm",
                "capture_projection_keeps_frozen_rate_target_and_publication_separate_from_selection",
                "capture_projection_before_first_take_has_no_invented_clock_or_destination",
                "finished_take_uses_frozen_track_and_time_and_undo_keeps_media",
                "loop_receipt_publishes_four_raw_passes_and_latest_complete_comp_in_one_undo",
                "loop_publisher_rechecks_tempo_and_keeps_the_published_media_after_stale_result",
                "large_virtual_loop_refuses_publication_before_mutating_the_document_or_undo",
                "replaced_capture_wav_with_another_rate_is_rejected_after_real_deferred_copy",
                "close_waits_for_actual_writer_and_publication_without_joining_gui",
                "partial_take_retains_terminal_and_exact_missing_range_after_media_publication",
                "late_monitor_reply_cannot_restore_closed_or_stale_route_and_removed_target_is_reconciled",
                "take_import_retains_clip_set_and_generation_while_selection_changes",
                "changed_take_target_and_old_generation_never_apply_an_import_receipt",
                "stale_comp_forms_invalid_frames_and_wrong_region_are_atomic",
                "group_targets_keep_full_width_ids_and_require_explicit_string_scope",
                "group_commands_reject_stale_session_or_implicit_members_without_document_mutation",
                "shared_mixer_requires_current_revision_and_rejects_stale_members",
                "group_controller_operations_preserve_selection_routing_and_one_step_history",
                "midi_recorded_note_conversion_rounds_absolute_endpoints_once_and_keeps_initial_silence",
                "midi_stale_context_and_missing_source_do_not_mutate_project_or_history",
                "mix_ack_is_scoped_to_the_current_token_and_escape_ramps_back_without_an_edit",
                "coalesced_commit_is_one_undo_and_stays_audible_through_the_same_engine_pair",
                "unrelated_edits_keep_outgoing_preview_until_an_undo_changes_the_target",
                "hot_tiles_never_hide_deleted_replaced_symlinked_or_modified_media",
                "odd_cuts_recompute_only_clip_edges_and_keep_the_same_grid_under_pan_and_reverse",
                "polling_static_launcher_only_publishes_changes",
                "newer_stop_ack_cannot_be_undone_by_an_older_audio_or_midi_recording_arm",
                "empty_scene_is_noop_without_device_and_never_changes_document_or_history",
                "scene_context_and_absent_audio_refusals_do_not_change_notes_sources_or_revision",
                "pending_cancel_projection_remains_available_during_revision_preparation_or_removed_target",
                "selection_loop_seeks_once_after_receipt_at_absolute_clip_offset",
                "space_after_seek_waits_for_the_cursor_and_respects_stop",
                "confirmed_open_keeps_dirty_project_history_and_lock_until_success",
                "relative_project_paths_can_be_bookmarked_only_after_a_durable_receipt",
                "effect_chain_requires_current_scope_and_admission_then_preserves_clip_selection",
                "reverb_return_requires_a_current_target_and_keeps_source_selection",
                "new_project_obeys_open_barriers_and_failed_creation_retains_state",
                "new_project_adopts_only_an_exclusive_durable_initial_receipt",
                "new_project_refuses_invalid_or_stale_requests_before_admission",
            ] {
                if !discovered.contains(required) {
                    return Err(format!("Suite Session obligatoire absente : {required}"));
                }
            }
            let mut tests = cargo();
            tests.args(["test", "--locked", "-p", "studio-desktop"]);
            if release {
                tests.arg("--release");
            }
            checked(&mut tests)?;
            build(&["studio-desktop", "studio-render"], release)?;
            let demo = unique("studio-qt-demo");
            checked(
                Command::new(target(release).join("studio-render"))
                    .arg("demo")
                    .arg(&demo),
            )?;
            let capture = demo.join("window.png");
            let mut c = Command::new(target(release).join("studio-desktop"));
            c.arg(&demo)
                .arg("--smoke")
                .env("STUDIO_SCREENSHOT", &capture)
                .env("STUDIO_NO_AUDIO", "1");
            if profile == "desktop-offscreen" {
                c.env("QT_QPA_PLATFORM", "offscreen")
                    .env("QT_QUICK_BACKEND", "software")
                    .env_remove("STUDIO_REQUIRE_NATIVE_DISPLAY");
            } else if std::env::var_os("DISPLAY").is_none()
                && std::env::var_os("WAYLAND_DISPLAY").is_none()
            {
                return Err("NOT_RUN_ENVIRONMENT DESKTOP_UBUNTU : session absente".into());
            } else {
                c.env("STUDIO_REQUIRE_NATIVE_DISPLAY", "1");
            }
            if let Err(e) = checked(&mut c) {
                return Err(format!("DESKTOP_UBUNTU non validé : {e}"));
            }
            let reference = unique("studio-qt-reference");
            checked(
                Command::new(target(release).join("studio-render"))
                    .arg("reference-demo")
                    .arg(&reference),
            )?;
            let mut reference_gui = Command::new(target(release).join("studio-desktop"));
            reference_gui
                .arg(&reference)
                .arg("--smoke")
                .env("STUDIO_REFERENCE_UI", "1")
                .env("STUDIO_NO_AUDIO", "1")
                .env("STUDIO_SCREENSHOT", reference.join("window.png"));
            if profile == "desktop-offscreen" {
                reference_gui
                    .env("QT_QPA_PLATFORM", "offscreen")
                    .env("QT_QUICK_BACKEND", "software")
                    .env_remove("STUDIO_REQUIRE_NATIVE_DISPLAY");
            } else {
                reference_gui.env("STUDIO_REQUIRE_NATIVE_DISPLAY", "1");
            }
            checked_deadline(&mut reference_gui, std::time::Duration::from_secs(60))?;
            for view in [
                "about",
                "chains",
                "reverb",
                "fx-reverb",
                "fx-delay",
                "fx-compact",
                "fx-compressor",
                "eq",
                "compressor-graph",
            ] {
                if !reference.join(format!("window.png.{view}.png")).is_file() {
                    return Err(format!("Capture de l’interface manquante pour {view}"));
                }
            }
            for size in ["1280x720", "1755x900", "1920x1080"] {
                if !reference.join(format!("window.png.{size}.png")).is_file() {
                    return Err(format!("Capture référence obligatoire absente : {size}"));
                }
            }
            println!(
                "PASS référence canonique5pistes/5clips, contrôles réels, fader/clavier/Échap/undo, fenêtres1280/1755/1920 : {}",
                reference.display()
            );
            let mastering = unique("studio-qt-mastering");
            checked(
                Command::new(target(release).join("studio-render"))
                    .arg("reference-demo")
                    .arg(&mastering),
            )?;
            let mut master_gui = Command::new(target(release).join("studio-desktop"));
            master_gui
                .arg(&mastering)
                .arg("--smoke")
                .env("STUDIO_MASTERING_UI", "1")
                .env("STUDIO_NO_AUDIO", "1")
                .env_remove("STUDIO_TEST_PRIVATE_PREVIEW")
                .env("STUDIO_SCREENSHOT", mastering.join("window.png"));
            if profile == "desktop-offscreen" {
                master_gui
                    .env("QT_QPA_PLATFORM", "offscreen")
                    .env("QT_QUICK_BACKEND", "software")
                    .env_remove("STUDIO_REQUIRE_NATIVE_DISPLAY");
            } else {
                master_gui.env("STUDIO_REQUIRE_NATIVE_DISPLAY", "1");
            }
            checked_deadline(&mut master_gui, std::time::Duration::from_secs(90))?;
            let clips = unique("studio-qt-clip-editing");
            let mut clip_gui = Command::new(target(release).join("studio-desktop"));
            clip_gui
                .arg(&clips)
                .arg("--smoke")
                .env("STUDIO_CLIP_EDITING_UI", "1")
                .env("STUDIO_IMPORT_FIXTURE", root().join("tests/fixtures/audio"))
                .env("STUDIO_NO_AUDIO", "1")
                .env("STUDIO_SCREENSHOT", clips.join("window.png"));
            if profile == "desktop-offscreen" {
                clip_gui
                    .env("QT_QPA_PLATFORM", "offscreen")
                    .env("QT_QUICK_BACKEND", "software")
                    .env_remove("STUDIO_REQUIRE_NATIVE_DISPLAY");
            } else {
                clip_gui.env("STUDIO_REQUIRE_NATIVE_DISPLAY", "1");
            }
            checked_deadline(&mut clip_gui, std::time::Duration::from_secs(90))?;
            for file in [
                "window.png",
                "window.png.clips.json",
                "window.png.before.wav",
                "window.png.renamed.wav",
                "window.png.reopened.wav",
            ] {
                if !clips.join(file).is_file() {
                    return Err(format!("Preuve édition clips obligatoire absente : {file}"));
                }
            }
            println!(
                "PASS noms locaux, menu, clavier, suppression/undo, sauvegarde et audio identique : {}",
                clips.display()
            );
            let arrangement = unique("studio-qt-arrangement");
            let mut edit_gui = Command::new(target(release).join("studio-desktop"));
            edit_gui
                .arg(&arrangement)
                .arg("--smoke")
                .env("STUDIO_ARRANGEMENT_UI", "1")
                .env("STUDIO_NO_AUDIO", "1")
                .env("STUDIO_SCREENSHOT", arrangement.join("window.png"));
            if profile == "desktop-offscreen" {
                edit_gui
                    .env("QT_QPA_PLATFORM", "offscreen")
                    .env("QT_QUICK_BACKEND", "software")
                    .env_remove("STUDIO_REQUIRE_NATIVE_DISPLAY");
            } else {
                edit_gui.env("STUDIO_REQUIRE_NATIVE_DISPLAY", "1");
            }
            checked_deadline(&mut edit_gui, std::time::Duration::from_secs(90))?;
            for file in [
                "window.png",
                "window.png.crossfade.png",
                "window.png.group.png",
                "window.png.sample.png",
                "window.png.quickfx.png",
                "window.png.cuts.png",
                "window.png.stereo.png",
                "window.png.sync.png",
                "window.png.sync.wav",
                "window.png.sequence.png",
                "window.png.console.png",
                "window.png.wide.png",
                "window.png.track-menu.png",
                "window.png.new-project.png",
                "window.png.mix.wav",
            ] {
                if !arrangement.join(file).is_file() {
                    return Err(format!("Preuve de montage absente : {file}"));
                }
            }
            println!(
                "PASS montage multipiste, fondus et console : {}",
                arrangement.display()
            );
            let production = unique("studio-qt-production");
            let mut production_gui = Command::new(target(release).join("studio-desktop"));
            production_gui
                .arg(&production)
                .arg("--smoke")
                .env("STUDIO_PRODUCTION_UI", "1")
                .env("STUDIO_IMPORT_FIXTURE", root().join("tests/fixtures/audio"))
                .env("STUDIO_NO_AUDIO", "1")
                .env("STUDIO_SCREENSHOT", production.join("window.png"));
            if profile == "desktop-offscreen" {
                production_gui
                    .env("QT_QPA_PLATFORM", "offscreen")
                    .env("QT_QUICK_BACKEND", "software")
                    .env_remove("STUDIO_REQUIRE_NATIVE_DISPLAY");
            } else {
                production_gui.env("STUDIO_REQUIRE_NATIVE_DISPLAY", "1");
            }
            checked_deadline(&mut production_gui, std::time::Duration::from_secs(60))?;
            for file in [
                "window.png",
                "window.png.automation.png",
                "window.png.freeze.png",
                "window.png.stale.png",
                "window.png.wav-options.png",
                "window.png.ceiling.wav",
                "window.png.mix24.wav",
                "window.png.mix-float.wav",
                "window.png.window-float.wav",
                "window.png.portable.wav",
                "window.png.stems/stems.json",
                "window.png.production.json",
            ] {
                if !production.join(file).is_file() {
                    return Err(format!("Preuve production obligatoire absente : {file}"));
                }
            }
            println!(
                "PASS production Qt : MP3/Delay/Reverb, Read/undo/scopes, WAV24/float32/fenêtre et copie autonome : {}",
                production.display()
            );
            let links = unique("studio-qt-note-links");
            checked(
                Command::new(target(release).join("studio-render"))
                    .arg("reference-demo")
                    .arg(&links),
            )?;
            let mut links_gui = Command::new(target(release).join("studio-desktop"));
            links_gui
                .arg(&links)
                .arg("--smoke")
                .env("STUDIO_NOTE_LINKS_UI", "1")
                .env("STUDIO_NO_AUDIO", "1")
                .env("STUDIO_SCREENSHOT", links.join("window.png"));
            if profile == "desktop-offscreen" {
                links_gui
                    .env("QT_QPA_PLATFORM", "offscreen")
                    .env("QT_QUICK_BACKEND", "software")
                    .env_remove("STUDIO_REQUIRE_NATIVE_DISPLAY");
            } else {
                links_gui.env("STUDIO_REQUIRE_NATIVE_DISPLAY", "1");
            }
            checked_deadline(&mut links_gui, std::time::Duration::from_secs(60))?;
            for file in [
                "window.png",
                "window.png.linked.png",
                "window.png.controllers.png",
                "window.png.linked.wav",
                "window.png.detached.wav",
                "window.png.edited.wav",
                "window.png.reopened.wav",
                "window.png.note-links.json",
            ] {
                if !links.join(file).is_file() {
                    return Err(format!("Preuve notes liées obligatoire absente : {file}"));
                }
            }
            println!(
                "PASS notes liées Qt : menus, piano, portée, détachement au son identique, undo et réouverture : {}",
                links.display()
            );
            let imported = unique("studio-qt-mp3-import");
            let mut import_gui = Command::new(target(release).join("studio-desktop"));
            import_gui
                .arg(&imported)
                .arg("--smoke")
                .env("STUDIO_AUDIO_IMPORT_UI", "1")
                .env(
                    "STUDIO_IMPORT_FIXTURE",
                    std::env::current_dir()
                        .map_err(|e| e.to_string())?
                        .join("tests/fixtures/audio"),
                )
                .env("STUDIO_NO_AUDIO", "1")
                .env("STUDIO_SCREENSHOT", imported.join("window.png"));
            if profile == "desktop-offscreen" {
                import_gui
                    .env("QT_QPA_PLATFORM", "offscreen")
                    .env("QT_QUICK_BACKEND", "software")
                    .env_remove("STUDIO_REQUIRE_NATIVE_DISPLAY");
            } else {
                import_gui.env("STUDIO_REQUIRE_NATIVE_DISPLAY", "1");
            }
            checked_deadline(&mut import_gui, std::time::Duration::from_secs(90))?;
            for file in [
                "window.png",
                "window.png.import.json",
                "window.png.effects.wav",
                "window.png.reopened.wav",
            ] {
                if !imported.join(file).is_file() {
                    return Err(format!("Preuve import audio obligatoire absente : {file}"));
                }
            }
            println!(
                "PASS MP3 et dépôt natif de fichiers : {}",
                imported.display()
            );
            let first = unique("studio-qt-first-v1");
            let mut first_gui = Command::new(target(release).join("studio-desktop"));
            first_gui
                .arg(&first)
                .arg("--smoke")
                .env("STUDIO_SAMPLE_FX_UI", "1")
                .env("STUDIO_NO_AUDIO", "1")
                .env("STUDIO_SCREENSHOT", first.join("window.png"));
            if profile == "desktop-offscreen" {
                first_gui
                    .env("QT_QPA_PLATFORM", "offscreen")
                    .env("QT_QUICK_BACKEND", "software")
                    .env_remove("STUDIO_REQUIRE_NATIVE_DISPLAY");
            } else {
                first_gui.env("STUDIO_REQUIRE_NATIVE_DISPLAY", "1");
            }
            checked_deadline(&mut first_gui, std::time::Duration::from_secs(60))?;
            for file in [
                "window.png",
                "window.png.effects.wav",
                "window.png.reopened.wav",
                "window.png.audio.json",
            ] {
                if !first.join(file).is_file() {
                    return Err(format!(
                        "Premier parcours V1 : preuve obligatoire absente {file}"
                    ));
                }
            }
            println!(
                "PASS premier parcours V1 import WAV/Delay/Reverb/copie/déplacement/isolation/save/reopen/export : {}",
                first.display()
            );
            let fx = unique("studio-qt-effects");
            checked(
                Command::new(target(release).join("studio-render"))
                    .arg("demo")
                    .arg(&fx),
            )?;
            let mut fx_gui = Command::new(target(release).join("studio-desktop"));
            fx_gui
                .arg(&fx)
                .arg("--smoke")
                .env("STUDIO_TRACK_FX_UI", "1")
                .env("STUDIO_NO_AUDIO", "1")
                .env("STUDIO_SCREENSHOT", fx.join("window.png"));
            if profile == "desktop-offscreen" {
                fx_gui
                    .env("QT_QPA_PLATFORM", "offscreen")
                    .env("QT_QUICK_BACKEND", "software")
                    .env_remove("STUDIO_REQUIRE_NATIVE_DISPLAY");
            } else {
                fx_gui.env("STUDIO_REQUIRE_NATIVE_DISPLAY", "1");
            }
            checked_deadline(&mut fx_gui, std::time::Duration::from_secs(60))?;
            if !fx.join("window.png.effects.wav").is_file() {
                return Err("Export obligatoire des gestes piste/effets absent".into());
            }
            let launcher = unique("studio-qt-launcher");
            checked(
                Command::new(target(release).join("studio-render"))
                    .arg("demo")
                    .arg(&launcher),
            )?;
            let mut launcher_gui = Command::new(target(release).join("studio-desktop"));
            launcher_gui
                .arg(&launcher)
                .arg("--smoke")
                .env("STUDIO_LAUNCHER_UI", "1")
                .env("STUDIO_NO_AUDIO", "1")
                .env("STUDIO_SCREENSHOT", launcher.join("window.png"));
            if profile == "desktop-offscreen" {
                launcher_gui
                    .env("QT_QPA_PLATFORM", "offscreen")
                    .env("QT_QUICK_BACKEND", "software")
                    .env_remove("STUDIO_REQUIRE_NATIVE_DISPLAY");
            } else {
                launcher_gui.env("STUDIO_REQUIRE_NATIVE_DISPLAY", "1");
            }
            checked_deadline(&mut launcher_gui, std::time::Duration::from_secs(60))?;
            for file in [
                "window.png",
                "window.png.json",
                "window.png.arrangement.wav",
                "window.png.reopened.wav",
            ] {
                if !launcher.join(file).is_file() {
                    return Err(format!("Preuve Qt lanceur obligatoire absente : {file}"));
                }
            }
            println!(
                "PASS Qt scènes/slots/copies/undo/save/reopen/export Arrangement : {}",
                launcher.display()
            );
            let groups = unique("studio-qt-groups");
            checked(
                Command::new(target(release).join("studio-render"))
                    .arg("demo")
                    .arg(&groups),
            )?;
            let mut groups_gui = Command::new(target(release).join("studio-desktop"));
            groups_gui
                .arg(&groups)
                .arg("--smoke")
                .env("STUDIO_GROUPS_UI", "1")
                .env("STUDIO_NO_AUDIO", "1")
                .env("STUDIO_SCREENSHOT", groups.join("window.png"));
            if profile == "desktop-offscreen" {
                groups_gui
                    .env("QT_QPA_PLATFORM", "offscreen")
                    .env("QT_QUICK_BACKEND", "software")
                    .env_remove("STUDIO_REQUIRE_NATIVE_DISPLAY");
            } else {
                groups_gui.env("STUDIO_REQUIRE_NATIVE_DISPLAY", "1");
            }
            checked_deadline(&mut groups_gui, std::time::Duration::from_secs(60))?;
            if !groups.join("window.png.groups.wav").is_file() {
                return Err("Rendu Qt groupes obligatoire absent".into());
            }
            println!(
                "PASS Qt groupes : {} ; qualification native/audio distincte",
                groups.display()
            );
            let mixing = unique("studio-qt-mixing");
            checked(
                Command::new(target(release).join("studio-render"))
                    .arg("demo")
                    .arg(&mixing),
            )?;
            let capture_library = mixing.join("libjack-capture-fixture.so");
            checked(
                Command::new("cc")
                    .args([
                        "-shared", "-fPIC", "-std=c11", "-O2", "-pthread", "-Wall", "-Wextra",
                        "-Werror",
                    ])
                    .arg(root().join("apps/desktop/native/jack_capture_fixture.c"))
                    .arg("-o")
                    .arg(&capture_library),
            )?;
            let mut mix_gui = Command::new(target(release).join("studio-desktop"));
            mix_gui
                .arg(&mixing)
                .arg("--smoke")
                .env("STUDIO_MIX_FX_UI", "1")
                .env("STUDIO_TEST_GRAPH_AUDIO", "1")
                .env_remove("STUDIO_NO_AUDIO")
                .env("STUDIO_JACK_LIBRARY", &capture_library)
                .env("STUDIO_SCREENSHOT", mixing.join("window.png"));
            if profile == "desktop-offscreen" {
                mix_gui
                    .env("QT_QPA_PLATFORM", "offscreen")
                    .env("QT_QUICK_BACKEND", "software")
                    .env_remove("STUDIO_REQUIRE_NATIVE_DISPLAY");
            } else {
                mix_gui.env("STUDIO_REQUIRE_NATIVE_DISPLAY", "1");
            }
            checked_deadline(&mut mix_gui, std::time::Duration::from_secs(60))?;
            if !mixing.join("window.png.spectrum.png").is_file()
                || !mixing.join("window.png.reduction.png").is_file()
                || !mixing.join("window.png.monitor.png").is_file()
            {
                return Err("Mesures en direct manquantes pour les effets".into());
            }
            if !mixing.join("window.png.mix.wav").is_file() {
                return Err(
                    "Export obligatoire EQ/compresseur/détecteur/réverbération absent".into(),
                );
            }
            let routing = unique("studio-qt-routing");
            let capture_project = unique("studio-qt-capture");
            checked(
                Command::new(target(release).join("studio-render"))
                    .arg("demo")
                    .arg(&capture_project),
            )?;
            for no_audio in [true, false] {
                let scenes = unique(if no_audio {
                    "studio-qt-scenes-no-audio"
                } else {
                    "studio-qt-scenes-abi"
                });
                checked(
                    Command::new(target(release).join("studio-render"))
                        .arg("launcher-demo")
                        .arg(&scenes),
                )?;
                let mut scene_gui = Command::new(target(release).join("studio-desktop"));
                scene_gui
                    .arg(&scenes)
                    .arg("--smoke")
                    .env("STUDIO_SCENES_UI", "1")
                    .env("STUDIO_SCREENSHOT", scenes.join("window.png"));
                if no_audio {
                    scene_gui.env("STUDIO_NO_AUDIO", "1");
                } else {
                    scene_gui
                        .env_remove("STUDIO_NO_AUDIO")
                        .env("STUDIO_JACK_LIBRARY", &capture_library);
                }
                if profile == "desktop-offscreen" {
                    scene_gui
                        .env("QT_QPA_PLATFORM", "offscreen")
                        .env("QT_QUICK_BACKEND", "software")
                        .env_remove("STUDIO_REQUIRE_NATIVE_DISPLAY");
                } else {
                    scene_gui.env("STUDIO_REQUIRE_NATIVE_DISPLAY", "1");
                }
                checked_deadline(&mut scene_gui, std::time::Duration::from_secs(60))?;
                let files: &[&str] = if no_audio {
                    &["window.png"]
                } else {
                    &[
                        "window.png",
                        "window.png.playing.png",
                        "window.png.json",
                        "window.png.before.wav",
                        "window.png.after.wav",
                        "window.png.reopened.wav",
                    ]
                };
                for file in files {
                    if !scenes.join(file).is_file() {
                        return Err(format!("Preuve Qt scènes obligatoire absente : {file}"));
                    }
                }
                println!(
                    "PASS scènes Qt {} : {} ; qualification matérielle exclue",
                    if no_audio {
                        "sans périphérique"
                    } else {
                        "callback JACK ABI contrôlé"
                    },
                    scenes.display()
                );
            }
            let navigation = unique("studio-qt-navigation");
            checked(
                Command::new(target(release).join("studio-render"))
                    .arg("reference-demo")
                    .arg(&navigation),
            )?;
            let mut navigation_gui = Command::new(target(release).join("studio-desktop"));
            navigation_gui
                .arg(&navigation)
                .arg("--smoke")
                .env("STUDIO_NAVIGATION_UI", "1")
                .env("STUDIO_NO_AUDIO", "1")
                .env("STUDIO_SCREENSHOT", navigation.join("window.png"));
            if profile == "desktop-offscreen" {
                navigation_gui
                    .env("QT_QPA_PLATFORM", "offscreen")
                    .env("QT_QUICK_BACKEND", "software")
                    .env_remove("STUDIO_REQUIRE_NATIVE_DISPLAY");
            } else {
                navigation_gui.env("STUDIO_REQUIRE_NATIVE_DISPLAY", "1");
            }
            checked_deadline(&mut navigation_gui, std::time::Duration::from_secs(60))?;
            for name in [
                "window.png",
                "window.png.json",
                "window.png.wav",
                "window.png.1280.png",
                "window.png.1920.png",
            ] {
                if !navigation.join(name).is_file() {
                    return Err(format!("Preuve navigation obligatoire absente : {name}"));
                }
            }
            println!(
                "PASS navigation Qt et effets directs : {} ; compositor physique exclu hors native",
                navigation.display()
            );
            let mut capture_gui = Command::new(target(release).join("studio-desktop"));
            capture_gui
                .arg(&capture_project)
                .arg("--smoke")
                .env("STUDIO_CAPTURE_UI", "1")
                .env_remove("STUDIO_NO_AUDIO")
                .env("STUDIO_JACK_LIBRARY", &capture_library)
                .env("STUDIO_SCREENSHOT", capture_project.join("window.png"));
            if profile == "desktop-offscreen" {
                capture_gui
                    .env("QT_QPA_PLATFORM", "offscreen")
                    .env("QT_QUICK_BACKEND", "software")
                    .env_remove("STUDIO_REQUIRE_NATIVE_DISPLAY");
            } else {
                capture_gui.env("STUDIO_REQUIRE_NATIVE_DISPLAY", "1");
            }
            checked_deadline(&mut capture_gui, std::time::Duration::from_secs(60))?;
            if !capture_project.join("window.png.wav").is_file() {
                return Err("Export obligatoire de la capture Qt/fixture duplex absent".into());
            }
            println!(
                "Capture Qt + ABI JACK fixture ; aucune qualification AUDIO_HARDWARE : {}",
                capture_project.display()
            );
            let prepared_project = unique("studio-qt-prepared-capture");
            checked(
                Command::new(target(release).join("studio-render"))
                    .arg("demo")
                    .arg(&prepared_project),
            )?;
            let mut prepared_gui = Command::new(target(release).join("studio-desktop"));
            prepared_gui
                .arg(&prepared_project)
                .arg("--smoke")
                .env("STUDIO_CAPTURE_UI", "1")
                .env("STUDIO_PREPARED_UI", "1")
                .env_remove("STUDIO_NO_AUDIO")
                .env("STUDIO_JACK_LIBRARY", &capture_library)
                .env("STUDIO_SCREENSHOT", prepared_project.join("window.png"));
            if profile == "desktop-offscreen" {
                prepared_gui
                    .env("QT_QPA_PLATFORM", "offscreen")
                    .env("QT_QUICK_BACKEND", "software")
                    .env_remove("STUDIO_REQUIRE_NATIVE_DISPLAY");
            } else {
                prepared_gui.env("STUDIO_REQUIRE_NATIVE_DISPLAY", "1");
            }
            checked_deadline(&mut prepared_gui, std::time::Duration::from_secs(60))?;
            if !prepared_project.join("window.png.wav").is_file() {
                return Err("Export obligatoire du décompte/punch Qt absent".into());
            }
            println!(
                "Décompte/punch Qt + ABI JACK fixture, clavier/saisie/undo durable ; aucun matériel : {}",
                prepared_project.display()
            );
            let midi_project = unique("studio-qt-midi-recording");
            checked(
                Command::new(target(release).join("studio-render"))
                    .arg("demo")
                    .arg(&midi_project),
            )?;
            let midi_library = midi_project.join("libasound-midi-recording-fixture.so");
            let mut fixture = Command::new("cc");
            fixture.args([
                "-shared", "-fPIC", "-std=c11", "-Wall", "-Wextra", "-Werror",
            ]);
            if let Some(include) = std::env::var_os("STUDIO_ALSA_INCLUDE") {
                fixture.arg("-I").arg(include);
            }
            checked(
                fixture
                    .arg(root().join("apps/desktop/native/midi_recording_fixture.c"))
                    .arg("-o")
                    .arg(&midi_library),
            )?;
            let mut midi_gui = Command::new(target(release).join("studio-desktop"));
            midi_gui
                .arg(&midi_project)
                .arg("--smoke")
                .env("STUDIO_MIDI_RECORDING_UI", "1")
                .env_remove("STUDIO_NO_AUDIO")
                .env("STUDIO_JACK_LIBRARY", &capture_library)
                .env("STUDIO_ALSA_LIBRARY", &midi_library)
                .env(
                    "STUDIO_MIDI_FIXTURE_EVENTS",
                    midi_project.join("live-events.txt"),
                )
                .env("STUDIO_SCREENSHOT", midi_project.join("window.png"));
            if profile == "desktop-offscreen" {
                midi_gui
                    .env("QT_QPA_PLATFORM", "offscreen")
                    .env("QT_QUICK_BACKEND", "software")
                    .env_remove("STUDIO_REQUIRE_NATIVE_DISPLAY");
            } else {
                midi_gui.env("STUDIO_REQUIRE_NATIVE_DISPLAY", "1");
            }
            checked_deadline(&mut midi_gui, std::time::Duration::from_secs(60))?;
            if !midi_project.join("window.png.wav").is_file() {
                return Err("Export obligatoire de la prise MIDI Qt absent".into());
            }
            println!(
                "Prise MIDI Qt/ALSA+JACK ABI contrôlée ; clavier/journal/undo/reopen/export ; aucun matériel : {}",
                midi_project.display()
            );
            let loop_project = unique("studio-qt-loop-capture");
            checked(
                Command::new(target(release).join("studio-render"))
                    .args(["loop-capture-demo"])
                    .arg(&loop_project)
                    .arg("--short"),
            )?;
            let mut loop_gui = Command::new(target(release).join("studio-desktop"));
            loop_gui
                .arg(&loop_project)
                .arg("--smoke")
                .env("STUDIO_LOOP_CAPTURE_UI", "1")
                .env("STUDIO_METRONOME_UI", "1")
                .env_remove("STUDIO_NO_AUDIO")
                .env("STUDIO_JACK_LIBRARY", &capture_library)
                .env("STUDIO_SCREENSHOT", loop_project.join("window.png"));
            if profile == "desktop-offscreen" {
                loop_gui
                    .env("QT_QPA_PLATFORM", "offscreen")
                    .env("QT_QUICK_BACKEND", "software")
                    .env_remove("STUDIO_REQUIRE_NATIVE_DISPLAY");
            } else {
                loop_gui.env("STUDIO_REQUIRE_NATIVE_DISPLAY", "1");
            }
            checked_deadline(&mut loop_gui, std::time::Duration::from_secs(60))?;
            if !loop_project.join("window.png.loop.wav").is_file() {
                return Err("Export obligatoire des prises bouclées Qt/fixture absent".into());
            }
            println!(
                "Capture bouclée Qt + ABI JACK fixture ; aucune qualification AUDIO_HARDWARE : {}",
                loop_project.display()
            );
            let takes = unique("studio-qt-takes");
            checked(
                Command::new(target(release).join("studio-render"))
                    .arg("demo")
                    .arg(&takes),
            )?;
            let mut takes_gui = Command::new(target(release).join("studio-desktop"));
            takes_gui
                .arg(&takes)
                .arg("--smoke")
                .env("STUDIO_TAKES_UI", "1")
                .env("STUDIO_NO_AUDIO", "1")
                .env("STUDIO_SCREENSHOT", takes.join("window.png"));
            if profile == "desktop-offscreen" {
                takes_gui
                    .env("QT_QPA_PLATFORM", "offscreen")
                    .env("QT_QUICK_BACKEND", "software")
                    .env_remove("STUDIO_REQUIRE_NATIVE_DISPLAY");
            } else {
                takes_gui.env("STUDIO_REQUIRE_NATIVE_DISPLAY", "1");
            }
            checked_deadline(&mut takes_gui, std::time::Duration::from_secs(60))?;
            if !takes.join("window.png.comp.wav").is_file() {
                return Err("Export obligatoire comp Qt absent".into());
            }
            println!(
                "Prises/comp Qt : contrôles, cible, undo, sources, save/reopen/export ; {}",
                takes.display()
            );
            checked(
                Command::new(target(release).join("studio-render"))
                    .arg("demo")
                    .arg(&routing),
            )?;
            let mut routing_gui = Command::new(target(release).join("studio-desktop"));
            routing_gui
                .arg(&routing)
                .arg("--smoke")
                .env("STUDIO_SCREENSHOT", routing.join("window.png"))
                .env("STUDIO_ROUTING_UI", "1")
                .env("STUDIO_ROUTING_DENSE", "1")
                .env("STUDIO_NO_AUDIO", "1");
            if profile == "desktop-offscreen" {
                routing_gui
                    .env("QT_QPA_PLATFORM", "offscreen")
                    .env("QT_QUICK_BACKEND", "software")
                    .env_remove("STUDIO_REQUIRE_NATIVE_DISPLAY");
            } else {
                routing_gui.env("STUDIO_REQUIRE_NATIVE_DISPLAY", "1");
            }
            checked_deadline(&mut routing_gui, std::time::Duration::from_secs(60))?;
            if !routing.join("window.png.routing.wav").is_file() {
                return Err("Suite routage sans export WAV réel".into());
            }
            println!(
                "Bus et sends via contrôles Qt réels, source/solo/cycles/undo/save/reopen/export : {}",
                routing.display()
            );
            let dense = unique("studio-qt-corpus");
            checked(
                Command::new(target(release).join("studio-render"))
                    .arg("ui-corpus")
                    .arg(&dense),
            )?;
            let mut dense_gui = Command::new(target(release).join("studio-desktop"));
            dense_gui
                .arg(&dense)
                .arg("--smoke")
                .env("STUDIO_DENSE_UI", "1")
                .env("STUDIO_NO_AUDIO", "1")
                .env("STUDIO_SCREENSHOT", dense.join("window.png"));
            if profile == "desktop-offscreen" {
                dense_gui
                    .env("QT_QPA_PLATFORM", "offscreen")
                    .env("QT_QUICK_BACKEND", "software")
                    .env_remove("STUDIO_REQUIRE_NATIVE_DISPLAY");
            } else {
                dense_gui.env("STUDIO_REQUIRE_NATIVE_DISPLAY", "1");
            }
            // Functional suite: 100k-note load, edits, durable saves and reopen.
            // Observed standalone run was close to 60s; the complete campaign
            // exceeded that wall limit on a shared host. Keep all assertions,
            // bounded waits and the separate H0 performance gates unchanged.
            checked_deadline(&mut dense_gui, std::time::Duration::from_secs(90))?;
            if !dense.join("window.png").is_file() {
                return Err("Capture obligatoire du corpus dense absente".into());
            }
            println!(
                "PASS corpus canonique64/2000/100000, Qt/clavier/viewport ; aucune mesure GPU/H0 : {}",
                dense.display()
            );
            if profile == "desktop-offscreen" {
                let blocked = unique("studio-qt-blocked-jack");
                checked(
                    Command::new(target(release).join("studio-render"))
                        .arg("demo")
                        .arg(&blocked),
                )?;
                let library = blocked.join("libstudio-blocked-jack.so");
                checked(
                    Command::new("cc")
                        .args([
                            "-O2",
                            "-shared",
                            "-fPIC",
                            "-DSTUDIO_BLOCK_OPEN",
                            "-DAUDITED_PIPEWIRE",
                        ])
                        .arg(root().join("crates/platform-linux/tests/jack_lifecycle.c"))
                        .arg("-o")
                        .arg(&library),
                )?;
                let mut blocked_gui = Command::new(target(release).join("studio-desktop"));
                blocked_gui
                    .arg(&blocked)
                    .arg("--smoke")
                    .env("QT_QPA_PLATFORM", "offscreen")
                    .env("QT_QUICK_BACKEND", "software")
                    .env_remove("STUDIO_REQUIRE_NATIVE_DISPLAY")
                    .env_remove("STUDIO_NO_AUDIO")
                    .env("STUDIO_EXPECT_BLOCKED_AUDIO", "1")
                    .env("STUDIO_JACK_LIBRARY", &library)
                    .env(
                        "STUDIO_JACK_FIXTURE_TRACE",
                        blocked.join("native-owner.log"),
                    )
                    .env("STUDIO_SCREENSHOT", blocked.join("window.png"));
                checked_deadline(&mut blocked_gui, std::time::Duration::from_secs(30))?;
                let trace = fs::read_to_string(blocked.join("native-owner.log"))
                    .map_err(|e| e.to_string())?;
                if !trace.contains("blocked-client-open") {
                    return Err("La fixture native bloquée n'a pas été exécutée".into());
                }
                println!(
                    "PASS Qt pendant ouverture native bloquée sans retour : {} ; aucune validation périphérique",
                    blocked.display()
                );
            }
            let watchdog = unique("studio-qt-watchdog");
            let mut watchdog_gui = Command::new(target(release).join("studio-desktop"));
            watchdog_gui
                .arg(&watchdog)
                .arg("--smoke")
                .env("QT_QPA_PLATFORM", "offscreen")
                .env("QT_QUICK_BACKEND", "software")
                .env_remove("STUDIO_REQUIRE_NATIVE_DISPLAY")
                .env("STUDIO_NO_AUDIO", "1")
                .env("STUDIO_WATCHDOG_SELFTEST", "1")
                .env("STUDIO_SCREENSHOT", watchdog.join("window.png"));
            checked_exit_deadline(&mut watchdog_gui, std::time::Duration::from_secs(10), 4)?;
            println!(
                "PASS watchdog Qt : timeout terminal non masqué par une sortie0 ultérieure ; code4 attendu, aucun matériel"
            );
            if !capture.is_file() {
                return Err("Capture obligatoire absente".into());
            }
            println!(
                "PASS {profile} : {} ; audio matériel, Orca, écrans multiples exclus de ce smoke",
                capture.display()
            );
            Ok(())
        }
        "audio" => {
            build(&["studio-render"], false)?;
            let demo = unique("studio-audio-demo");
            checked(
                Command::new(target(false).join("studio-render"))
                    .arg("demo")
                    .arg(&demo),
            )?;
            checked_deadline(
                Command::new(target(false).join("studio-render"))
                    .arg("audio-check")
                    .arg(demo),
                std::time::Duration::from_secs(30),
            )
            .map_err(|e| format!("NOT_RUN_ENVIRONMENT ou FAIL AUDIO_HARDWARE : {e}"))
        }
        _ => Err(format!("Profil inconnu : {profile}")),
    }
}
fn package_control(template: &str, email: Option<&str>) -> Result<String, String> {
    let Some(address) = email else {
        return Ok(template.to_owned());
    };
    let Some((local, domain)) = address.split_once('@') else {
        return Err("GENJEY_MAINTAINER_EMAIL invalide".into());
    };
    if local.is_empty()
        || !local
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b".+-_".contains(&b))
        || !domain.contains('.')
        || domain.split('.').any(|label| {
            label.is_empty()
                || !label
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        })
    {
        return Err("GENJEY_MAINTAINER_EMAIL invalide".into());
    }
    Ok(template.replace("genjey-studio@localhost", address))
}

fn package() -> Result<(), String> {
    let out = root().join(format!(
        "dist/genjey-studio_{}_amd64.deb",
        env!("CARGO_PKG_VERSION")
    ));
    if out.exists() {
        return Err("Paquet existant : choisir une nouvelle version".into());
    }
    let control =
        fs::read_to_string(root().join("packaging/ubuntu/control")).map_err(|e| e.to_string())?;
    if !control
        .lines()
        .any(|line| line == format!("Version: {}", env!("CARGO_PKG_VERSION")))
    {
        return Err("Version Debian différente de la version workspace".into());
    }
    let email = std::env::var("GENJEY_MAINTAINER_EMAIL").ok();
    let control = package_control(&control, email.as_deref())?;
    let inventory = Command::new("python3")
        .args(["scripts/licenses.py", "--inventory"])
        .current_dir(root())
        .stderr(std::process::Stdio::inherit())
        .output()
        .map_err(|e| e.to_string())?;
    if !inventory.status.success() {
        return Err("Vérification des licences et de l’inventaire impossible".into());
    }
    build(&["studio-desktop", "studio-render"], true)?;
    let dist = root().join("dist");
    fs::create_dir_all(&dist).map_err(|e| e.to_string())?;
    // Own only this run's staging tree. Publish the .deb without replacing any
    // existing build, even if another packaging process wins the race.
    let scratch = dist.join(unique(".genjey-build").file_name().unwrap());
    fs::create_dir(&scratch).map_err(|e| e.to_string())?;
    let result = stage_ubuntu(&scratch, &out, &control, &inventory.stdout);
    let cleanup = fs::remove_dir_all(&scratch);
    result?;
    cleanup.map_err(|e| format!("Nettoyage de {} : {e}", scratch.display()))?;
    println!("Paquet : {}", out.display());
    Ok(())
}

const DESKTOP_ID: &str = "io.github.ogensec.genjeystudio";

fn stage_ubuntu(scratch: &Path, out: &Path, control: &str, inventory: &[u8]) -> Result<(), String> {
    use std::os::unix::fs::{PermissionsExt, symlink};
    let stage = scratch.join("package");
    let file = |path: &Path, mode| {
        fs::set_permissions(path, fs::Permissions::from_mode(mode)).map_err(|e| e.to_string())
    };
    let plans = [
        "DEBIAN",
        "usr",
        "usr/bin",
        "usr/share",
        "usr/share/applications",
        "usr/share/metainfo",
        "usr/share/icons",
        "usr/share/icons/hicolor",
        "usr/share/icons/hicolor/scalable",
        "usr/share/icons/hicolor/scalable/apps",
        "usr/share/doc",
        "usr/share/doc/genjey-studio",
        "usr/share/doc/genjey-studio/LICENSES",
    ];
    fs::create_dir(&stage).map_err(|e| e.to_string())?;
    file(&stage, 0o755)?;
    for dir in plans {
        fs::create_dir(stage.join(dir)).map_err(|e| e.to_string())?;
        file(&stage.join(dir), 0o755)?;
    }
    let copy = |src: &Path, dst: &str, mode| -> Result<(), String> {
        let path = stage.join(dst);
        fs::copy(src, &path).map_err(|e| format!("{} : {e}", src.display()))?;
        file(&path, mode)
    };
    for name in ["studio-desktop", "studio-render"] {
        copy(&target(true).join(name), &format!("usr/bin/{name}"), 0o755)?;
    }
    let packaging = root().join("packaging/ubuntu");
    copy(
        &packaging.join("genjey-studio"),
        "usr/bin/genjey-studio",
        0o755,
    )?;
    symlink("genjey-studio", stage.join("usr/bin/studio")).map_err(|e| e.to_string())?;
    let desktop = format!("{DESKTOP_ID}.desktop");
    let metadata = format!("{DESKTOP_ID}.metainfo.xml");
    copy(
        &packaging.join(&desktop),
        &format!("usr/share/applications/{desktop}"),
        0o644,
    )?;
    copy(
        &packaging.join(&metadata),
        &format!("usr/share/metainfo/{metadata}"),
        0o644,
    )?;
    copy(
        &root().join("ui/qml/brand/genjey.svg"),
        &format!("usr/share/icons/hicolor/scalable/apps/{DESKTOP_ID}.svg"),
        0o644,
    )?;
    for (source, dest) in [
        ("packaging/ubuntu/copyright", "copyright"),
        ("NOTICE", "NOTICE"),
        ("LICENSE", "LICENSE"),
        ("LICENSES/MIT.txt", "LICENSES/MIT.txt"),
        ("LICENSES/CC0-1.0.txt", "LICENSES/CC0-1.0.txt"),
        ("LICENSES/LGPL-3.0-only.txt", "LICENSES/LGPL-3.0-only.txt"),
        (
            "LICENSES/rust-1.99.0-library.html.gz",
            "LICENSES/rust-1.99.0-library.html.gz",
        ),
        ("packaging/ubuntu/README.md", "README.md"),
        ("docs/licenses/ALSA-1.2.15.3.txt", "ALSA-1.2.15.3.txt"),
        ("docs/THIRD_PARTY_NOTICES.txt", "THIRD_PARTY_NOTICES.txt"),
    ] {
        copy(
            &root().join(source),
            &format!("usr/share/doc/genjey-studio/{dest}"),
            0o644,
        )?;
    }
    let metadata = stage.join("usr/share/doc/genjey-studio/cargo-metadata.json");
    fs::write(&metadata, inventory).map_err(|e| e.to_string())?;
    file(&metadata, 0o644)?;
    let size = Command::new("du")
        .arg("-sk")
        .arg(stage.join("usr"))
        .output()
        .map_err(|e| e.to_string())?;
    let kib = String::from_utf8_lossy(&size.stdout)
        .split_whitespace()
        .next()
        .and_then(|s| s.parse::<u64>().ok())
        .filter(|_| size.status.success())
        .ok_or("Taille installée inconnue")?;
    let control_path = stage.join("DEBIAN/control");
    fs::write(&control_path, format!("Installed-Size: {kib}\n{control}"))
        .map_err(|e| e.to_string())?;
    file(&control_path, 0o644)?;
    checked(
        Command::new("desktop-file-validate")
            .arg(stage.join("usr/share/applications").join(desktop)),
    )?;
    checked(
        Command::new("appstreamcli")
            .args(["validate-tree", "--no-net"])
            .arg(&stage),
    )?;
    let package = scratch.join("genjey-studio.deb");
    checked(
        Command::new("dpkg-deb")
            .args(["--root-owner-group", "--threads-max=2", "--build"])
            .arg(&stage)
            .arg(&package),
    )?;
    file(&package, 0o644)?;
    fs::hard_link(&package, out).map_err(|e| e.to_string())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ubuntu_uses_one_identity_for_qt_the_dock_and_appstream() {
        let packaging = root().join("packaging/ubuntu");
        let desktop = fs::read_to_string(packaging.join(format!("{DESKTOP_ID}.desktop"))).unwrap();
        let metadata =
            fs::read_to_string(packaging.join(format!("{DESKTOP_ID}.metainfo.xml"))).unwrap();
        let style = include_str!("../../apps/desktop/native/style.h");
        assert!(style.contains(&format!(
            "setDesktopFileName(QStringLiteral(\"{DESKTOP_ID}\"))"
        )));
        assert!(metadata.contains(&format!("<id>{DESKTOP_ID}</id>")));
        assert!(metadata.contains(&format!(">{DESKTOP_ID}.desktop</launchable>")));
        assert!(metadata.contains(&format!(
            "<release version=\"{}\" type=\"stable\"",
            env!("CARGO_PKG_VERSION")
        )));
        assert!(desktop.lines().any(|l| l == format!("Icon={DESKTOP_ID}")));
        for line in [
            "Name=GenJey Studio",
            "StartupWMClass=GenJey Studio",
            "Exec=genjey-studio",
            "TryExec=genjey-studio",
        ] {
            assert!(desktop.lines().any(|l| l == line));
        }
    }

    #[test]
    fn ubuntu_guides_match_package_and_downloads() {
        let version = env!("CARGO_PKG_VERSION");
        let control = include_str!("../../packaging/ubuntu/control");
        let homepage = control
            .lines()
            .find_map(|line| line.strip_prefix("Homepage: "))
            .unwrap();
        let metadata =
            fs::read_to_string(root().join(format!("packaging/ubuntu/{DESKTOP_ID}.metainfo.xml")))
                .unwrap();
        assert!(metadata.contains(&format!("type=\"homepage\">{homepage}</url>")));
        assert!(metadata.contains(&format!("type=\"bugtracker\">{homepage}/issues</url>")));
        for path in [
            "README.md",
            "packaging/ubuntu/README.md",
            "docs/QUICK_START.en.md",
        ] {
            let guide = fs::read_to_string(root().join(path)).unwrap();
            for expected in [
                format!("{homepage}/releases"),
                format!("genjey-studio-{version}.sha256"),
                format!("apt install ./genjey-studio_{version}_amd64.deb"),
                format!("/usr/share/applications/{DESKTOP_ID}.desktop"),
                "xdg-user-dir DESKTOP".to_owned(),
                "apt remove genjey-studio".to_owned(),
            ] {
                assert!(guide.contains(&expected), "{path} is missing {expected}");
            }
        }
    }

    #[test]
    fn maintainer_uses_explicit_email_and_preserves_control_fields() {
        let template = include_str!("../../packaging/ubuntu/control");
        assert_eq!(package_control(template, None).unwrap(), template);
        let mail = "packaging+audio@example.org";
        let public = package_control(template, Some(mail)).unwrap();
        assert!(public.contains(&format!("<{mail}>")));
        assert!(!public.contains("@localhost"));
        for invalid in [
            "",
            "a",
            "@",
            "a@localhost",
            "a@b.c\nFoo: injected",
            "a@b@c.d",
        ] {
            assert!(package_control(template, Some(invalid)).is_err());
        }
    }

    #[test]
    fn negative_process_test_requires_its_exact_error_and_rejects_success() {
        checked_exit_deadline(
            Command::new("sh").args(["-c", "exit 4"]),
            std::time::Duration::from_secs(1),
            4,
        )
        .unwrap();
        assert!(
            checked_exit_deadline(
                &mut Command::new("true"),
                std::time::Duration::from_secs(1),
                4,
            )
            .is_err()
        );
        assert!(
            checked_deadline(
                Command::new("sh").args(["-c", "exit 4"]),
                std::time::Duration::from_secs(1),
            )
            .is_err()
        );
    }
    #[test]
    fn hardware_verification_timeout_terminates_and_reaps_its_own_child() {
        let started = std::time::Instant::now();
        let error = checked_deadline(
            Command::new("sleep").arg("2"),
            std::time::Duration::from_millis(20),
        )
        .unwrap_err();
        assert!(error.contains("INCOMPLETE_TIMEOUT"));
        assert!(started.elapsed() < std::time::Duration::from_secs(1));
        checked_deadline(
            Command::new("true").arg(""),
            std::time::Duration::from_secs(1),
        )
        .unwrap();
    }
}
