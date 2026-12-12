//! The POSIX PTY + FFmpeg acceptance suite requires python3 (standard library only).
#![cfg(unix)]
use std::process::Command;
fn run(case: &str) {
    let out = Command::new("python3")
        .args([
            "tests/terminal_e2e.py",
            env!("CARGO_BIN_EXE_bili-charge-tui"),
            case,
        ])
        .output()
        .expect("need python3, ffmpeg and ffprobe");
    assert!(
        out.status.success(),
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
}
#[test]
fn real_tui_multi_output_refresh_and_collisions() {
    run("success")
}
#[test]
fn interrupted_pagination_preserves_selection() {
    run("partial")
}
#[test]
fn unoffered_quality_never_falls_back() {
    run("quality")
}
#[test]
fn cancel_hung_transfer_retry_and_continue() {
    run("cancel")
}
#[test]
fn preview_and_inconsistent_full_duration_are_rejected() {
    run("preview")
}
#[test]
fn failed_validation_does_not_publish_or_block_next() {
    run("broken")
}
#[test]
fn video_only_never_requests_or_exports_audio() {
    run("video")
}
#[test]
fn symlink_output_does_not_escape_or_publish_other_half() {
    run("symlink")
}
#[test]
fn merges_original_videos_from_dynamic_cursor_and_records_provenance() {
    run("dynamic")
}
#[test]
fn dynamic_denial_preserves_prior_results() {
    run("dynamic-partial")
}
#[test]
fn repeated_opaque_dynamic_cursor_is_not_end_of_catalogue() {
    run("dynamic-loop")
}
#[test]
fn disjoint_media_ranges_are_not_written_as_success() {
    run("bad-range")
}

#[test]
fn audio_only_never_requests_or_exports_video() {
    run("audio")
}
#[test]
fn original_app_share_through_terminal_finds_profile_and_entries() {
    run("mobile-share")
}

#[test]
fn combined_mode_neither_downgrades_nor_fetches_incomplete_rows() {
    run("missing-required")
}

#[test]
fn user_seed_can_add_a_verified_missing_entry_but_not_a_foreign_creator() {
    run("supplement")
}

#[test]
fn bracketed_multiline_paste_requires_enter_and_ctrl_c_restores_tty() {
    run("paste")
}

#[test]
fn selection_survives_chinese_filter_then_mixed_modes() {
    run("filter")
}

#[test]
fn same_quality_codec_and_audio_selection_match_exported_streams() {
    run("codec")
}

#[test]
fn cancel_hung_page_then_rescan_keeps_the_selected_id() {
    run("scan-cancel")
}

#[test]
fn cancel_hung_quality_request_and_retry() {
    run("probe-cancel")
}

#[test]
fn cancel_hung_account_refresh_then_retry() {
    run("nav-cancel")
}

#[test]
fn sigterm_cancels_inflight_download_and_restores_terminal() {
    run("terminate")
}

#[test]
fn http_429_stops_scanning_and_future_requests() {
    run("risk-429")
}

#[test]
fn wrong_page_number_is_never_an_end_marker() {
    run("wrong-page")
}

#[test]
fn http_412_stops_entire_probe_batch() {
    run("probe-risk")
}

#[test]
fn cdn_412_stops_queue_and_retry() {
    run("media-risk")
}

#[test]
fn second_expired_link_does_not_trigger_infinite_refresh() {
    run("expired")
}

#[test]
fn preview_or_uncertain_flags_with_matching_duration_are_not_enough() {
    run("deny-preview")
}

#[test]
fn insufficient_space_aborts_transfer_without_publication() {
    run("disk")
}

#[test]
fn unwritable_output_never_fetches_media() {
    run("permission")
}

#[test]
fn signed_media_address_stays_out_of_terminal() {
    run("redact")
}
