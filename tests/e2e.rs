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
